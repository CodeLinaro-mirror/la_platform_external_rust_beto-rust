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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

//! FFI implementation for the new V2 Nearby API.

use crate::identity_adapter::RustIdentityProviderAdapter;
use crate::identity_types::{IdentityProviderConfigFfi, IdentityProviderFfi};
use crate::types::*;
use identity_manager::types::{IdentityProviderConfig, SettingsChangedEvent};
use log::info;
use nearby_core::api::IdentityManagerClient as CoreIdentityManagerClient;
use nearby_core::api::{
    AuthenticationResult, ClientSession, DeviceToDeviceInteractionClient,
    DiscoveredDevice as CoreDiscoveredDevice,
    DiscoveredDeviceHandler as CoreDiscoveredDeviceHandler, HttpRequestHandler, PinCompareHandler,
    RegisteredService as CoreRegisteredService, ServerSideClientSession,
    ServerSideClientSessionEvent,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::sync::watch;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::ProviderName;

/// Policy governing authentication for a service connection.
macro_rules! define_nearby_session {
    (
        $session_doc:literal,
        $session_ffi_name:ident,
        $core_session_trait:ident,
        $handler_doc:literal,
        $handler_ffi_name:ident,
        $auth_result_doc:literal,
        $auth_result_ffi_name:ident
    ) => {
        #[doc = $session_doc]
        #[derive(uniffi::Object)]
        pub struct $session_ffi_name {
            handle: AsyncMutex<Option<Arc<dyn $core_session_trait>>>,
        }

        #[uniffi::export(async_runtime = "tokio")]
        impl $session_ffi_name {
            /// Returns the unique identifier for this client session.
            pub async fn client_session_id(&self) -> Result<String, DeviceToDeviceErrorFfi> {
                let handle = self.handle.lock().await;
                if let Some(handle) = handle.as_ref() {
                    Ok(handle.client_session_id().0.clone())
                } else {
                    Err(DeviceToDeviceErrorFfi::InvalidHandle)
                }
            }

            /// Closes the session and releases resources.
            pub async fn close_session(&self) {
                let session = {
                    let mut lock = self.handle.lock().await;
                    lock.take()
                };
                if let Some(session) = session {
                    session.close().await;
                }
            }

            /// Waits until the session is closed.
            pub async fn wait_on_closed(&self) -> Result<(), DeviceToDeviceErrorFfi> {
                let rx = {
                    let lock = self.handle.lock().await;
                    if let Some(session) = lock.as_ref() {
                        session.on_closed()
                    } else {
                        return Err(DeviceToDeviceErrorFfi::InvalidHandle);
                    }
                };
                if let Some(rx) = rx {
                    let _ = rx.await;
                }
                Ok(())
            }
        }

        #[doc = $handler_doc]
        #[derive(uniffi::Object)]
        pub struct $handler_ffi_name {
            handler: AsyncMutex<Option<Box<dyn PinCompareHandler<Box<dyn $core_session_trait>>>>>,
        }

        #[uniffi::export(async_runtime = "tokio")]
        impl $handler_ffi_name {
            /// Returns the client session ID.
            pub async fn client_session_id(&self) -> Result<String, DeviceToDeviceErrorFfi> {
                let handler = self.handler.lock().await;
                if let Some(handler) = handler.as_ref() {
                    Ok(handler.client_session_id().0.clone())
                } else {
                    Err(DeviceToDeviceErrorFfi::InvalidHandle)
                }
            }

            /// Returns the device info.
            pub async fn device_info(&self) -> Result<DeviceInfoFfi, DeviceToDeviceErrorFfi> {
                let handler = self.handler.lock().await;
                if let Some(handler) = handler.as_ref() {
                    Ok(handler.device_info().clone().into())
                } else {
                    Err(DeviceToDeviceErrorFfi::InvalidHandle)
                }
            }

            /// Returns the PIN code to be displayed to the user.
            pub async fn pin_code(&self) -> Result<String, DeviceToDeviceErrorFfi> {
                let handler = self.handler.lock().await;
                if let Some(handler) = handler.as_ref() {
                    Ok(handler.pin_code().to_string())
                } else {
                    Err(DeviceToDeviceErrorFfi::InvalidHandle)
                }
            }

            /// Accepts the PIN code and returns the established session.
            pub async fn accept(&self) -> Result<Arc<$session_ffi_name>, DeviceToDeviceErrorFfi> {
                let mut handler = self.handler.lock().await;
                if let Some(handler) = handler.take() {
                    let session = handler
                        .accept()
                        .await
                        .map_err(|e| DeviceToDeviceErrorFfi::ConnectionFailure(e.to_string()))?;
                    Ok(Arc::new($session_ffi_name {
                        handle: AsyncMutex::new(Some(Arc::from(session))),
                    }))
                } else {
                    Err(DeviceToDeviceErrorFfi::InvalidHandle)
                }
            }

            /// Rejects the PIN code and terminates the connection attempt.
            pub async fn reject(&self) {
                let mut handler = self.handler.lock().await;
                if let Some(handler) = handler.take() {
                    handler.reject().await;
                }
            }
        }

        #[doc = $auth_result_doc]
        #[derive(uniffi::Enum)]
        pub enum $auth_result_ffi_name {
            /// Successfully authenticated.
            Authenticated {
                /// The established session.
                session: Arc<$session_ffi_name>,
                /// The PIN code to be displayed.
                pin_code: Option<String>,
                /// Unsecured metadata from the peer.
                unsecured_metadata: Option<Vec<u8>>,
            },
            /// PIN comparison required.
            PinCodeCompareRequired {
                /// Handler for PIN comparison.
                pin_compare_handler: Arc<$handler_ffi_name>,
                /// Unsecured metadata from the peer.
                unsecured_metadata: Option<Vec<u8>>,
            },
        }

        impl $auth_result_ffi_name {
            pub(crate) fn from_core(
                result: AuthenticationResult<Box<dyn $core_session_trait>>,
            ) -> Self {
                match result {
                    AuthenticationResult::Authenticated {
                        session,
                        pin_code,
                        unsecured_metadata,
                    } => Self::Authenticated {
                        session: Arc::new($session_ffi_name {
                            handle: AsyncMutex::new(Some(Arc::from(session))),
                        }),
                        pin_code,
                        unsecured_metadata,
                    },
                    AuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => {
                        let unsecured_metadata =
                            pin_compare_handler.unsecured_metadata().map(|s| s.to_vec());
                        Self::PinCodeCompareRequired {
                            pin_compare_handler: Arc::new($handler_ffi_name {
                                handler: AsyncMutex::new(Some(pin_compare_handler)),
                            }),
                            unsecured_metadata,
                        }
                    }
                }
            }
        }
    };
}

define_nearby_session!(
    "A client-side session with a nearby device.",
    ClientSessionFfi,
    ClientSession,
    "A handler for managing the PIN code comparison process on the client side.",
    ClientPinCompareHandler,
    "Represents the result of an authentication attempt for a client-side session.",
    ClientAuthenticationResultFfi
);

#[uniffi::export(async_runtime = "tokio")]
impl ClientSessionFfi {
    /// Splits the current session into a new session with the specified optimization profile.
    pub async fn split_session(
        &self,
        optimization_profile: OptimizationProfileFfi,
        cancellation_handle: Arc<CancellationTokenFfi>,
    ) -> Result<Arc<ClientSessionFfi>, DeviceToDeviceErrorFfi> {
        let handle = {
            let lock = self.handle.lock().await;
            lock.clone()
        };
        if let Some(handle) = handle {
            let session = handle
                .split_session(optimization_profile.into(), cancellation_handle.token.clone())
                .await
                .map_err(|e| DeviceToDeviceErrorFfi::ConnectionFailure(e.to_string()))?;
            Ok(Arc::new(ClientSessionFfi { handle: AsyncMutex::new(Some(Arc::from(session))) }))
        } else {
            Err(DeviceToDeviceErrorFfi::InvalidHandle)
        }
    }

    /// Sends an HTTP request and returns the response.
    pub async fn send_request(
        &self,
        request: HttpRequestFfi,
        body: Option<Box<dyn HttpBodyStreamReader>>,
    ) -> Result<HttpResponseFfi, DeviceToDeviceErrorFfi> {
        let handle = {
            let lock = self.handle.lock().await;
            lock.clone()
        };
        if let Some(handle) = handle {
            let req = request.try_into_core(body)?;
            let res = handle
                .send_request(req)
                .await
                .map_err(|e| DeviceToDeviceErrorFfi::ConnectionFailure(e.to_string()))?;
            Ok(HttpResponseFfi::from_core(res))
        } else {
            Err(DeviceToDeviceErrorFfi::InvalidHandle)
        }
    }
}

define_nearby_session!(
    "Represents a server-side client session.",
    ServerSideClientSessionFfi,
    ServerSideClientSession,
    "A handler for managing the PIN code comparison process on the server side.",
    ServerSidePinCompareHandler,
    "Represents the result of an authentication attempt from the server side.",
    ServerSideAuthenticationResultFfi
);

#[uniffi::export(async_runtime = "tokio")]
impl ServerSideClientSessionFfi {
    /// Returns the device information associated with the remote client.
    pub async fn device(&self) -> Result<DeviceInfoFfi, DeviceToDeviceErrorFfi> {
        let handle = self.handle.lock().await;
        if let Some(handle) = handle.as_ref() {
            Ok(handle.device().clone().into())
        } else {
            Err(DeviceToDeviceErrorFfi::InvalidHandle)
        }
    }

    /// Returns the visibility scope under which the remote device was authenticated.
    pub async fn visibility_scope(&self) -> Result<VisibilityScopeFfi, DeviceToDeviceErrorFfi> {
        let handle = self.handle.lock().await;
        if let Some(handle) = handle.as_ref() {
            Ok(handle.visibility_scope().into())
        } else {
            Err(DeviceToDeviceErrorFfi::InvalidHandle)
        }
    }

    /// Awaits and yields the next incoming request or state change.
    /// Returns `None` if the session has ended or been closed.
    pub async fn client_session_event(&self) -> Option<ServerSideClientSessionEventFfi> {
        let handle = {
            let handle_lock = self.handle.lock().await;
            handle_lock.clone()
        };

        if let Some(handle) = handle {
            let event = handle.client_session_event().await?;
            match event {
                ServerSideClientSessionEvent::Http(handler) => {
                    Some(ServerSideClientSessionEventFfi::Http {
                        handler: Arc::new(HttpRequestHandlerFfi {
                            handler: AsyncMutex::new(Some(handler)),
                        }),
                    })
                }
                _ => None,
            }
        } else {
            None
        }
    }
}

/// Represents a device discovered during a discovery session.
#[derive(uniffi::Object)]
pub struct DiscoveredDeviceFfi {
    pub(crate) handle: Arc<dyn CoreDiscoveredDevice>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DiscoveredDeviceFfi {
    /// Returns the device information.
    pub fn device_info(&self) -> DeviceInfoFfi {
        self.handle.device_info().clone().into()
    }

    /// Optional service-specific information provided by the discovered service.
    pub fn service_specific_info(&self) -> Option<Vec<u8>> {
        self.handle.service_specific_info().map(|s| s.to_vec())
    }

    /// Creates a new session with this device.
    pub async fn create_session(
        &self,
        optimization_profile: OptimizationProfileFfi,
        session_config: SessionConfigFfi,
        cancellation_handle: Arc<CancellationTokenFfi>,
    ) -> Result<ClientAuthenticationResultFfi, DeviceToDeviceErrorFfi> {
        let result = self
            .handle
            .create_session(
                optimization_profile.into(),
                session_config.into(),
                cancellation_handle.token.clone(),
            )
            .await?;
        Ok(ClientAuthenticationResultFfi::from_core(result))
    }
}

/// A handler for managing a discovery session and receiving discovered devices.
#[derive(uniffi::Object)]
pub struct DiscoveredDeviceHandler {
    handle: AsyncMutex<Option<Box<dyn CoreDiscoveredDeviceHandler>>>,
    devices_receiver: AsyncMutex<watch::Receiver<Vec<Arc<dyn CoreDiscoveredDevice>>>>,
    device_list_observed: AtomicBool,
}

#[uniffi::export(async_runtime = "tokio")]
impl DiscoveredDeviceHandler {
    /// Returns a list of `DiscoveredDevice` when they change.
    pub async fn wait_for_discovered_devices_update(
        &self,
    ) -> Option<Vec<Arc<DiscoveredDeviceFfi>>> {
        let mut receiver = self.devices_receiver.lock().await;
        if self.device_list_observed.load(Ordering::SeqCst) {
            // Already read the initial state, we need to wait.
            if receiver.changed().await.is_err() {
                return None;
            }
        } else {
            // Mark as observed.
            self.device_list_observed.store(true, Ordering::SeqCst);
        }
        let devices = receiver.borrow_and_update().clone();
        info!(
            "DiscoveredDeviceHandlerFfi: returning {} devices across FFI/JNI bridge to Kotlin",
            devices.len()
        );
        Some(devices.into_iter().map(|d| Arc::new(DiscoveredDeviceFfi { handle: d })).collect())
    }

    /// Stops the discovery operation.
    pub async fn stop(&self) {
        let mut handle = self.handle.lock().await;
        if let Some(handle) = handle.take() {
            handle.close().await;
        }
    }

    /// Generates an out-of-band discovery payload for this discovery session.
    pub async fn get_out_of_band_discovery_payload(
        &self,
    ) -> Result<OutOfBandDiscoveryPayloadFfi, DeviceToDeviceErrorFfi> {
        let handle = self.handle.lock().await;
        let session = handle.as_ref().ok_or(DeviceToDeviceErrorFfi::InvalidHandle)?;
        let payload = session.get_out_of_band_discovery_payload().await?;
        Ok(payload.into())
    }

    /// Notifies the discovery session that an out-of-band discovery payload from a target has been received locally.
    pub async fn on_out_of_band_discovery_payload(
        &self,
        data: OutOfBandDiscoveryPayloadFfi,
    ) -> Result<(), DeviceToDeviceErrorFfi> {
        let handle = self.handle.lock().await;
        if let Some(handle) = handle.as_ref() {
            handle.on_out_of_band_discovery_payload(data.into()).await?;
        }
        Ok(())
    }
}

/// A receiver that fires when temporary visibility expires.
#[derive(uniffi::Object)]
pub struct VisibilityExpirationReceiverFfi {
    rx: AsyncMutex<Option<oneshot::Receiver<()>>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl VisibilityExpirationReceiverFfi {
    /// Waits until expiration occurs.
    pub async fn wait_for_expiration(&self) {
        if let Some(rx) = self.rx.lock().await.take() {
            let _ = rx.await;
        }
    }
}

/// A handler for managing a registered service.
#[derive(uniffi::Object)]
pub struct RegisteredService {
    handle: Box<dyn CoreRegisteredService>,
}

#[uniffi::export(async_runtime = "tokio")]
impl RegisteredService {
    /// Waits for a new server session to be established.
    pub async fn next_session(&self) -> Option<ServerSideAuthenticationResultFfi> {
        let result = self.handle.clone().next_session().await?;
        Some(ServerSideAuthenticationResultFfi::from_core(result))
    }

    /// Generates an out-of-band discovery payload for this service.
    pub async fn get_out_of_band_discovery_payload(
        &self,
    ) -> Result<OutOfBandDiscoveryPayloadFfi, DeviceToDeviceErrorFfi> {
        let payload = self.handle.get_out_of_band_discovery_payload().await?;
        Ok(payload.into())
    }

    /// Notifies the service that an out-of-band discovery payload from a client has been received locally.
    pub async fn on_out_of_band_discovery_payload(
        &self,
        data: OutOfBandDiscoveryPayloadFfi,
    ) -> Result<(), DeviceToDeviceErrorFfi> {
        self.handle.on_out_of_band_discovery_payload(data.into()).await?;
        Ok(())
    }

    /// Sets unsecured metadata to be sent to clients before authentication.
    pub async fn set_unsecured_metadata(&self, data: Option<Vec<u8>>) {
        self.handle.set_unsecured_metadata(data);
    }

    /// Unregisters the service and stops advertising.
    pub async fn unregister(&self) {
        self.handle.clone().unregister().await;
    }

    /// Waits until wakeup is observed.
    pub async fn on_wakeup_observed(&self) -> bool {
        let mut rx = self.handle.on_wakeup_observed();
        // unblock if wakeup observed only after changed() resolved to avoid busy loop.
        while rx.changed().await.is_ok() {
            if *rx.borrow() {
                return true;
            }
        }
        false
    }

    /// Makes the service visible publicly temporarily for 10 minutes.
    ///
    /// This is typically used when the user explicitly triggers a "make me discoverable"
    /// action. Returns a receiver that fires when the temporary visibility expires.
    pub async fn request_temporary_public_visibility(
        &self,
    ) -> Result<Arc<VisibilityExpirationReceiverFfi>, DeviceToDeviceErrorFfi> {
        let rx = self.handle.request_temporary_public_visibility().await?;
        Ok(Arc::new(VisibilityExpirationReceiverFfi { rx: AsyncMutex::new(Some(rx)) }))
    }

    /// Cancels a previous request for temporary public visibility.
    pub async fn cancel_temporary_public_visibility(&self) {
        self.handle.cancel_temporary_public_visibility().await;
    }
}

/// Client for managing V2 device-to-device connections.
#[derive(uniffi::Object)]
pub struct D2DClient {
    client: Arc<dyn DeviceToDeviceInteractionClient>,
    identity_client: Arc<dyn CoreIdentityManagerClient>,
}

impl D2DClient {
    /// Creates a new D2D client with the specified interaction client.
    pub fn new(
        client: Arc<dyn DeviceToDeviceInteractionClient>,
        identity_client: Arc<dyn CoreIdentityManagerClient>,
    ) -> Self {
        Self { client, identity_client }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl D2DClient {
    /// Registers a service with the specified configuration.
    pub async fn register_service(
        &self,
        service_config: ServiceConfigFfi,
    ) -> Result<Arc<RegisteredService>, DeviceToDeviceErrorFfi> {
        let config = service_config.try_into().map_err(|e: DeviceToDeviceErrorFfi| {
            DeviceToDeviceErrorFfi::ServiceRegistrationFailure(e.to_string())
        })?;
        let handle = self.client.register_service(config).await?;
        Ok(Arc::new(RegisteredService { handle }))
    }

    /// Starts an active discovery process.
    pub async fn start_discovery(
        &self,
        discovery_config: DiscoveryConfigFfi,
    ) -> Result<Arc<DiscoveredDeviceHandler>, DeviceToDeviceErrorFfi> {
        let config = discovery_config.try_into().map_err(|e: DeviceToDeviceErrorFfi| {
            DeviceToDeviceErrorFfi::DiscoveryFailure(e.to_string())
        })?;
        let handle = self.client.start_discovery(config).await?;
        let devices_receiver = handle.discovered_devices();
        Ok(Arc::new(DiscoveredDeviceHandler {
            handle: AsyncMutex::new(Some(handle)),
            devices_receiver: AsyncMutex::new(devices_receiver),
            device_list_observed: Default::default(),
        }))
    }

    /// Returns the identity manager client.
    pub fn get_identity_manager_client(
        &self,
    ) -> Result<Arc<IdentityManagerClientFfi>, DeviceToDeviceErrorFfi> {
        Ok(Arc::new(IdentityManagerClientFfi::new(self.identity_client.clone())))
    }
}

/// Client for managing identity operations in V2.
#[derive(uniffi::Object)]
pub struct IdentityManagerClientFfi {
    client: Arc<dyn CoreIdentityManagerClient>,
}

impl IdentityManagerClientFfi {
    /// Creates a new IdentityManagerClientFfi.
    pub fn new(client: Arc<dyn CoreIdentityManagerClient>) -> Self {
        Self { client }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl IdentityManagerClientFfi {
    /// Registers an identity provider.
    pub fn register_identity_provider(
        &self,
        provider: Box<dyn IdentityProviderFfi>,
        config: IdentityProviderConfigFfi,
    ) {
        let handle = tokio::runtime::Handle::try_current().ok();
        let _guard =
            handle.as_ref().map(|h| h.enter()).or_else(|| crate::RUNTIME.get().map(|r| r.enter()));
        let adapter = RustIdentityProviderAdapter::new(provider);
        let core_config = IdentityProviderConfig {
            provider_name: ProviderName(config.provider_name),
            visibility_scopes: config.visibility_scopes.into_iter().map(|l| l.into()).collect(),
        };
        self.client.register_identity_provider(Box::new(adapter), core_config);
    }

    /// Unregisters an identity provider.
    pub async fn unregister_identity_provider(&self, provider_name: String) {
        let name = ProviderName(provider_name);
        self.client.unregister_identity_provider(name).await;
    }

    /// Updates the local settings.
    pub async fn set_settings(&self, settings: SettingsFfi) -> Result<(), DeviceToDeviceErrorFfi> {
        Ok(self.client.set_settings(settings.into()).await?)
    }

    /// Gets the local settings.
    pub fn get_settings(&self) -> Result<SettingsFfi, DeviceToDeviceErrorFfi> {
        Ok(self.client.get_settings()?.into())
    }

    /// Subscribes to settings change updates stream.
    /// Spawns an asynchronous thread looping on SettingsEvent updates sequentially.
    /// Returns a settings listener receiver FFI handle proxy. When this proxy is dropped, the stream subscription closes safely.
    pub fn register_settings_listener(
        &self,
        listener: Box<dyn SettingsListenerFfi>,
    ) -> Arc<SettingsListenerReceiverFfi> {
        let mut core_receiver = self.client.subscribe_to_settings_changes();
        let cancel_token = CancellationToken::new();
        let task_cancel_token = cancel_token.clone();
        // SAFETY: The Tokio runtime must be initialized during FFI startup.
        #[allow(clippy::expect_used)]
        let runtime = crate::RUNTIME.get().expect("Tokio runtime not initialized");
        let _join_handle = runtime.spawn(async move {
            loop {
                tokio::select! {
                    _ = task_cancel_token.cancelled() => {
                        log::info!("FFI settings changes subscription cancelled");
                        break;
                    }
                    event = core_receiver.recv() => {
                        match event {
                            Some(SettingsChangedEvent::SavedDevicesChanged(list)) => {
                                let ffi_list = list.into_iter().map(|d| d.into()).collect();
                                listener.on_saved_devices_changed(ffi_list);
                            }
                            None => {
                                log::info!("FFI settings changes stream closed");
                                break;
                            }
                        }
                    }
                }
            }
        });

        Arc::new(SettingsListenerReceiverFfi { cancel_token })
    }

    /// Forgets a saved peer device by its record ID.
    pub async fn forget_saved_device(&self, record_id: u64) -> Result<(), DeviceToDeviceErrorFfi> {
        Ok(self.client.forget_saved_device(record_id).await?)
    }
}

/// Handle returned upon registering a settings change listener stream.
/// When this object is dropped or garbage collected, the JNI channel is closed.
#[derive(uniffi::Object)]
pub struct SettingsListenerReceiverFfi {
    cancel_token: CancellationToken,
}

impl Drop for SettingsListenerReceiverFfi {
    fn drop(&mut self) {
        self.cancel_token.cancel();
    }
}

/// Listener for receiving updates when settings change.
/// This is implemented in Kotlin and passed into Rust FFI.
#[uniffi::export(callback_interface)]
pub trait SettingsListenerFfi: Send + Sync {
    /// Callback triggered when saved devices list changes.
    fn on_saved_devices_changed(&self, saved_devices: Vec<SavedDeviceMetadataFfi>);
}

/// Callback interface implemented in Kotlin to stream HTTP body chunks sequentially.
#[uniffi::export(callback_interface)]
pub trait HttpBodyStreamReader: Send + Sync {
    /// Reads up to `max_bytes` into a vector chunk.
    /// Returns `None` or an empty vector on EOF.
    fn read_next_chunk(&self, max_bytes: u32) -> Result<Option<Vec<u8>>, DeviceToDeviceErrorFfi>;
}

pub(super) type ReadNextChunkFuture = std::pin::Pin<
    Box<
        dyn std::future::Future<
                Output = Result<
                    Result<Option<Vec<u8>>, DeviceToDeviceErrorFfi>,
                    tokio::task::JoinError,
                >,
            > + Send
            + Sync
            + 'static,
    >,
>;

/// Helper state for managing chunked async reads and futures.
#[derive(Default)]
pub struct ChunkedAsyncReaderState {
    pub(crate) current_chunk: Option<(Vec<u8>, usize)>,
    pub(crate) future: Option<ReadNextChunkFuture>,
}

impl ChunkedAsyncReaderState {
    /// Creates a new `ChunkedAsyncReaderState`.
    pub fn new() -> Self {
        Self { current_chunk: None, future: None }
    }

    /// Polls a chunk from the async reader.
    pub fn poll_read_chunk<F>(
        &mut self,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
        make_future: F,
    ) -> std::task::Poll<std::io::Result<()>>
    where
        F: FnOnce(usize) -> ReadNextChunkFuture,
    {
        if let Some((chunk, cursor)) = &mut self.current_chunk {
            let remaining = chunk.len() - *cursor;
            let to_write = std::cmp::min(remaining, buf.remaining());
            #[allow(clippy::indexing_slicing)]
            buf.put_slice(&chunk[*cursor..*cursor + to_write]);
            *cursor += to_write;
            if *cursor >= chunk.len() {
                self.current_chunk = None;
            }
            return std::task::Poll::Ready(Ok(()));
        }

        let fut = match self.future.as_mut() {
            Some(f) => f,
            None => {
                let limit = buf.remaining();
                self.future.insert(make_future(limit))
            }
        };

        match std::future::Future::poll(std::pin::Pin::new(fut), cx) {
            std::task::Poll::Ready(join_result) => {
                self.future = None;
                match join_result {
                    Ok(Ok(Some(chunk))) if !chunk.is_empty() => {
                        let to_write = std::cmp::min(chunk.len(), buf.remaining());
                        #[allow(clippy::indexing_slicing)]
                        buf.put_slice(&chunk[..to_write]);
                        if to_write < chunk.len() {
                            self.current_chunk = Some((chunk, to_write));
                        }
                        std::task::Poll::Ready(Ok(()))
                    }
                    Ok(Ok(_)) => std::task::Poll::Ready(Ok(())), // EOF
                    Ok(Err(e)) => std::task::Poll::Ready(Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionAborted,
                        e.to_string(),
                    ))),
                    Err(e) => std::task::Poll::Ready(Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionAborted,
                        e.to_string(),
                    ))),
                }
            }
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    }
}

/// Adapter converting `HttpBodyStreamReader` callback interface into `tokio::io::AsyncRead`.
pub struct FfiBodyAsyncReader {
    pub(crate) reader: Arc<dyn HttpBodyStreamReader>,
    pub(crate) state: ChunkedAsyncReaderState,
}

impl tokio::io::AsyncRead for FfiBodyAsyncReader {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let reader = self.reader.clone();
        self.state.poll_read_chunk(cx, buf, move |limit| {
            Box::pin(tokio::task::spawn_blocking(move || reader.read_next_chunk(limit as u32)))
        })
    }
}

/// Represents the HTTP methods for V2 FFI.
#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethodFfi {
    /// GET method.
    Get,
    /// POST method.
    Post,
    /// PUT method.
    Put,
    /// DELETE method.
    Delete,
    /// PATCH method.
    Patch,
    /// HEAD method.
    Head,
    /// OPTIONS method.
    Options,
    /// TRACE method.
    Trace,
}

impl From<HttpMethodFfi> for nearby_core::api::HttpMethod {
    fn from(value: HttpMethodFfi) -> Self {
        match value {
            HttpMethodFfi::Get => nearby_core::api::HttpMethod::Get,
            HttpMethodFfi::Post => nearby_core::api::HttpMethod::Post,
            HttpMethodFfi::Put => nearby_core::api::HttpMethod::Put,
            HttpMethodFfi::Delete => nearby_core::api::HttpMethod::Delete,
            HttpMethodFfi::Patch => nearby_core::api::HttpMethod::Patch,
            HttpMethodFfi::Head => nearby_core::api::HttpMethod::Head,
            HttpMethodFfi::Options => nearby_core::api::HttpMethod::Options,
            HttpMethodFfi::Trace => nearby_core::api::HttpMethod::Trace,
        }
    }
}

impl From<nearby_core::api::HttpMethod> for HttpMethodFfi {
    fn from(value: nearby_core::api::HttpMethod) -> Self {
        match value {
            nearby_core::api::HttpMethod::Get => HttpMethodFfi::Get,
            nearby_core::api::HttpMethod::Post => HttpMethodFfi::Post,
            nearby_core::api::HttpMethod::Put => HttpMethodFfi::Put,
            nearby_core::api::HttpMethod::Delete => HttpMethodFfi::Delete,
            nearby_core::api::HttpMethod::Patch => HttpMethodFfi::Patch,
            nearby_core::api::HttpMethod::Head => HttpMethodFfi::Head,
            nearby_core::api::HttpMethod::Options => HttpMethodFfi::Options,
            nearby_core::api::HttpMethod::Trace => HttpMethodFfi::Trace,
        }
    }
}

/// Represents an HTTP request for V2 FFI.
#[derive(uniffi::Record)]
pub struct HttpRequestFfi {
    /// The HTTP method.
    pub method: HttpMethodFfi,
    /// The request path.
    pub path: String,
    /// The request headers.
    pub headers: std::collections::HashMap<String, String>,
    /// Optional Content-Type header.
    pub content_type: Option<String>,
    /// Optional HTTP request body received from the peer.
    pub body: Option<Arc<HttpBodyFfi>>,
}

impl HttpRequestFfi {
    /// Converts this FFI request into a core `HttpRequest`.
    pub fn try_into_core(
        self,
        body: Option<Box<dyn HttpBodyStreamReader>>,
    ) -> Result<nearby_core::api::HttpRequest, DeviceToDeviceErrorFfi> {
        use nearby_core::api::{HttpRequest, LengthEncoding};
        let method = self.method.into();
        let mut builder = HttpRequest::builder(method, self.path);
        for (k, v) in self.headers {
            builder = builder.add_header(k, v);
        }
        if let Some(content_type) = self.content_type {
            builder = builder.set_content_type(content_type);
        }
        if let Some(body_ffi) = self.body {
            if let Some(reader) = body_ffi.take_inner_reader() {
                builder = builder.set_length_encoding(LengthEncoding::Chunked);
                builder = builder.set_body(reader);
            }
        } else if let Some(body) = body {
            builder = builder.set_length_encoding(LengthEncoding::Chunked);
            builder = builder.set_body(FfiBodyAsyncReader {
                reader: Arc::from(body),
                state: ChunkedAsyncReaderState::new(),
            });
        }
        Ok(builder.build())
    }
}

/// Creates an `HttpBodyFfi` from an OS file descriptor (e.g., read end of a pipe).
#[uniffi::export]
pub fn create_body_from_fd(fd: i32) -> Result<Arc<HttpBodyFfi>, DeviceToDeviceErrorFfi> {
    if fd < 0 {
        return Err(DeviceToDeviceErrorFfi::InvalidArgument("Invalid file descriptor".to_string()));
    }
    #[cfg(unix)]
    let file = {
        use std::os::fd::FromRawFd;
        #[allow(unsafe_code)]
        // SAFETY: `fd` is verified to be a valid non-negative file descriptor.
        let owned_fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
        std::fs::File::from(owned_fd)
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::io::FromRawHandle;
        #[allow(unsafe_code)]
        // SAFETY: `fd` is verified to be a valid file handle descriptor.
        unsafe {
            std::fs::File::from_raw_handle(fd as isize as *mut std::ffi::c_void)
        }
    };
    let async_file = tokio::fs::File::from_std(file);
    Ok(Arc::new(HttpBodyFfi { reader: AsyncMutex::new(Box::new(async_file)) }))
}

/// FFI wrapper around an HTTP body stream reader.
#[derive(uniffi::Object)]
pub struct HttpBodyFfi {
    pub(crate) reader: AsyncMutex<Box<dyn tokio::io::AsyncRead + Send + Sync + Unpin>>,
}

fn create_pipe() -> Result<[i32; 2], std::io::Error> {
    let mut fds = [0i32; 2];
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        #[allow(unsafe_code)]
        // SAFETY: `fds` is a valid 2-element array pointer for receiving pipe file descriptors.
        let res = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
        if res == 0 {
            Ok(fds)
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    {
        #[allow(unsafe_code)]
        // SAFETY: `fds` is a valid 2-element array pointer for receiving pipe file descriptors.
        let res = unsafe { libc::pipe(fds.as_mut_ptr()) };
        if res == 0 {
            #[allow(unsafe_code)]
            // SAFETY: `fds` contains valid file descriptors returned by `pipe`.
            unsafe {
                let _ = libc::fcntl(fds[0], libc::F_SETFD, libc::FD_CLOEXEC);
                let _ = libc::fcntl(fds[1], libc::F_SETFD, libc::FD_CLOEXEC);
            }
            Ok(fds)
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(target_os = "windows")]
    {
        #[allow(unsafe_code)]
        // SAFETY: `fds` is a valid 2-element array pointer for receiving pipe file descriptors.
        let res = unsafe { libc::pipe(fds.as_mut_ptr(), 1024 * 1024, libc::O_BINARY) };
        if res == 0 {
            Ok(fds)
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "ios",
        target_os = "macos",
        target_os = "windows"
    )))]
    {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Unsupported OS for pipe creation",
        ))
    }
}

