// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.

#![allow(dead_code)]

use crate::api::{
    AuthenticationResult, ClientSessionId, DeviceInfo, DeviceToDeviceError, FormFactor,
    HighBandwidthClientSession, HttpRequest, HttpResponse, OptimizationProfile, PinCompareHandler,
    ServerAuthenticationResult, ServerSession, ServerSessionEvent, ServiceId as ServiceIdV2,
    Session, SessionConfig, SmallMessageClientSession, VisibilityScope, WebTransportSession,
};
#[cfg(not(any(feature = "blaze", feature = "soong")))]
use crate::api::{CoapRequest, CoapResponse};
use crate::connection::ConnectionManager;
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::session::SessionManagerV1;
use crate::{
    ConnectionConstraints, ConnectionEvent, ConnectionHandle, ConnectionRequest,
    ConnectionTopologyConstraints, DiscoveryProtocol, ServiceId as ServiceIdV1,
};
use async_trait::async_trait;
use std::collections::HashMap;
use std::fmt::{self, Debug};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::sync::Mutex as AsyncMutex;

#[allow(dead_code)]
pub(crate) struct SessionManagerImplV1 {
    connection_manager: Arc<dyn ConnectionManager>,
    incoming_senders:
        Arc<AsyncMutex<HashMap<ServiceIdV2, mpsc::Sender<ServerAuthenticationResult>>>>,
    incoming_receivers:
        Arc<AsyncMutex<HashMap<ServiceIdV2, mpsc::Receiver<ServerAuthenticationResult>>>>,
}

impl SessionManagerImplV1 {
    /// Creates a new `SessionManagerImplV2`.
    #[allow(dead_code)]
    pub fn new(connection_manager: Arc<dyn ConnectionManager>) -> Arc<Self> {
        let me = Arc::new(Self {
            connection_manager,
            incoming_senders: Arc::new(AsyncMutex::new(HashMap::new())),
            incoming_receivers: Arc::new(AsyncMutex::new(HashMap::new())),
        });

        let me_clone = me.clone();
        drop(tokio::spawn(async move {
            me_clone.incoming_session_loop().await;
        }));

        me
    }

    async fn incoming_session_loop(&self) {
        while let Some((protocol, handle)) =
            self.connection_manager.virtual_incoming_connection().await
        {
            let DiscoveryProtocol::Presence { service_id } = protocol;
            let service_id_v2 = ServiceIdV2::from_u128(service_id.0);
            let me = self.incoming_senders.clone();
            let handle_clone = handle.box_clone();
            drop(tokio::spawn(async move {
                let auth_result =
                    Self::handle_auth_result_server(handle_clone, service_id_v2).await;
                let senders = me.lock().await;
                if let Some(sender) = senders.get(&service_id_v2) {
                    let _ = sender.send(auth_result).await;
                }
            }));
        }
    }

