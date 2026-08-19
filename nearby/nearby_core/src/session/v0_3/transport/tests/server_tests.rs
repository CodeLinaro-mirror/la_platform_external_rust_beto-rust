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

use crate::session::v0_3::transport::server::ServerPeerTransportImpl;
use crate::session::v0_3::transport::{ServerPeerTransport, TransportError};
use async_trait::async_trait;
use http3::{
    Content, Headers as Http3Headers, Http3Error, HttpRequest as Http3Request,
    HttpResponse as Http3HttpResponse, Method as Http3Method,
};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;

struct FakeHttpResponder {
    sent_response: Arc<Mutex<Option<Http3HttpResponse>>>,
}

#[async_trait]
impl http3::v2::HttpResponder for FakeHttpResponder {
    async fn respond(self: Box<Self>, response: Http3HttpResponse) -> Result<(), Http3Error> {
        if let Ok(mut guard) = self.sent_response.lock() {
            *guard = Some(response);
        }
        Ok(())
    }
}

#[tokio::test]
async fn test_server_transport_receive_and_respond_success() {
    let (tx, rx) = mpsc::channel(10);
    let mut server_transport = ServerPeerTransportImpl::new(rx);

    let http_rx = server_transport.take_http_request_receiver();
    assert!(http_rx.is_some());
    let Some(mut http_rx) = http_rx else {
        return;
    };

    // 1. Prepare and send http3 request
    let mut request_headers = Http3Headers::new();
    request_headers.append("custom-req-header", "req-value");
    let http3_req = Http3Request {
        method: Http3Method::Get,
        uri: "/session_123/hello-path".to_string(),
        headers: request_headers,
        body: Some(Content::Bytes(b"request-body".to_vec())),
    };

    let sent_response = Arc::new(Mutex::new(None));
    let fake_responder = Box::new(FakeHttpResponder { sent_response: sent_response.clone() });

    let send_res = tx.send((http3_req, fake_responder)).await;
    assert!(send_res.is_ok());

    // 2. Await and verify api request on the transport channel
    let recv_res = http_rx.recv().await;
    assert!(recv_res.is_some());
    let Some((client_session_id, handler)) = recv_res else {
        return;
    };
    assert_eq!(client_session_id.0, "session_123");

    let api_req = handler.take_request();
    assert!(api_req.is_some());
    let Some(mut api_req) = api_req else {
        return;
    };
    assert_eq!(api_req.method(), crate::api::HttpMethod::Get);
    assert_eq!(api_req.path(), "/hello-path");
    assert_eq!(api_req.header().get("custom-req-header"), Some("req-value"));

    assert!(api_req.body().is_some());
    let Some(req_body) = api_req.body() else {
        return;
    };
    let mut req_body_bytes = Vec::new();
    let read_res = req_body.reader().read_to_end(&mut req_body_bytes).await;
    assert!(read_res.is_ok());
    assert_eq!(req_body_bytes, b"request-body");

    // 3. Send back high-level api response via HttpRequestHandler
    let api_resp = crate::api::HttpResponse::builder(crate::api::StatusCode::new(200))
        .add_header("custom-resp-header", "resp-value")
        .set_content_type("text/plain")
        .set_length_encoding(crate::api::LengthEncoding::Fixed(13))
        .set_body(std::io::Cursor::new(b"response-body".to_vec()))
        .build();

    let respond_res = handler.respond(api_resp).await;
    assert!(respond_res.is_ok());

    // 4. Verify http3 responder received the correct converted response
    let http3_resp = {
        let mut sent_resp_guard = if let Ok(g) = sent_response.lock() {
            g
        } else {
            return;
        };
        sent_resp_guard.take()
    };
    assert!(http3_resp.is_some());
    let Some(http3_resp) = http3_resp else {
        return;
    };
    assert_eq!(http3_resp.status, 200);
    assert_eq!(
        http3_resp.headers.get("custom-resp-header"),
        Some(vec!["resp-value".to_string()].as_slice())
    );
    assert_eq!(
        http3_resp.headers.get("content-type"),
        Some(vec!["text/plain".to_string()].as_slice())
    );

    assert!(matches!(http3_resp.body, Some(Content::Bytes(_))));
    let Some(Content::Bytes(body_bytes)) = http3_resp.body else {
        return;
    };
    assert_eq!(body_bytes, b"response-body");
}

#[tokio::test]
async fn test_server_transport_invalid_request_ignored() {
    let (tx, rx) = mpsc::channel(10);
    let mut server_transport = ServerPeerTransportImpl::new(rx);

    let http_rx = server_transport.take_http_request_receiver();
    assert!(http_rx.is_some());
    let Some(mut http_rx) = http_rx else {
        return;
    };

    // 1. Send invalid request (no session ID in URI)
    let http3_req_invalid = Http3Request {
        method: Http3Method::Get,
        uri: "/invalid_no_session".to_string(),
        headers: Http3Headers::new(),
        body: None,
    };
    let sent_response_invalid = Arc::new(Mutex::new(None));
    let fake_responder_invalid =
        Box::new(FakeHttpResponder { sent_response: sent_response_invalid.clone() });

    let send_invalid = tx.send((http3_req_invalid, fake_responder_invalid)).await;
    assert!(send_invalid.is_ok());

    // 2. Send subsequent valid request
    let http3_req_valid = Http3Request {
        method: Http3Method::Get,
        uri: "/session_456/valid".to_string(),
        headers: Http3Headers::new(),
        body: None,
    };
    let sent_response_valid = Arc::new(Mutex::new(None));
    let fake_responder_valid =
        Box::new(FakeHttpResponder { sent_response: sent_response_valid.clone() });

    let send_valid = tx.send((http3_req_valid, fake_responder_valid)).await;
    assert!(send_valid.is_ok());

    // 3. Verify only the valid request is received
    let recv_res = http_rx.recv().await;
    assert!(recv_res.is_some());
    let Some((client_session_id, handler)) = recv_res else {
        return;
    };
    assert_eq!(client_session_id.0, "session_456");

    let api_req = handler.take_request();
    assert!(api_req.is_some());
    let Some(api_req) = api_req else {
        return;
    };
    assert_eq!(api_req.path(), "/valid");

    // Ensure no more requests are pending
    tokio::select! {
        res = http_rx.recv() => {
            assert!(res.is_none());
        }
        _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {}
    }
}
