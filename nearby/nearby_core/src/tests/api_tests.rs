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
//
//

use crate::api::{
    AttestationProfile, AuthenticationPolicy, DeviceInfo, DiscoveryConfig, HttpMethod, HttpRequest,
    HttpResponse, LengthEncoding, PinComparison, RecvStream, SendStream, ServiceConfig, ServiceId,
    SessionConfig, StatusCode, VisibilityScope,
};
#[cfg(not(any(feature = "blaze", feature = "soong")))]
use crate::api::{CoapCode, CoapRequest, CoapResponse, CoapResponseCode};
use tokio::io::{AsyncRead, AsyncWrite};
use unified_protocol_common::FormFactor;

#[test]
fn test_authorization_policy_constructor() {
    let policy = AuthenticationPolicy::new(
        AttestationProfile::Secure,
        PinComparison::FallbackAllowed { single_confirm_allowed: true },
    );

    assert_eq!(policy.required_attestation_profile(), AttestationProfile::Secure);
    assert_eq!(
        policy.pin_comparison(),
        PinComparison::FallbackAllowed { single_confirm_allowed: true }
    );
}

#[test]
fn test_service_config() {
    let service_id = ServiceId::new(12345);
    let policy = AuthenticationPolicy::new(AttestationProfile::Basic, PinComparison::NotAllowed);
    let config =
        ServiceConfig::new(service_id, VisibilityScope::Contacts, policy, true, Some(vec![1, 2]));

    assert_eq!(config.service_id(), service_id);
    assert_eq!(config.visibility_scope(), VisibilityScope::Contacts);
    assert_eq!(config.authorization_policy(), policy);
    assert!(config.use_unsolicited_broadcast());
    assert_eq!(config.service_specific_info(), Some(vec![1, 2]).as_deref());
}

#[test]
fn test_device_getters() {
    let device = DeviceInfo::new(
        123,
        "Test Device".to_string(),
        false,
        Some("https://example.com/image.png".to_string()),
        FormFactor::Phone,
    );

    assert_eq!(device.id(), 123);
    assert_eq!(device.name().raw_device_name(), "Test Device");
    assert!(!device.name().is_truncated());
    assert_eq!(device.profile_image_url(), Some("https://example.com/image.png"));
    assert_eq!(device.form_factor(), FormFactor::Phone);
}

#[test]
fn test_session_config_new() {
    let metadata = vec![1, 2, 3];
    let policy = AuthenticationPolicy::new(AttestationProfile::None, PinComparison::NotAllowed);
    let config = SessionConfig::new(true, Some(metadata.clone()), Some(policy));

    assert!(config.expect_concurrent_sessions());
    assert_eq!(config.unsecured_metadata(), Some(metadata.as_slice()));
    assert_eq!(config.authentication_policy(), Some(policy));
}

#[test]
fn test_session_config_defaults() {
    let config = SessionConfig::default();

    assert!(!config.expect_concurrent_sessions());
    assert!(config.unsecured_metadata().is_none());
    assert!(config.authentication_policy().is_none());
}

#[test]
fn test_discovery_config() {
    let service_id = ServiceId::new(0x1234);
    let config = DiscoveryConfig::new(service_id, VisibilityScope::Contacts);
    assert_eq!(config.service_id(), service_id);
    assert_eq!(config.visibility_scope(), VisibilityScope::Contacts);
}

#[test]
fn test_http_request_builder() {
    let body_content = b"test body";
    let mut request = HttpRequest::builder(HttpMethod::Post, "/test/path")
        .set_content_type("text/plain")
        .add_header("name", "value".to_string())
        .set_length_encoding(LengthEncoding::Fixed(body_content.len()))
        .set_body(&body_content[..])
        .build();

    assert_eq!(request.method(), HttpMethod::Post);
    assert_eq!(request.path(), "/test/path");
    assert_eq!(request.header().get("name"), Some("value"));
    let body = request.body().expect("Body should be present");
    assert_eq!(body.encoding(), LengthEncoding::Fixed(9));
    assert_eq!(body.content_type(), "text/plain");

    // Check that we can iterate over headers
    let headers: std::collections::HashMap<_, _> = request.header().iter().collect();
    assert_eq!(headers.get("name"), Some("value").as_ref());
}