    async fn handle_auth_result_client<S>(
        handle: Box<dyn ConnectionHandle>,
    ) -> Result<AuthenticationResult<S>, DeviceToDeviceError>
    where
        S: Session + From<Box<dyn ConnectionHandle>> + 'static,
    {
        while let Some(event) = handle.event().await {
            match event {
                ConnectionEvent::ConnectionInit { auth_result, handshake_data, .. } => {
                    match auth_result {
                        crate::AuthenticationResult::Private
                        | crate::AuthenticationResult::MutualAcquaintances => {
                            // Wait for Connected event
                            while let Some(event) = handle.event().await {
                                match event {
                                    ConnectionEvent::Connected => {
                                        return Ok(AuthenticationResult::Authenticated {
                                            session: S::from(handle),
                                            pin_code: None,
                                            unsecured_metadata: handshake_data,
                                        });
                                    }
                                    ConnectionEvent::ConnectionFailed { cause } => {
                                        return Err(DeviceToDeviceError::DiscoveryFailure(
                                            format!("{cause:?}"),
                                        ));
                                    }
                                    ConnectionEvent::Disconnected { .. } => {
                                        return Err(DeviceToDeviceError::DiscoveryFailure(
                                            "Disconnected".into(),
                                        ));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        crate::AuthenticationResult::Acquaintances { pin_code_validator }
                        | crate::AuthenticationResult::Public { pin_code_validator } => {
                            return Ok(AuthenticationResult::PinCodeCompareRequired {
                                pin_compare_handler: Box::new(PinCompareHandlerImpl::new(
                                    pin_code_validator,
                                    handle,
                                    handshake_data,
                                )),
                            });
                        }
                    }
                }
                ConnectionEvent::ConnectionFailed { cause } => {
                    return Err(DeviceToDeviceError::DiscoveryFailure(format!("{cause:?}")));
                }
                ConnectionEvent::Rejected => {
                    return Err(DeviceToDeviceError::DiscoveryFailure("Rejected".into()));
                }
                _ => {}
            }
        }
        Err(DeviceToDeviceError::DiscoveryFailure("Connection closed".into()))
    }

    async fn handle_auth_result_server(
        handle: Box<dyn ConnectionHandle>,
        _service_id: ServiceIdV2,
    ) -> ServerAuthenticationResult {
        while let Some(event) = handle.event().await {
            if let ConnectionEvent::ConnectionInit {
                auth_result,
                handshake_data,
                device_info,
                ..
            } = event
            {
                // Map v1 device info to v2
                let device = if let Some(info) = device_info {
                    map_device_info(0, &info) // ID placeholder
                } else {
                    DeviceInfo::new(0, "Unknown".to_string(), false, None, FormFactor::Phone)
                };

                match auth_result {
                    crate::AuthenticationResult::Private
                    | crate::AuthenticationResult::MutualAcquaintances => {
                        // Wait for Connected event
                        while let Some(event) = handle.event().await {
                            match event {
                                ConnectionEvent::Connected => {
                                    let session: Box<dyn ServerSession> =
                                        Box::new(ServerSessionImpl::new(handle, device));
                                    return AuthenticationResult::Authenticated {
                                        session,
                                        pin_code: None,
                                        unsecured_metadata: handshake_data,
                                    };
                                }
                                _ => {
                                    // Handle failure cases?
                                }
                            }
                        }
                    }
                    crate::AuthenticationResult::Acquaintances { pin_code_validator }
                    | crate::AuthenticationResult::Public { pin_code_validator } => {
                        return AuthenticationResult::PinCodeCompareRequired {
                            pin_compare_handler: Box::new(PinCompareHandlerImpl::new(
                                pin_code_validator,
                                handle,
                                handshake_data,
                            )),
                        };
                    }
                }
            }
        }
        // This should probably be handled better
        AuthenticationResult::Authenticated {
            session: Box::new(ServerSessionImpl::new(
                handle,
                DeviceInfo::new(0, "Unknown".to_string(), false, None, FormFactor::Phone),
            )),
            pin_code: None,
            unsecured_metadata: None,
        }
    }
}

#[async_trait]
impl SessionManagerV1 for SessionManagerImplV1 {
    async fn create_small_message_session(
        &self,
        service_id: ServiceIdV2,
        device_unique_id: DeviceUniqueId,
        identity_handle: Option<IdentityHandle>,
        session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn SmallMessageClientSession>>, DeviceToDeviceError> {
        let protocol =
            DiscoveryProtocol::Presence { service_id: ServiceIdV1(service_id.as_u128()) };
        let connection_request = ConnectionRequest::new(
            ConnectionConstraints::LowBandwidth,
            session_config.unsecured_metadata().map(|m| m.to_vec()),
            None,
        );

        let handle = self
            .connection_manager
            .initiate_outgoing_connection(
                device_unique_id,
                protocol,
                identity_handle,
                connection_request,
            )
            .await
            .map_err(|e| DeviceToDeviceError::DiscoveryFailure(e.to_string()))?;

        Self::handle_auth_result_client(handle).await
    }

    async fn create_high_bandwidth_session(
        &self,
        service_id: ServiceIdV2,
        device_unique_id: DeviceUniqueId,
        identity_handle: Option<IdentityHandle>,
        _optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn HighBandwidthClientSession>>, DeviceToDeviceError>
    {
        let protocol =
            DiscoveryProtocol::Presence { service_id: ServiceIdV1(service_id.as_u128()) };
        let topology = if session_config.expect_concurrent_sessions() {
            ConnectionTopologyConstraints::HostRoleRequired
        } else {
            ConnectionTopologyConstraints::None
        };
        let connection_request = ConnectionRequest::new(
            ConnectionConstraints::HighBandwidth { ip_network: true, mobility: true, topology },
            session_config.unsecured_metadata().map(|m| m.to_vec()),
            None,
        );

        let handle = self
            .connection_manager
            .initiate_outgoing_connection(
                device_unique_id,
                protocol,
                identity_handle,
                connection_request,
            )
            .await
            .map_err(|e| DeviceToDeviceError::DiscoveryFailure(e.to_string()))?;

        Self::handle_auth_result_client(handle).await
    }

    async fn next_server_session(
        &self,
        service_id: ServiceIdV2,
    ) -> Option<ServerAuthenticationResult> {
        let mut receivers = self.incoming_receivers.lock().await;
        if let std::collections::hash_map::Entry::Vacant(e) = receivers.entry(service_id) {
            let (tx, rx) = mpsc::channel(10);
            let mut senders = self.incoming_senders.lock().await;
            let _ = senders.insert(service_id, tx);
            let _ = e.insert(rx);
        }

        let rx = receivers.get_mut(&service_id)?;
        rx.recv().await
    }
}

#[allow(dead_code)]
struct ClientSessionImpl {
    handle: Box<dyn ConnectionHandle>,
}

impl Debug for ClientSessionImpl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientSessionImpl").finish_non_exhaustive()
    }
}

impl From<Box<dyn ConnectionHandle>> for Box<dyn SmallMessageClientSession> {
    fn from(handle: Box<dyn ConnectionHandle>) -> Self {
        Box::new(ClientSessionImpl { handle })
    }
}

impl From<Box<dyn ConnectionHandle>> for Box<dyn HighBandwidthClientSession> {
    fn from(handle: Box<dyn ConnectionHandle>) -> Self {
        Box::new(ClientSessionImpl { handle })
    }
}

impl Session for ClientSessionImpl {}

#[async_trait]
impl SmallMessageClientSession for ClientSessionImpl {
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    async fn send_request(
        &self,
        _request: CoapRequest,
    ) -> Result<CoapResponse, DeviceToDeviceError> {
        Err(DeviceToDeviceError::DiscoveryFailure("Not implemented".into()))
    }

    async fn split_high_bandwidth_session(
        &self,
        _optimization_profile: OptimizationProfile,
    ) -> Result<Box<dyn HighBandwidthClientSession>, DeviceToDeviceError> {
        Err(DeviceToDeviceError::DiscoveryFailure("Not implemented".into()))
    }

    async fn close(self: Box<Self>) {
        self.handle.close(None).await;
    }
}

#[async_trait]
impl HighBandwidthClientSession for ClientSessionImpl {
    async fn send_request(
        &self,
        _request: HttpRequest,
    ) -> Result<HttpResponse, DeviceToDeviceError> {
        Err(DeviceToDeviceError::DiscoveryFailure("Not implemented".into()))
    }

    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError> {
        Err(DeviceToDeviceError::DiscoveryFailure("Not implemented".into()))
    }

    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    async fn split_small_message_session(
        &self,
    ) -> Result<Box<dyn SmallMessageClientSession>, DeviceToDeviceError> {
        Err(DeviceToDeviceError::DiscoveryFailure("Not implemented".into()))
    }
}

#[allow(dead_code)]
struct ServerSessionImpl {
    handle: Box<dyn ConnectionHandle>,
    device: DeviceInfo,
    client_session_id: ClientSessionId,
}

impl Debug for ServerSessionImpl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerSessionImpl").field("device", &self.device).finish_non_exhaustive()
    }
}

impl ServerSessionImpl {
    fn new(handle: Box<dyn ConnectionHandle>, device: DeviceInfo) -> Self {
        Self { handle, device, client_session_id: ClientSessionId("dummy_session_id".into()) }
    }
}

impl From<Box<dyn ConnectionHandle>> for Box<dyn ServerSession> {
    fn from(handle: Box<dyn ConnectionHandle>) -> Self {
        // This is tricky because we don't have DeviceInfo here.
        // But handle_auth_result_server creates the session directly.
        // We need this From impl for PinCompareHandlerImpl<Box<dyn ServerSession>>.
        Box::new(ServerSessionImpl::new(
            handle,
            DeviceInfo::new(0, "Unknown".to_string(), false, None, FormFactor::Phone),
        ))
    }
}

impl Session for ServerSessionImpl {}

#[async_trait]
impl ServerSession for ServerSessionImpl {
    fn box_clone(&self) -> Box<dyn ServerSession> {
        Box::new(Self {
            handle: self.handle.box_clone(),
            device: self.device.clone(),
            client_session_id: self.client_session_id.clone(),
        })
    }

    fn client_session_id(&self) -> &crate::api::ClientSessionId {
        &self.client_session_id
    }

    fn device(&self) -> &DeviceInfo {
        &self.device
    }

    fn visibility_scope(&self) -> VisibilityScope {
        VisibilityScope::Everyone
    }

    async fn server_session_event(&self) -> Option<ServerSessionEvent> {
        None
    }
}

struct PinCompareHandlerImpl<S: Session> {
    pin_code_validator: Box<dyn crate::PinCodeValidator>,
    handle: Box<dyn ConnectionHandle>,
    unsecured_metadata: Option<Vec<u8>>,
    _phantom: std::marker::PhantomData<S>,
}

impl<S: Session> Debug for PinCompareHandlerImpl<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinCompareHandlerImpl")
            .field("pin_code", &self.pin_code_validator.pin_code())
            .finish_non_exhaustive()
    }
}

