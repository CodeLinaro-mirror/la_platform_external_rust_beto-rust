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
    ClientSessionId, DeviceInfo, ServerSideClientSession, ServerSideClientSessionEvent, Session,
    VisibilityScope,
};
use async_trait::async_trait;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{mpsc, oneshot};

/// Concrete implementation of `ClientSession` for the server side.
///
/// This session maps to a specific client connection over the multiplexed HTTP/3 transport.
/// It receives stream events (such as HTTP requests) intended for its unique `client_session_id`.
pub(super) struct ServerSessionImpl {
    client_session_id: ClientSessionId,
    // Wrapped in an Arc to allow the server session to be cloneable (via `box_clone`)
    // while sharing the same event receiver stream.
    event_rx: Arc<AsyncMutex<mpsc::Receiver<ServerSideClientSessionEvent>>>,
    visibility_scope: VisibilityScope,
    device_info: DeviceInfo,
    cleaned_up: Arc<AtomicBool>,
    close_tx: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    close_rx: Arc<Mutex<Option<oneshot::Receiver<()>>>>,
}

impl ServerSessionImpl {
    pub(crate) fn new(
        client_session_id: ClientSessionId,
        event_rx: mpsc::Receiver<ServerSideClientSessionEvent>,
        visibility_scope: VisibilityScope,
        device_info: DeviceInfo,
    ) -> Self {
        let (close_tx, close_rx) = oneshot::channel();
        Self {
            client_session_id,
            event_rx: Arc::new(AsyncMutex::new(event_rx)),
            visibility_scope,
            device_info,
            cleaned_up: Arc::new(AtomicBool::new(false)),
            close_tx: Arc::new(Mutex::new(Some(close_tx))),
            close_rx: Arc::new(Mutex::new(Some(close_rx))),
        }
    }
}

#[async_trait]
impl Session for ServerSessionImpl {
    fn client_session_id(&self) -> &ClientSessionId {
        &self.client_session_id
    }

    async fn close(&self) {
        if let Some(tx) = self.close_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(());
        }
    }

    fn on_closed(&self) -> Option<oneshot::Receiver<()>> {
        let mut guard = self.close_rx.lock().unwrap_or_else(|e| e.into_inner());
        guard.take()
    }
}

impl Drop for ServerSessionImpl {
    fn drop(&mut self) {
        if Arc::strong_count(&self.close_tx) == 1 {
            if let Some(tx) = self.close_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(());
            }
        }
    }
}

#[async_trait]
impl ServerSideClientSession for ServerSessionImpl {
    fn box_clone(&self) -> Box<dyn ServerSideClientSession> {
        Box::new(Self {
            client_session_id: self.client_session_id.clone(),
            event_rx: self.event_rx.clone(),
            visibility_scope: self.visibility_scope,
            device_info: self.device_info.clone(),
            cleaned_up: self.cleaned_up.clone(),
            close_tx: self.close_tx.clone(),
            close_rx: self.close_rx.clone(),
        })
    }

    // TODO: need to get the device info for the server session:
    // - identity based device id and info from certificate (secure metadata)
    // - Stable session id comes from control message
    fn device(&self) -> &DeviceInfo {
        &self.device_info
    }

    fn visibility_scope(&self) -> VisibilityScope {
        self.visibility_scope
    }

    /// Awaits and yields the next incoming HTTP request or event routed to this session.
    async fn client_session_event(&self) -> Option<ServerSideClientSessionEvent> {
        self.event_rx.lock().await.recv().await
    }
}

/// Handles an incoming HTTP request routed to a `ServerSession`.
///
/// Bundles the parsed API `HttpRequest` with a single-use HTTP/3 `responder`, ensuring
/// that a response can be correctly written back to the stream that initiated the request.
pub(super) struct HttpRequestHandlerImpl {
    request: Mutex<Option<crate::api::HttpRequest>>,
    responder: AsyncMutex<Option<Box<dyn http3::v2::HttpResponder>>>,
}

impl HttpRequestHandlerImpl {
    pub(super) fn new(
        request: crate::api::HttpRequest,
        responder: Box<dyn http3::v2::HttpResponder>,
    ) -> Self {
        Self { request: Mutex::new(Some(request)), responder: AsyncMutex::new(Some(responder)) }
    }
}

#[async_trait]
impl crate::api::HttpRequestHandler for HttpRequestHandlerImpl {
    fn take_request(&self) -> Option<crate::api::HttpRequest> {
        self.request.lock().ok()?.take()
    }

    /// Sends the provided HTTP response back over the underlying transport stream.
    ///
    /// Consumes the internal responder, returning an error if called more than once.
    async fn respond(
        &self,
        response: crate::api::HttpResponse,
    ) -> Result<(), crate::api::DeviceToDeviceError> {
        let status = response.status_code();
        let http3_response = crate::session::transport::utils::convert_api_http_response(response)
            .await
            .map_err(|e| {
                crate::api::DeviceToDeviceError::ConnectionFailure(format!(
                    "Conversion failed: {e:?}"
                ))
            })?;

        let responder = {
            let mut guard = self.responder.lock().await;
            guard.take()
        };
        if let Some(responder) = responder {
            log::debug!("Oxide HttpRequestHandler responding with status={}", status.as_u16());
            responder.respond(http3_response).await.map_err(|e| {
                log::warn!("Oxide HttpRequestHandler respond error: {e:?}");
                crate::api::DeviceToDeviceError::ConnectionFailure(format!("Respond error: {e:?}"))
            })
        } else {
            log::warn!("Oxide HttpRequestHandler respond called twice or responder unavailable");
            Err(crate::api::DeviceToDeviceError::ConnectionFailure(
                "Responder unavailable or called twice".to_string(),
            ))
        }
    }
}
