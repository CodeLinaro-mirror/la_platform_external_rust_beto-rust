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
// See the License for the specific language governing permissions and
// limitations under the License.
//

//! This module implements logical client-side session structures.
//!
//! A logical client session runs inside a multiplexed physical device session.
//! `PendingClientSession` is used during session establishment to handle authentication events
//! and cancellation, resulting in either a `PinCompareHandlerImpl` or an active `ClientSessionImpl`.

use crate::session::v0_3::device_session::DeviceSession;
use crate::session::v0_3::transport::PinCode;
use crate::session::v0_3::transport::TransportError;
use crate::session::SessionError;
use crate::{
    AuthenticationResult, ClientSession, ClientSessionId, DeviceInfo, DeviceToDeviceError,
    HttpRequest, HttpResponse, OptimizationProfile, PinCompareHandler, Session, SessionConfig,
    WebTransportSession,
};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::ServiceId;

/// Reason why a client session was closed or failed to establish.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(super) enum SessionCloseReason {
    /// The session was closed by the remote peer.
    ClosedByPeer,
    /// Authentication or PIN comparison failed.
    AuthenticationFailed(SessionError),
    /// A generic connection failure occurred on the underlying path.
    ConnectionFailed(SessionError),
}

/// Events received during the client session establishment phase.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(super) enum SessionConnectionEvent {
    /// The session was closed or failed to establish.
    Closed(SessionCloseReason),
    /// A PIN code verification has been requested.
    PinCodeRequired {
        /// The raw PIN code string.
        pin_code: PinCode,
        /// Any unsecured metadata payload received from the peer.
        unsecured_metadata: Option<Vec<u8>>,
    },
    /// The session was successfully authenticated.
    Authenticated {
        /// Any unsecured metadata payload received from the peer.
        unsecured_metadata: Option<Vec<u8>>,
    },
}

/// A client session that is in the process of being established.
///
/// It monitors a cancellation token from the API caller and a channel of incoming [`SessionConnectionEvent`]s.
#[allow(dead_code)]
pub(super) struct PendingClientSession {
    /// Unique identifier for this client session.
    session_id: u64,
    /// The service ID requesting this session.
    service_id: ServiceId,
    /// Configuration parameter settings.
    session_config: SessionConfig,
    /// Handle to the underlying physical device session.
    device_session: Arc<dyn DeviceSession>,
    /// Cancellation token provided by the API caller.
    cancellation_token: CancellationToken,
    /// Receiver channel yielding session establishment events.
    session_event_receiver: mpsc::Receiver<SessionConnectionEvent>,
    /// Tracked peer device information.
    device_info: DeviceInfo,
}

impl PendingClientSession {
    /// Constructs a new `PendingClientSession`.
    #[allow(dead_code)]
    pub fn new(
        session_id: u64,
        service_id: ServiceId,
        device_session: Arc<dyn DeviceSession>,
        session_config: SessionConfig,
        cancellation_token: CancellationToken,
        session_event_receiver: mpsc::Receiver<SessionConnectionEvent>,
        device_info: DeviceInfo,
    ) -> Self {
        Self {
            session_id,
            service_id,
            session_config,
            device_session,
            cancellation_token,
            session_event_receiver,
            device_info,
        }
    }