impl<S: Session> PinCompareHandlerImpl<S> {
    fn new(
        pin_code_validator: Box<dyn crate::PinCodeValidator>,
        handle: Box<dyn ConnectionHandle>,
        unsecured_metadata: Option<Vec<u8>>,
    ) -> Self {
        Self { pin_code_validator, handle, unsecured_metadata, _phantom: std::marker::PhantomData }
    }
}

impl<S> PinCompareHandler<S> for PinCompareHandlerImpl<S>
where
    S: Session + From<Box<dyn ConnectionHandle>> + 'static,
{
    fn pin_code(&self) -> &str {
        self.pin_code_validator.pin_code()
    }

    fn unsecured_metadata(&self) -> Option<&[u8]> {
        self.unsecured_metadata.as_deref()
    }

    fn pin_compare_single_confirm_allowed(&self) -> bool {
        false
    }

    fn accept(self: Box<Self>) -> Result<S, DeviceToDeviceError> {
        let pin_code_validator = self.pin_code_validator;
        let handle = self.handle;
        pin_code_validator.accept();

        // We should wait for Connected event here, but accept() in this trait is not async.
        // This is a limitation of the current interim design.
        // For now, return the session immediately.
        Ok(S::from(handle))
    }

    fn reject(self: Box<Self>) {
        self.pin_code_validator.reject(None);
    }
}

#[allow(dead_code)]
fn map_device_info(id: u64, info: &crate::DeviceInfo) -> DeviceInfo {
    match info {
        crate::DeviceInfo::Presence { name, is_name_truncated, image_url, device_type, .. } => {
            DeviceInfo::new(id, name.clone(), *is_name_truncated, image_url.clone(), *device_type)
        }
        crate::DeviceInfo::Legacy { .. } => {
            DeviceInfo::new(id, "Legacy".to_string(), false, None, FormFactor::Phone)
        }
    }
}
