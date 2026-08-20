// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use super::HttpRequestReceiver;
use crate::api::HttpRequestHandler;
use crate::session::v0_3::transport::ServerPeerTransport;
use crate::ClientSessionId;
use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Implementation of [`ServerPeerTransport`] using HTTP/3.
pub(crate) struct ServerPeerTransportImpl {
    http_request_rx: Option<mpsc::Receiver<(ClientSessionId, Box<dyn HttpRequestHandler>)>>,
    http_request_monitor_task: JoinHandle<()>,
}

impl Drop for ServerPeerTransportImpl {
    fn drop(&mut self) {
        self.http_request_monitor_task.abort();
    }
}

impl ServerPeerTransportImpl {
    /// Creates a new `ServerPeerTransportImpl` and spawns a background worker
    /// to poll incoming requests and populate the HTTP request receiver.
    #[allow(dead_code)]
    pub(crate) fn new(mut request_rx: HttpRequestReceiver) -> Self {
        let (http_request_tx, http_request_rx) = mpsc::channel(64);

        let http_request_monitor_task = tokio::spawn(async move {
            while let Some((request, responder)) = request_rx.recv().await {
                match super::utils::convert_http3_request(request) {
                    Ok((client_session_id, api_request)) => {
                        let handler: Box<dyn HttpRequestHandler> =
                            Box::new(HttpRequestHandlerImpl::new(api_request, responder));

                        if http_request_tx.send((client_session_id, handler)).await.is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        log::error!(
                            "v0_3 ServerPeerTransportImpl: Failed to convert HTTP request: {e:?}"
                        );
                    }
                }
            }
        });

        Self { http_request_rx: Some(http_request_rx), http_request_monitor_task }
    }
}

#[async_trait]
impl ServerPeerTransport for ServerPeerTransportImpl {
    fn take_http_request_receiver(
        &mut self,
    ) -> Option<mpsc::Receiver<(ClientSessionId, Box<dyn HttpRequestHandler>)>> {
        self.http_request_rx.take()
    }
}

use std::sync::Mutex;
use tokio::sync::Mutex as AsyncMutex;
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
        let http3_response =
            crate::session::v0_3::transport::utils::convert_api_http_response(response)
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
