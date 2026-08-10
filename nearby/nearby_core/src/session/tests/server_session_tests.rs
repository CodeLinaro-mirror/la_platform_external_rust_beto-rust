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

use crate::api::{HttpMethod, HttpRequest, HttpRequestHandler, HttpResponse};
use crate::session::server_session::HttpRequestHandlerImpl;
use http3::HttpResponse as Http3HttpResponse;
use mockall::mock;
use std::sync::Arc;
use tokio::sync::Mutex;

mock! {
    pub HttpResponder {}
    #[async_trait::async_trait]
    impl http3::v2::HttpResponder for HttpResponder {
        async fn respond(self: Box<Self>, response: http3::HttpResponse) -> Result<(), http3::Http3Error>;
    }
}

#[tokio::test]
async fn test_http_request_handler_respond_success() {
    let req = HttpRequest::builder(HttpMethod::Get, "/test").build();
    let mut responder = MockHttpResponder::new();

    let _ =
        responder.expect_respond().withf(|resp| resp.status == 200).times(1).returning(|_| Ok(()));

    let mut handler = HttpRequestHandlerImpl::new(req, Box::new(responder));

    let response = HttpResponse::builder(crate::api::StatusCode::new(200)).build();
    let res = handler.respond(response).await;
    assert!(res.is_ok());
}

#[tokio::test]
async fn test_http_request_handler_single_use_responder() {
    let req = HttpRequest::builder(HttpMethod::Get, "/test").build();
    let mut responder = MockHttpResponder::new();

    let _ = responder.expect_respond().times(1).returning(|_| Ok(()));

    let mut handler = HttpRequestHandlerImpl::new(req, Box::new(responder));

    let response1 = HttpResponse::builder(crate::api::StatusCode::new(200)).build();
    let res1 = handler.respond(response1).await;
    assert!(res1.is_ok());

    // Call it a second time. It should not panic, but return an error since it's already used.
    let response2 = HttpResponse::builder(crate::api::StatusCode::new(200)).build();
    let res2 = handler.respond(response2).await;
    assert!(res2.is_err());
}
