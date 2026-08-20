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

use crate::session::transport::utils::generate_ula_socket_addr;
use crypto_provider_default::CryptoProviderImpl;
use std::net::IpAddr;

#[test]
fn test_generate_ula_socket_addr() {
    let addr = generate_ula_socket_addr();

    assert!(matches!(addr.ip(), IpAddr::V6(_)), "Expected IPv6 ULA address");
    if let IpAddr::V6(ipv6) = addr.ip() {
        let octets = ipv6.octets();
        // Prefix fd00::/8 (ULA with L=1)
        assert_eq!(octets[0], 0xfd);
        // Subnet ID = 0 (octets 6 and 7)
        assert_eq!(octets[6], 0);
        assert_eq!(octets[7], 0);
    }

    assert!(addr.port() >= 49152);
}

use crate::api::{ClientSessionId, HttpMethod, HttpRequest, LengthEncoding};
use crate::session::transport::utils::{convert_http_request, convert_http_response};
use http3::{
    Content, Headers as Http3Headers, HttpResponse as Http3HttpResponse, Method as Http3Method,
};
use tokio::io::AsyncReadExt;

#[tokio::test]
async fn test_convert_http_request_get() {
    let client_session_id = ClientSessionId("session_123".into());
    let request = HttpRequest::builder(HttpMethod::Get, "/test/path")
        .add_header("custom-header", "value1")
        .build();

    let http3_req =
        convert_http_request(&client_session_id, request).await.expect("Conversion failed");

    assert_eq!(http3_req.method, Http3Method::Get);
    assert_eq!(http3_req.uri, "/session_123/test/path");

    let headers = &http3_req.headers;
    assert_eq!(headers.get("custom-header"), Some(vec!["value1".to_string()].as_slice()));
    assert!(http3_req.body.is_none());
}

#[tokio::test]
async fn test_convert_http_request_post_with_small_body() {
    let client_session_id = ClientSessionId("session_456".into());
    let body_data = b"hello world".to_vec();
    let cursor = std::io::Cursor::new(body_data.clone());

    let request = HttpRequest::builder(HttpMethod::Post, "test/path")
        .set_content_type("text/plain")
        .set_length_encoding(LengthEncoding::Fixed(body_data.len()))
        .set_body(cursor)
        .build();

    let mut http3_req =
        convert_http_request(&client_session_id, request).await.expect("Conversion failed");

    assert_eq!(http3_req.method, Http3Method::Post);
    assert_eq!(http3_req.uri, "/session_456/test/path");

    let headers = &http3_req.headers;
    assert_eq!(headers.get("content-type"), Some(vec!["text/plain".to_string()].as_slice()));
    assert_eq!(headers.get("content-length"), Some(vec![body_data.len().to_string()].as_slice()));

    assert!(http3_req.body.is_some());
    if let Some(Content::Bytes(buf)) = http3_req.body.take() {
        assert_eq!(buf, body_data);
    } else {
        panic!("Expected Content::Bytes body");
    }
}

#[tokio::test]
async fn test_convert_http_request_post_with_chunked_body() {
    let client_session_id = ClientSessionId("session_chunked".into());
    let body_data = b"chunked data".to_vec();
    let cursor = std::io::Cursor::new(body_data.clone());

    let request = HttpRequest::builder(HttpMethod::Post, "test/chunked")
        .set_content_type("application/octet-stream")
        .set_length_encoding(LengthEncoding::Chunked)
        .set_body(cursor)
        .build();

    let mut http3_req =
        convert_http_request(&client_session_id, request).await.expect("Conversion failed");

    assert_eq!(http3_req.method, Http3Method::Post);
    assert_eq!(http3_req.uri, "/session_chunked/test/chunked");

    let headers = &http3_req.headers;
    assert_eq!(
        headers.get("content-type"),
        Some(vec!["application/octet-stream".to_string()].as_slice())
    );
    assert_eq!(headers.get("transfer-encoding"), Some(vec!["chunked".to_string()].as_slice()));

    assert!(http3_req.body.is_some());
    if let Some(Content::File(mut body_reader)) = http3_req.body.take() {
        let mut read_buf = Vec::new();
        let _ = body_reader.read_to_end(&mut read_buf).await.expect("Failed to read body");
        assert_eq!(read_buf, body_data);
    } else {
        panic!("Expected Content::File body");
    }
}

#[tokio::test]
async fn test_convert_http_request_unsupported_method() {
    let client_session_id = ClientSessionId("session_789".into());
    let request = HttpRequest::builder(HttpMethod::Put, "/test/path").build();
    assert!(convert_http_request(&client_session_id, request).await.is_err());
}

#[tokio::test]
async fn test_convert_http_response() {
    let mut headers = Http3Headers::new();
    headers.append("content-type", "application/json");
    headers.append("content-length", "13");
    headers.append("custom-resp-header", "resp-value");

    let body_data = b"{\"status\":\"ok\"}".to_vec();
    let http3_resp =
        Http3HttpResponse { status: 200, headers, body: Some(Content::Bytes(body_data.clone())) };

    let mut api_resp = convert_http_response(http3_resp).expect("Conversion failed");

    assert_eq!(api_resp.status_code().as_u16(), 200);
    assert_eq!(api_resp.header().get("custom-resp-header"), Some("resp-value"));

    assert!(api_resp.body().is_some());
    if let Some(body) = api_resp.body() {
        assert_eq!(body.content_type(), "application/json");
        assert_eq!(body.encoding(), LengthEncoding::Fixed(13));

        let reader = body.reader();
        let mut read_buf = Vec::new();
        let bytes_read = reader.read_to_end(&mut read_buf).await.expect("Failed to read body");
        assert_eq!(bytes_read, body_data.len());
        assert_eq!(read_buf, body_data);
    }
}