impl HttpBodyFfi {
    pub(crate) fn take_inner_reader(
        &self,
    ) -> Option<Box<dyn tokio::io::AsyncRead + Send + Sync + Unpin>> {
        if let Ok(mut lock) = self.reader.try_lock() {
            Some(std::mem::replace(&mut *lock, Box::new(tokio::io::empty())))
        } else {
            None
        }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl HttpBodyFfi {
    /// Reads up to `max_bytes` from the body stream.
    pub async fn read_next_chunk(
        &self,
        max_bytes: u32,
    ) -> Result<Option<Vec<u8>>, DeviceToDeviceErrorFfi> {
        use tokio::io::AsyncReadExt;
        let mut reader = self.reader.lock().await;
        let mut buf = vec![0u8; max_bytes as usize];
        match reader.read(&mut buf).await {
            Ok(0) => Ok(None),
            Ok(n) => {
                buf.truncate(n);
                Ok(Some(buf))
            }
            Err(e) => Err(DeviceToDeviceErrorFfi::ConnectionFailure(e.to_string())),
        }
    }

    /// Converts this HTTP body stream into an OS pipe read file descriptor.
    ///
    /// Under the hood, this creates a Unix pipe, streams the body asynchronously into the
    /// pipe's write end using Tokio, and returns the pipe's read file descriptor.
    pub fn to_pipe_fd(&self) -> Result<i32, DeviceToDeviceErrorFfi> {
        let mut reader_box = match self.take_inner_reader() {
            Some(r) => r,
            None => {
                return Err(DeviceToDeviceErrorFfi::ConnectionFailure(
                    "Failed to acquire HTTP body reader lock".to_string(),
                ));
            }
        };

        let [read_fd, write_fd] = create_pipe().map_err(|e| {
            DeviceToDeviceErrorFfi::ConnectionFailure(format!("Failed to create pipe: {e}"))
        })?;

        let _ = std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(r) => r,
                Err(_) => {
                    #[allow(unsafe_code)]
                    // SAFETY: `write_fd` is a valid open pipe file descriptor.
                    unsafe {
                        let _ = libc::close(write_fd);
                    }
                    return;
                }
            };
            rt.block_on(async move {
                use tokio::io::AsyncReadExt;
                let mut buf = vec![0u8; 1024 * 1024];
                loop {
                    match reader_box.read(&mut buf).await {
                        Ok(0) => break,
                        Ok(n) => {
                            let mut written = 0;
                            while written < n {
                                if let Some(slice) = buf.get(written..n) {
                                    #[cfg(target_os = "windows")]
                                    let write_count = (n - written) as libc::c_uint;
                                    #[cfg(not(target_os = "windows"))]
                                    let write_count = n - written;

                                    #[allow(unsafe_code)]
                                    // SAFETY: `write_fd` is a valid pipe write descriptor, and the buffer slice is valid.
                                    let res = unsafe {
                                        libc::write(
                                            write_fd,
                                            slice.as_ptr() as *const libc::c_void,
                                            write_count,
                                        )
                                    };
                                    if res <= 0 {
                                        break;
                                    }
                                    written += res as usize;
                                } else {
                                    break;
                                }
                            }
                            if written < n {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                #[allow(unsafe_code)]
                // SAFETY: `write_fd` is a valid open pipe file descriptor.
                unsafe {
                    let _ = libc::close(write_fd);
                }
            });
        });

        Ok(read_fd)
    }
}

/// Represents an HTTP response for V2 FFI.
#[derive(uniffi::Record)]
pub struct HttpResponseFfi {
    /// The HTTP status code.
    pub status_code: u16,
    /// The response headers.
    pub headers: std::collections::HashMap<String, String>,
    /// Optional HTTP response body.
    pub body: Option<Arc<HttpBodyFfi>>,
}

impl HttpResponseFfi {
    /// Converts a core `HttpResponse` into an FFI `HttpResponseFfi`.
    pub fn from_core(mut res: nearby_core::api::HttpResponse) -> Self {
        let status_code = res.status_code().as_u16();
        let mut headers = std::collections::HashMap::new();
        for (k, v) in res.header().iter() {
            let _ = headers.insert(k.to_string(), v.to_string());
        }
        let body = res
            .take_body()
            .map(|body| Arc::new(HttpBodyFfi { reader: AsyncMutex::new(body.into_reader()) }));
        Self { status_code, headers, body }
    }
}

/// Events that can occur on a `ServerSideClientSessionFfi`.
#[derive(uniffi::Enum)]
pub enum ServerSideClientSessionEventFfi {
    /// An incoming HTTP request.
    Http {
        /// Handler for responding to the request.
        handler: Arc<HttpRequestHandlerFfi>,
    },
}

/// Handler for responding to an incoming HTTP request on the server side.
#[derive(uniffi::Object)]
pub struct HttpRequestHandlerFfi {
    pub(crate) handler: AsyncMutex<Option<Box<dyn HttpRequestHandler>>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl HttpRequestHandlerFfi {
    /// Returns the received HTTP request and body.
    pub async fn take_request(&self) -> Result<HttpRequestFfi, DeviceToDeviceErrorFfi> {
        let handler = self.handler.lock().await;
        if let Some(handler) = handler.as_ref() {
            let mut req = handler.take_request().ok_or(DeviceToDeviceErrorFfi::InvalidHandle)?;
            let method = req.method().into();
            let mut headers = std::collections::HashMap::new();
            for (k, v) in req.header().iter() {
                let _ = headers.insert(k.to_string(), v.to_string());
            }
            let content_type = req.body().map(|b| b.content_type().to_string());
            let body = req
                .take_body()
                .map(|body| Arc::new(HttpBodyFfi { reader: AsyncMutex::new(body.into_reader()) }));
            Ok(HttpRequestFfi { method, path: req.path().to_string(), headers, content_type, body })
        } else {
            Err(DeviceToDeviceErrorFfi::InvalidHandle)
        }
    }

    /// Sends the HTTP response back to the peer.
    pub async fn respond(
        &self,
        status_code: u16,
        headers: std::collections::HashMap<String, String>,
        body: Option<Box<dyn HttpBodyStreamReader>>,
    ) -> Result<(), DeviceToDeviceErrorFfi> {
        let mut handler = self.handler.lock().await;
        if let Some(handler) = handler.take() {
            let mut builder = nearby_core::api::HttpResponse::builder(
                nearby_core::api::StatusCode::new(status_code),
            );
            for (k, v) in headers {
                builder = builder.add_header(k, v);
            }
            if let Some(body) = body {
                builder = builder.set_body(FfiBodyAsyncReader {
                    reader: Arc::from(body),
                    state: ChunkedAsyncReaderState::new(),
                });
            }

            let core_resp = builder.build();
            handler
                .respond(core_resp)
                .await
                .map_err(|e| DeviceToDeviceErrorFfi::ConnectionFailure(e.to_string()))?;
            Ok(())
        } else {
            Err(DeviceToDeviceErrorFfi::InvalidHandle)
        }
    }

    /// Sends the HTTP response back to the peer using an `HttpBodyFfi` (e.g. created from an OS pipe).
    pub async fn respond_with_body(
        &self,
        status_code: u16,
        headers: std::collections::HashMap<String, String>,
        body: Option<Arc<HttpBodyFfi>>,
    ) -> Result<(), DeviceToDeviceErrorFfi> {
        let mut handler = self.handler.lock().await;
        if let Some(handler) = handler.take() {
            let mut builder = nearby_core::api::HttpResponse::builder(
                nearby_core::api::StatusCode::new(status_code),
            );
            for (k, v) in headers {
                builder = builder.add_header(k, v);
            }
            if let Some(body_ffi) = body {
                if let Some(reader) = body_ffi.take_inner_reader() {
                    builder = builder.set_body(reader);
                }
            }

            let core_resp = builder.build();
            handler
                .respond(core_resp)
                .await
                .map_err(|e| DeviceToDeviceErrorFfi::ConnectionFailure(e.to_string()))?;
            Ok(())
        } else {
            Err(DeviceToDeviceErrorFfi::InvalidHandle)
        }
    }
}

/// FFI-friendly telemetry client interface.
#[uniffi::export(callback_interface)]
pub trait TelemetryClientFfi: Send + Sync {
    /// Logs a serialized `PresenceClientLog` proto.
    fn log(&self, log_bytes: Vec<u8>) -> Result<(), DeviceToDeviceErrorFfi>;
}

pub(crate) struct TelemetryClientWrapper {
    pub(crate) ffi_client: Arc<dyn TelemetryClientFfi>,
}

#[async_trait::async_trait]
impl nearby_core::TelemetryClient for TelemetryClientWrapper {
    async fn log(&mut self, log: core_analytics_proto::BetoCoreLog) -> Result<(), anyhow::Error> {
        use protobuf::Serialize as _;
        let bytes =
            log.serialize().map_err(|e| anyhow::anyhow!("Failed to serialize proto: {e:?}"))?;
        let ffi_client = Arc::clone(&self.ffi_client);
        tokio::task::spawn_blocking(move || ffi_client.log(bytes))
            .await
            .map_err(|e| anyhow::anyhow!("Telemetry task spawn error: {e:?}"))?
            .map_err(|e| anyhow::anyhow!("FFI telemetry error: {e:?}"))
    }
}

/// Initializes the telemetry client for analytics logging.
#[uniffi::export]
pub fn init_telemetry_client(telemetry_client: Box<dyn TelemetryClientFfi>) {
    let wrapper = TelemetryClientWrapper { ffi_client: Arc::from(telemetry_client) };
    nearby_core::init_telemetry_client(Some(Box::new(wrapper)));
}

#[cfg(all(test, unix))]
mod pipe_tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn test_create_body_from_fd_and_to_pipe_fd() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::fd::FromRawFd;

        let test_data = b"Hello, zero-copy OS pipe HTTP body transfer!".to_vec();

        // 1. Create a pipe to simulate incoming InputStream in Kotlin
        let [read_fd, write_fd] = create_pipe()?;

        // Write test data to pipe in background
        let test_data_clone = test_data.clone();
        let _ = std::thread::spawn(move || {
            use std::io::Write;
            #[allow(unsafe_code)]
            // SAFETY: `write_fd` is a valid open file descriptor created by `pipe2`.
            let mut file = unsafe { std::fs::File::from_raw_fd(write_fd) };
            let _ = file.write_all(&test_data_clone);
        });

        // 2. Wrap read_fd in HttpBodyFfi
        let body_ffi = create_body_from_fd(read_fd)?;

        // 3. Convert HttpBodyFfi to pipe read_fd
        let out_read_fd = body_ffi.to_pipe_fd()?;

        // 4. Read all bytes from out_read_fd using AsyncRead
        #[allow(unsafe_code)]
        // SAFETY: `out_read_fd` is a valid file descriptor returned by `to_pipe_fd()`.
        let owned_fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(out_read_fd) };
        let mut async_reader = tokio::fs::File::from_std(std::fs::File::from(owned_fd));

        let mut result_buf = Vec::new();
        let _ = async_reader.read_to_end(&mut result_buf).await?;

        assert_eq!(result_buf, test_data);
        Ok(())
    }

    #[tokio::test]
    async fn test_to_pipe_fd_when_locked_returns_error() -> Result<(), Box<dyn std::error::Error>> {
        let [read_fd, write_fd] = create_pipe()?;

        let body_ffi = create_body_from_fd(read_fd)?;
        let _guard = body_ffi.reader.lock().await;

        let res = body_ffi.to_pipe_fd();
        assert!(res.is_err());

        #[allow(unsafe_code)]
        // SAFETY: `write_fd` is a valid file descriptor.
        unsafe {
            let _ = libc::close(write_fd);
        }

        Ok(())
    }
}
