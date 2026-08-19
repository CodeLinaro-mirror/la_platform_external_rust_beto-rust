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

use crate::session::v0_3::transport::client::ClientPeerTransportImpl;
use crate::session::v0_3::transport::HttpRequestSender;
use crate::session::v0_3::transport::{ClientPeerTransport, TransportError};
use async_trait::async_trait;
use http3::{
    Content, Headers as Http3Headers, Http3Error, HttpRequest as Http3Request,
    HttpResponse as Http3HttpResponse, Method as Http3Method,
};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncReadExt;

struct FakeRequestSender {
    response: Mutex<Option<Result<Http3HttpResponse, Http3Error>>>,
    last_request: Mutex<Option<Http3Request>>,
}

impl FakeRequestSender {
    fn new(response: Result<Http3HttpResponse, Http3Error>) -> Self {
        Self { response: Mutex::new(Some(response)), last_request: Mutex::new(None) }
    }
}

#[async_trait]
impl HttpRequestSender for FakeRequestSender {
    async fn send_request(&self, request: Http3Request) -> Result<Http3HttpResponse, Http3Error> {
        if let Ok(mut last_req) = self.last_request.lock() {
            *last_req = Some(request);
        }
        let Ok(mut resp_guard) = self.response.lock() else {
            return Err(Http3Error::StreamBlocked);
        };
        resp_guard.take().unwrap_or(Err(Http3Error::StreamBlocked))
    }
}

#[tokio::test]
async fn test_client_transport_send_request_success() {
    let mut headers = Http3Headers::new();
    headers.append("content-type", "application/octet-stream");
    let http3_resp = Http3HttpResponse {
        status: 200,
        headers,
        body: Some(Content::Bytes(b"response-body".to_vec())),
    };

    let fake_sender = Arc::new(FakeRequestSender::new(Ok(http3_resp)));
    let client_transport = ClientPeerTransportImpl::new(fake_sender.clone());

    let client_session_id = 1234u64;
    let req = crate::api::HttpRequest::builder(crate::api::HttpMethod::Get, "/hello").build();

    let result = client_transport.send_http_request(client_session_id, req).await;
    assert!(result.is_ok());
    let Ok(mut resp) = result else {
        return;
    };

    assert_eq!(resp.status_code().as_u16(), 200);

    // Check request sent to fake sender
    let sent_req = {
        let mut last_req_guard = if let Ok(g) = fake_sender.last_request.lock() {
            g
        } else {
            return;
        };
        last_req_guard.take()
    };
    assert!(sent_req.is_some());
    let Some(sent_req) = sent_req else {
        return;
    };
    assert_eq!(sent_req.method, Http3Method::Get);
    assert_eq!(sent_req.uri, "/d204000000000000/hello");

    // Check response content
    assert!(resp.body().is_some());
    let Some(body) = resp.body() else {
        return;
    };
    assert_eq!(body.content_type(), "application/octet-stream");

    let mut body_bytes = Vec::new();
    let read_res = body.reader().read_to_end(&mut body_bytes).await;
    assert!(read_res.is_ok());
    assert_eq!(body_bytes, b"response-body");
}

#[tokio::test]
async fn test_client_transport_send_request_failure() {
    let fake_sender = Arc::new(FakeRequestSender::new(Err(Http3Error::InvalidRequest(
        "bad request".to_string(),
    ))));
    let client_transport = ClientPeerTransportImpl::new(fake_sender);

    let client_session_id = 1234u64;
    let req = crate::api::HttpRequest::builder(crate::api::HttpMethod::Get, "/hello").build();

    let result = client_transport.send_http_request(client_session_id, req).await;
    assert!(result.is_err());
    let Err(err) = result else {
        return;
    };
    assert!(matches!(err, TransportError::Http3(_)));
}

#[tokio::test]
async fn test_client_transport_create_web_transport_session() {
    let fake_sender = Arc::new(FakeRequestSender::new(Err(Http3Error::StreamBlocked)));
    let client_transport = ClientPeerTransportImpl::new(fake_sender);

    let result = client_transport.create_web_transport_session().await;
    assert!(result.is_err());
    let Err(err) = result else {
        return;
    };
    assert_eq!(err.to_string(), "connection failure: WebTransport is not yet supported");
}
