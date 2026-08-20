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
#![allow(unused_variables)]

use crate::api::{
    AuthenticationResult, ClientSession, ClientSessionId, DeviceToDeviceError, HttpRequest,
    HttpResponse, OptimizationProfile, ServiceId as ServiceIdV2, Session, SessionConfig,
    WebTransportSession,
};

use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::session::session_manager::{SessionManagerImpl, SessionManagerInner};
use crate::session::transport::ClientPeerTransport;
use crate::session::SessionError;
use crate::session::SessionManager;
use async_trait::async_trait;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(super) struct ClientSessionImplInner {
    session_manager: Arc<SessionManagerInner>,

    service_id: ServiceIdV2,
    device_unique_id: DeviceUniqueId,
    identity_handle: Option<IdentityHandle>,
    session_config: SessionConfig,
    client_peer_transport: Arc<dyn ClientPeerTransport>,

    session_id: ClientSessionId,
    cleaned_up: AtomicBool,
    pub(super) close_tx: Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>>,
}

impl ClientSessionImplInner {
    pub(super) fn new(
        session_manager: Arc<SessionManagerInner>,
        service_id: ServiceIdV2,
        device_unique_id: DeviceUniqueId,
        identity_handle: Option<IdentityHandle>,
        session_config: SessionConfig,
        client_peer_transport: Arc<dyn ClientPeerTransport>,
        session_id: ClientSessionId,
    ) -> Self {
        Self {
            session_manager,
            service_id,
            device_unique_id,
            identity_handle,
            session_config,
            client_peer_transport,
            session_id,
            cleaned_up: AtomicBool::new(false),
            close_tx: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub(super) fn generate_session_id() -> ClientSessionId {
        let random_id = rand::random::<u64>();
        ClientSessionId(hex::encode(random_id.to_le_bytes()))
    }

    pub(super) async fn close(&self) {
        if !self.cleaned_up.swap(true, Ordering::SeqCst) {
            self.session_manager
                .remove_client_session_and_update(&self.device_unique_id, &self.session_id)
                .await;
            if let Some(tx) = self.close_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(());
            }
        }
    }
}

impl Drop for ClientSessionImplInner {
    fn drop(&mut self) {
        if !self.cleaned_up.swap(true, Ordering::SeqCst) {
            let session_manager = self.session_manager.clone();
            let device_unique_id = self.device_unique_id.clone();
            let session_id = self.session_id.clone();
            if let Some(tx) = self.close_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(());
            }
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                std::mem::drop(handle.spawn(async move {
                    session_manager
                        .remove_client_session_and_update(&device_unique_id, &session_id)
                        .await;
                }));
            } else {
                log::warn!(
                    "ClientSessionImplInner dropped outside of a tokio runtime context for session {session_id:?}",
                );
            }
        }
    }
}

pub(super) struct ClientSessionImpl {
    pub(super) inner: ClientSessionImplInner,
}

#[async_trait]
impl Session for ClientSessionImpl {
    fn client_session_id(&self) -> &crate::api::ClientSessionId {
        &self.inner.session_id
    }

    /// Explicitly closes the session and awaits the physical/logical cleanup.
    async fn close(&self) {
        self.inner.close().await;
    }

    fn on_closed(&self) -> Option<tokio::sync::oneshot::Receiver<()>> {
        let mut guard = self.inner.close_tx.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() && !self.inner.cleaned_up.load(Ordering::SeqCst) {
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
        if self.inner.cleaned_up.load(Ordering::SeqCst) {
            return Err(DeviceToDeviceError::ConnectionFailure(
                "Session is already closed".to_string(),
            ));
        }

        self.inner
            .client_peer_transport
            .send_http_request(self.inner.session_id.clone(), request)
            .await
            .map_err(|e| SessionError::from(e).into())
    }

    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError> {
        if self.inner.cleaned_up.load(Ordering::SeqCst) {
            return Err(DeviceToDeviceError::ConnectionFailure(
                "Session is already closed".to_string(),
            ));
        }
        todo!()
    }

    async fn split_session(
        &self,
        optimization_profile: OptimizationProfile,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn ClientSession>, DeviceToDeviceError> {
        if self.inner.cleaned_up.load(Ordering::SeqCst) {
            return Err(DeviceToDeviceError::ConnectionFailure(
                "Session is already closed".to_string(),
            ));
        }
        let sm = SessionManagerImpl { inner: self.inner.session_manager.clone() };
        let res = sm
            .create_session(
                self.inner.service_id,
                self.inner.device_unique_id.clone(),
                self.inner.identity_handle.clone(),
                optimization_profile,
                self.inner.session_config.clone(),
                cancellation_token,
            )
            .await
            .map_err(DeviceToDeviceError::from)?;
        match res {
            AuthenticationResult::Authenticated { session, .. } => Ok(session),
            AuthenticationResult::PinCodeCompareRequired { .. } => {
                unreachable!("Split session should not require pin code comparison")
            }
        }
    }
}