    /// Drives the session establishment to completion, responding to cancellation or events.
    ///
    /// # Returns
    /// A [Result] indicating either an active session, a PIN comparison prompt, or an establishment error.
    #[allow(dead_code)]
    pub(super) async fn wait_for_result(
        mut self,
    ) -> Result<AuthenticationResult<Box<dyn ClientSession>>, SessionError> {
        tokio::select! {
            _ = self.cancellation_token.cancelled() => {
                self.device_session.remove_session(self.session_id, true).await;
                Err(SessionError::Cancelled)
            }
            event = self.session_event_receiver.recv() => {
                match event {
                    Some(SessionConnectionEvent::PinCodeRequired {
                        pin_code,
                        unsecured_metadata,
                    }) => {
                        let pin_compare_handler = PinCompareHandlerImpl {
                            session_id: self.session_id,
                            service_id: self.service_id,
                            device_session: self.device_session,
                            session_config: self.session_config.clone(),
                            pin_code,
                            unsecured_metadata,
                            session_event_receiver: self.session_event_receiver,
                            device_info: self.device_info.clone(),
                        client_session_id: self.session_id.into(),};
                        Ok(AuthenticationResult::PinCodeCompareRequired {
                            pin_compare_handler: Box::new(pin_compare_handler),
                        })
                    }
                    Some(SessionConnectionEvent::Authenticated {
                        unsecured_metadata,
                    }) => {
                        Ok(AuthenticationResult::Authenticated {
                            session: Box::new(ClientSessionImpl::new(
                                self.session_id,
                                self.service_id,
                                self.session_config,
                                self.device_session,
                                self.session_event_receiver,
                            )),
                            pin_code: None,
                            unsecured_metadata,
                        })
                    }
                    Some(SessionConnectionEvent::Closed(reason)) => match reason {
                        SessionCloseReason::ClosedByPeer => Err(SessionError::SessionTornDown),
                        SessionCloseReason::AuthenticationFailed(err) => Err(err),
                        SessionCloseReason::ConnectionFailed(err) => Err(err),
                    },
                    None => {
                        Err(SessionError::Internal("Session event receiver closed".into()))
                    }
                }
            }
        }
    }
}

/// Concrete handler for managing user-facing Out-of-band PIN code comparison.
pub(super) struct PinCompareHandlerImpl {
    /// Unique identifier of the associated client session.
    session_id: u64,
    /// Sponsoring service identifier.
    service_id: ServiceId,
    /// Reference to the parent device session.
    device_session: Arc<dyn DeviceSession>,
    /// Active configuration profile settings.
    session_config: SessionConfig,
    /// The raw string code to display.
    pin_code: PinCode,
    /// Peer unsecured metadata bytes.
    unsecured_metadata: Option<Vec<u8>>,
    /// Receiver channel for subsequent connection signals.
    session_event_receiver: mpsc::Receiver<SessionConnectionEvent>,
    /// Tracked peer device information.
    device_info: DeviceInfo,
    client_session_id: ClientSessionId,
}

impl std::fmt::Debug for PinCompareHandlerImpl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PinCompareHandlerImpl")
            .field("session_id", &self.session_id)
            .field("service_id", &self.service_id)
            .field("pin_code", &self.pin_code)
            .field("unsecured_metadata", &self.unsecured_metadata)
            .field("device_info", &self.device_info)
            .finish()
    }
}

#[async_trait]
impl PinCompareHandler<Box<dyn ClientSession>> for PinCompareHandlerImpl {
    fn client_session_id(&self) -> &ClientSessionId {
        &self.client_session_id
    }

    fn device_info(&self) -> &DeviceInfo {
        &self.device_info
    }

    fn pin_code(&self) -> &str {
        &self.pin_code.0
    }

    fn unsecured_metadata(&self) -> Option<&[u8]> {
        self.unsecured_metadata.as_deref()
    }

    async fn accept(mut self: Box<Self>) -> Result<Box<dyn ClientSession>, DeviceToDeviceError> {
        self.device_session.clone().accept_session(self.session_id).await?;

        match self.session_event_receiver.recv().await {
            Some(SessionConnectionEvent::Authenticated { .. }) => {
                Ok(Box::new(ClientSessionImpl::new(
                    self.session_id,
                    self.service_id,
                    self.session_config,
                    self.device_session,
                    self.session_event_receiver,
                )))
            }
            Some(SessionConnectionEvent::Closed(reason)) => {
                let err = match reason {
                    SessionCloseReason::ClosedByPeer => SessionError::SessionTornDown,
                    SessionCloseReason::AuthenticationFailed(e) => e,
                    SessionCloseReason::ConnectionFailed(e) => e,
                };
                Err(err.into())
            }
            _ => Err(SessionError::Internal("Session event receiver closed".into()).into()),
        }
    }

    async fn reject(self: Box<Self>) {
        self.device_session.remove_session(self.session_id, false).await;
    }
}

#[derive(Clone)]
pub(super) struct DeviceSessionHandle(Arc<std::sync::Mutex<Option<Arc<dyn DeviceSession>>>>);

impl DeviceSessionHandle {
    fn new(session: Arc<dyn DeviceSession>) -> Self {
        Self(Arc::new(std::sync::Mutex::new(Some(session))))
    }