#[test]
fn test_http_request_builder_defaults() {
    let mut request = HttpRequest::builder(HttpMethod::Get, "/test/path").build();

    assert_eq!(request.method(), HttpMethod::Get);
    assert_eq!(request.path(), "/test/path");
    assert!(request.body().is_none());
}

#[test]
fn test_status_code() {
    let status = StatusCode::ok();
    assert_eq!(status.as_u16(), 200);
}

#[test]
fn test_http_response_builder() {
    let body_content = b"response body";
    let mut response = HttpResponse::builder(StatusCode::ok())
        .set_content_type("application/octet-stream")
        .add_header("name", "value".to_string())
        .set_length_encoding(LengthEncoding::Fixed(body_content.len()))
        .set_body(&body_content[..])
        .build();

    assert_eq!(response.status_code(), StatusCode::new(200));
    assert_eq!(response.header().get("name"), Some("value"));
    let body = response.body().expect("Body should be present");
    assert_eq!(body.encoding(), LengthEncoding::Fixed(13));
    assert_eq!(body.content_type(), "application/octet-stream");

    // Check that we can iterate over headers
    let headers: std::collections::HashMap<_, _> = response.header().iter().collect();
    assert_eq!(headers.get("name"), Some("value").as_ref());
}

#[test]
fn test_http_response_builder_defaults() {
    let mut response = HttpResponse::builder(StatusCode::ok()).build();

    assert_eq!(response.status_code(), StatusCode::ok());
    assert!(response.body().is_none());
}

#[cfg(not(any(feature = "blaze", feature = "soong")))]
#[test]
fn test_coap_code() {
    assert_eq!(CoapCode::Get as i32, 1);
    assert_eq!(CoapCode::Post as i32, 2);
    assert_eq!(CoapCode::Put as i32, 3);
    assert_eq!(CoapCode::Delete as i32, 4);
}

#[cfg(not(any(feature = "blaze", feature = "soong")))]
#[test]
fn test_coap_response_code() {
    assert_eq!(CoapResponseCode::Success as i32, 69);
    assert_eq!(CoapResponseCode::BadRequest as i32, 128);
    assert_eq!(CoapResponseCode::NotFound as i32, 132);
}

#[cfg(not(any(feature = "blaze", feature = "soong")))]
#[test]
fn test_coap_request() {
    let payload = vec![1, 2, 3];
    let request = CoapRequest::new(CoapCode::Post, "/test", Some(payload.clone()));

    assert_eq!(request.code(), CoapCode::Post);
    assert_eq!(request.path(), "/test");
    assert_eq!(request.payload(), Some(payload.as_slice()));
}

#[cfg(not(any(feature = "blaze", feature = "soong")))]
#[test]
fn test_coap_response() {
    let payload = vec![4, 5, 6];
    let response = CoapResponse::new(CoapResponseCode::Success, Some(payload.clone()));

    assert_eq!(response.code(), CoapResponseCode::Success);
    assert_eq!(response.payload(), Some(payload.as_slice()));
}

#[cfg(not(any(feature = "blaze", feature = "soong")))]
#[test]
fn test_coap_response_default() {
    let response = CoapResponse::default();
    assert_eq!(response.code(), CoapResponseCode::Success);
    assert!(response.payload().is_none());
}

#[test]
fn test_recv_stream_deref() {
    let content = b"test content";
    let reader = Box::new(&content[..]);
    let recv_stream = RecvStream(reader);

    // Should be able to use RecvStream as AsyncRead due to Deref
    let _deref_reader: &dyn AsyncRead = &*recv_stream;
}

#[test]
fn test_send_stream_deref() {
    let buffer = Vec::new();
    let writer = Box::new(buffer);
    let send_stream = SendStream(writer);

    // Should be able to use SendStream as AsyncWrite due to Deref
    let _deref_writer: &dyn AsyncWrite = &*send_stream;
}
