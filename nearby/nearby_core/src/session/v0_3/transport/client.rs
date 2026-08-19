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

use super::HttpRequestSender;
use crate::session::v0_3::transport::{ClientPeerTransport, TransportError};
use crate::{ClientSessionId, DeviceToDeviceError, HttpRequest, HttpResponse, WebTransportSession};
use async_trait::async_trait;
use std::sync::Arc;

/// Implementation of [`ClientPeerTransport`] using HTTP/3.
pub(crate) struct ClientPeerTransportImpl {
    request_sender: Arc<dyn HttpRequestSender>,
}

impl ClientPeerTransportImpl {
    /// Creates a new `ClientPeerTransportImpl`.
    #[allow(dead_code)]
    pub(crate) fn new(request_sender: Arc<dyn HttpRequestSender>) -> Self {
        Self { request_sender }
    }
}

#[async_trait]
impl ClientPeerTransport for ClientPeerTransportImpl {
    async fn send_http_request(
        &self,
        client_session_id: u64,
        request: HttpRequest,
    ) -> Result<HttpResponse, TransportError> {
        log::debug!(
            "v0_3 ClientPeerTransportImpl sending HTTP request: method={:?}, path={}, session={client_session_id:?}",
            request.method(),
            request.path(),
        );

        let http3_req =
            super::utils::convert_http_request(&client_session_id.into(), request).await?;

        match self.request_sender.send_request(http3_req).await {
            Ok(http3_resp) => {
                log::debug!(
                    "v0_3 ClientPeerTransportImpl received HTTP response: status={}, session={client_session_id:?}",
                    http3_resp.status
                );
                let response = super::utils::convert_http_response(http3_resp)?;
                Ok(response)
            }
            Err(e) => {
                log::warn!(
                    "v0_3 ClientPeerTransportImpl HTTP request failed: err={e:?}, session={client_session_id:?}"
                );
                Err(TransportError::Http3(Arc::new(e)))
            }
        }
    }

    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError> {
        Err(DeviceToDeviceError::ConnectionFailure("WebTransport is not yet supported".to_string()))
    }
}