use crate::api::HttpResponse;
use crate::session::transport::utils::convert_api_http_response;

#[tokio::test]
async fn test_convert_api_http_response() {
    let body_data = b"{\"status\":\"api_ok\"}".to_vec();
    let payload = body_data.clone();

    let api_resp = HttpResponse::builder(crate::api::StatusCode::new(201))
        .add_header("custom-api-header", "api-value")
        .set_content_type("application/json")
        .set_length_encoding(crate::api::LengthEncoding::Fixed(payload.len()))
        .set_body(std::io::Cursor::new(payload))
        .build();

    let mut http3_resp = convert_api_http_response(api_resp).await.unwrap();

    assert_eq!(http3_resp.status, 201);

    let headers = &http3_resp.headers;
    assert_eq!(headers.get("custom-api-header"), Some(vec!["api-value".to_string()].as_slice()));
    assert_eq!(headers.get("content-type"), Some(vec!["application/json".to_string()].as_slice()));
    assert_eq!(headers.get("content-length"), Some(vec![body_data.len().to_string()].as_slice()));

    assert!(http3_resp.body.is_some());
    if let Some(Content::Bytes(buf)) = http3_resp.body.take() {
        assert_eq!(buf, body_data);
    } else {
        panic!("Expected Content::Bytes body");
    }
}

#[tokio::test]
async fn test_convert_api_http_response_chunked() {
    let payload = vec![0u8; 100];

    let api_resp = HttpResponse::builder(crate::api::StatusCode::new(404))
        .add_header("custom-api-header", "api-value")
        .set_content_type("application/octet-stream")
        .set_length_encoding(crate::api::LengthEncoding::Chunked)
        .set_body(std::io::Cursor::new(payload))
        .build();

    let mut http3_resp = convert_api_http_response(api_resp).await.unwrap();

    // The core of the bugfix: status code should be preserved for chunked responses
    assert_eq!(http3_resp.status, 404);

    let headers = &http3_resp.headers;
    assert_eq!(headers.get("custom-api-header"), Some(vec!["api-value".to_string()].as_slice()));
    assert_eq!(headers.get("transfer-encoding"), Some(vec!["chunked".to_string()].as_slice()));

    assert!(http3_resp.body.is_some());
    if let Some(Content::File(_)) = http3_resp.body.take() {
        // Expected a file/stream reader for chunked responses
    } else {
        panic!("Expected Content::File body");
    }
}

#[test]
fn test_build_uri_with_client_session_id() {
    let session_id = crate::api::ClientSessionId("test_session".to_string());

    // Test with leading slash
    let uri = crate::session::transport::utils::build_uri_with_client_session_id(
        &session_id,
        "/api/v1/resource",
    );
    assert_eq!(uri, "/test_session/api/v1/resource");

    // Test without leading slash
    let uri = crate::session::transport::utils::build_uri_with_client_session_id(
        &session_id,
        "api/v1/resource",
    );
    assert_eq!(uri, "/test_session/api/v1/resource");

    // Test empty path
    let uri = crate::session::transport::utils::build_uri_with_client_session_id(&session_id, "");
    assert_eq!(uri, "/test_session/");
}

#[test]
fn test_extract_client_session_id_from_uri() {
    // Valid format
    let res = crate::session::transport::utils::extract_client_session_id_from_uri(
        "/test_session/api/v1/resource",
    );
    assert!(res.is_some());
    let (session_id, path) = res.unwrap();
    assert_eq!(session_id.0, "test_session");
    assert_eq!(path, "/api/v1/resource");

    // Valid format minimal path
    let res =
        crate::session::transport::utils::extract_client_session_id_from_uri("/test_session/");
    assert!(res.is_some());
    let (session_id, path) = res.unwrap();
    assert_eq!(session_id.0, "test_session");
    assert_eq!(path, "/");

    // Invalid format: missing leading slash
    let res =
        crate::session::transport::utils::extract_client_session_id_from_uri("test_session/api/v1");
    assert!(res.is_none());

    // Invalid format: no path after session id
    let res = crate::session::transport::utils::extract_client_session_id_from_uri("/test_session");
    assert!(res.is_none());
}

#[test]
fn test_convert_http3_request() {
    let mut headers = http3::Headers::new();
    headers.append("content-type", "application/json");
    headers.append("x-custom-header", "custom-value");

    let req = http3::HttpRequest {
        method: http3::Method::Post,
        uri: "/session_abc/api/v2/data".to_string(),
        headers,
        body: Some(http3::Content::Bytes(vec![1, 2, 3])),
    };

    let res = crate::session::transport::utils::convert_http3_request(req);
    assert!(res.is_ok());

    let (client_session_id, api_req) = res.unwrap();
    assert_eq!(client_session_id.0, "session_abc");
    assert_eq!(api_req.path(), "/api/v2/data");
    assert_eq!(api_req.method(), crate::api::HttpMethod::Post);

    assert_eq!(api_req.header().get("x-custom-header"), Some("custom-value"));
}