    fn take(&self) -> Option<Arc<dyn DeviceSession>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn get(&self) -> Result<Arc<dyn DeviceSession>, DeviceToDeviceError> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or_else(|| {
            DeviceToDeviceError::ConnectionFailure("Session is already closed".to_string())
        })
    }
}

/// Active logical client session implementation running on top of a V3 device session.
pub(super) struct ClientSessionImpl {
    /// Unique identifier for this client session.
    pub(super) session_id: u64,
    /// Sponsoring service ID.
    pub(super) service_id: ServiceId,
    /// Active configuration profile settings.
    pub(super) session_config: SessionConfig,
    /// Handle to the underlying physical device session.
    pub(super) device_session: DeviceSessionHandle,

    client_session_id: ClientSessionId,
    session_close_monitor_task: JoinHandle<()>,
    close_tx: Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>>,
}

impl Drop for ClientSessionImpl {
    fn drop(&mut self) {
        self.session_close_monitor_task.abort();
        if let Some(tx) = self.close_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(());
        }
    }
}

impl ClientSessionImpl {
    pub(super) fn new(
        session_id: u64,
        service_id: ServiceId,
        session_config: SessionConfig,
        device_session: Arc<dyn DeviceSession>,
        mut session_event_receiver: mpsc::Receiver<SessionConnectionEvent>,
    ) -> Self {
        let device_session_ref = DeviceSessionHandle::new(device_session);
        let device_session_clone = device_session_ref.clone();
        let session_id_clone = session_id;
        let close_tx = Arc::new(std::sync::Mutex::new(None::<tokio::sync::oneshot::Sender<()>>));
        let close_tx_clone = close_tx.clone();
        let session_close_monitor_task = tokio::spawn(async move {
            while let Some(event) = session_event_receiver.recv().await {
                if let SessionConnectionEvent::Closed(reason) = event {
                    log::info!("ClientSession {session_id_clone:?} closed: {reason:?}");
                    let ds = device_session_clone.take();
                    if let Some(ds) = ds {
                        ds.remove_session(session_id_clone, false).await;
                    }
                    if let Some(tx) =
                        close_tx_clone.lock().unwrap_or_else(|e| e.into_inner()).take()
                    {
                        let _ = tx.send(());
                    }
                    break;
                }
            }
        });

        Self {
            session_id,
            service_id,
            session_config,
            device_session: device_session_ref,
            client_session_id: session_id.into(),
            session_close_monitor_task,
            close_tx,
        }
    }
}

impl std::fmt::Debug for ClientSessionImpl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientSessionImpl")
            .field("session_id", &self.session_id)
            .field("service_id", &self.service_id)
            .field("session_config", &self.session_config)
            .finish()
    }
}

#[async_trait]
impl Session for ClientSessionImpl {
    fn client_session_id(&self) -> &ClientSessionId {
        &self.client_session_id
    }

    async fn close(&self) {
        if let Some(ds) = self.device_session.take() {
            ds.remove_session(self.session_id, false).await;
        }
        if let Some(tx) = self.close_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(());
        }
    }

    fn on_closed(&self) -> Option<tokio::sync::oneshot::Receiver<()>> {
        let mut guard = self.close_tx.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            let (tx, rx) = tokio::sync::oneshot::channel();
            *guard = Some(tx);
            Some(rx)
        } else {
            None
        }
    }
}

#[async_trait]
impl ClientSession for ClientSessionImpl {
    async fn send_request(
        &self,
        request: HttpRequest,
    ) -> Result<HttpResponse, DeviceToDeviceError> {
        let ds = self.device_session.get()?;
        ds.send_http_request(self.session_id, request).await
    }

    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError> {
        let ds = self.device_session.get()?;
        ds.create_web_transport_session().await
    }

    async fn split_session(
        &self,
        optimization_profile: OptimizationProfile,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn ClientSession>, DeviceToDeviceError> {
        let ds = self.device_session.get()?;
        ds.create_session(
            self.service_id,
            None,
            optimization_profile,
            self.session_config.clone(),
            cancellation_token,
        )
        .await
        .and_then(|auth_res| match auth_res {
            AuthenticationResult::Authenticated { session, .. } => Ok(session),
            _ => Err(SessionError::Internal(
                "split_session should return an authenticated session".into(),
            )),
        })
        .map_err(DeviceToDeviceError::from)
    }
}
