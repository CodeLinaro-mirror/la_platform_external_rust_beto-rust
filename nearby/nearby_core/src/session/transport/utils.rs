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

use rand::Rng;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};

/// Maximum allowed payload size for a single packet (1 MB).
pub(super) const MAX_PAYLOAD_SIZE: usize = 1024 * 1024;

/// Maximum allowed datagram payload size over BLE link (1200 bytes).
/// Datagrams larger than this are silently dropped to prevent QUIC PMTU probes from consuming BLE bandwidth.
/// TODO: UP spec set this to 1200, but our quic setting allows 1452 bytes. Need to align the two.
pub(super) const MAX_BLE_DATAGRAM_SIZE: usize = 1452;

/// Generates a random IPv6 Local Address (ULA, RFC 4193) in the fd00::/8 range
/// with a random ephemeral port (49152-65535), as recommended by the BLE addressing spec.
/// Note: This function generates addresses randomly and does not perform collision checks itself.
pub(super) fn generate_ula_socket_addr() -> SocketAddr {
    let mut rng = rand::thread_rng();
    let mut octets = [0u8; 16];
    // Prefix fd00::/8 (ULA with L=1)
    octets[0] = 0xfd;
    // Random Global ID (5 bytes)
    rng.fill(&mut octets[1..=5]);
    // Subnet ID = 0 (2 bytes: octets[6..=7])
    // Random Interface ID (8 bytes)
    rng.fill(&mut octets[8..=15]);

    let port = rng.gen_range(49152..=65535);
    SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port)
}

struct RequestBodyReader {
    request: crate::api::HttpRequest,
}

impl tokio::io::AsyncRead for RequestBodyReader {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let me = std::pin::Pin::into_inner(self);
        if let Some(body) = me.request.body() {
            let reader = body.reader();
            std::pin::Pin::new(reader).poll_read(cx, buf)
        } else {
            std::task::Poll::Ready(Ok(()))
        }
    }
}

/// Converts a high-level [`crate::api::HttpRequest`] into an internal [`http3::HttpRequest`].
///
/// This function adapts the request for transmission over the HTTP/3 client connection by:
/// 1. Mapping high-level HTTP methods (`GET`, `POST`) to HTTP/3 equivalents.
/// 2. Formatting the URI to prepend the `ClientSessionId` as the first path segment (`/{client_session_id}/{path}`).
/// 3. Transferring custom headers and injecting body metadata (`content-type`, `content-length`, `transfer-encoding`).
/// 4. Inspecting the body [`crate::api::LengthEncoding`]:
///    - If the body has a known fixed length `<= 64 KB`, it asynchronously reads the entire body directly into memory (`Content::Bytes`).
///    - Otherwise (chunked or `> 64 KB`), it wraps the async body stream into a pinned reader adapter (`Content::File`) for chunked streaming.
///
/// TODO: Unify http3::HttpRequest and crate::api::HttpRequest to simplify this conversion.
pub(super) async fn convert_http_request(
    client_session_id: &crate::api::ClientSessionId,
    mut request: crate::api::HttpRequest,
) -> Result<http3::HttpRequest, super::TransportError> {
    let http3_method = match request.method() {
        crate::api::HttpMethod::Get => http3::Method::Get,
        crate::api::HttpMethod::Post => http3::Method::Post,
        _ => {
            return Err(super::TransportError::Http3(std::sync::Arc::new(
                http3::Http3Error::InvalidRequest(format!(
                    "Unsupported HTTP method: {:?}",
                    request.method()
                )),
            )))
        }
    };

    let uri = build_uri_with_client_session_id(client_session_id, request.path());

    let mut headers = http3::Headers::new();
    for (name, value) in request.header().iter() {
        headers.append(name, value);
    }

    let mut http3_body = None;
    let has_body = request.body().is_some();
    if has_body {
        let is_small_fixed = {
            if let Some(http_body) = request.body() {
                headers.append("content-type", http_body.content_type());
                match http_body.encoding() {
                    crate::api::LengthEncoding::Fixed(len) if len <= 64 * 1024 => {
                        headers.append("content-length", &len.to_string());
                        Some(len)
                    }
                    crate::api::LengthEncoding::Fixed(len) => {
                        headers.append("content-length", &len.to_string());
                        None
                    }
                    crate::api::LengthEncoding::Chunked => {
                        headers.append("transfer-encoding", "chunked");
                        None
                    }
                }
            } else {
                None
            }
        };

        if let Some(len) = is_small_fixed {
            let mut buf = vec![0u8; len];
            if let Some(http_body) = request.body() {
                let _ = tokio::io::AsyncReadExt::read_exact(http_body.reader(), &mut buf)
                    .await
                    .map_err(|e| {
                        super::TransportError::Http3(std::sync::Arc::new(
                            http3::Http3Error::IoError(e),
                        ))
                    })?;
                http3_body = Some(http3::Content::Bytes(buf));
            } else {
                return Err(super::TransportError::Http3(std::sync::Arc::new(
                    http3::Http3Error::InvalidRequest("Request body disappeared".to_string()),
                )));
            }
        } else {
            let reader = RequestBodyReader { request };
            let pinned: std::pin::Pin<Box<dyn tokio::io::AsyncRead + Send + Sync>> =
                Box::pin(reader);
            http3_body = Some(http3::Content::File(http3::BodyReader(pinned)));
        }
    }

    Ok(http3::HttpRequest { method: http3_method, uri, headers, body: http3_body })
}

/// Converts an internal [`http3::HttpResponse`] received from the peer into a high-level [`crate::api::HttpResponse`].
///
/// This function parses the incoming HTTP/3 response by:
/// 1. Mapping the HTTP status code.
/// 2. Inspecting headers to extract body metadata (`content-type`, `content-length`, `transfer-encoding`) and custom headers.
/// 3. Attaching the body payload stream (either in-memory bytes or an async reader) to the response builder.
///
/// TODO: Unify http3::HttpResponse and crate::api::HttpResponse to avoid this conversion.
pub(super) fn convert_http_response(
    response: http3::HttpResponse,
) -> Result<crate::api::HttpResponse, super::TransportError> {
    let mut builder =
        crate::api::HttpResponse::builder(crate::api::StatusCode::new(response.status));

    // Only the first value of each header is used, in accordance with the UP HTTP API.
    for (name, values) in response.headers.inner {
        if let Some(value) = values.into_iter().next() {
            if name.eq_ignore_ascii_case("content-type") {
                builder = builder.set_content_type(value);
            } else if name.eq_ignore_ascii_case("content-length") {
                if let Ok(len) = value.parse::<usize>() {
                    builder = builder.set_length_encoding(crate::api::LengthEncoding::Fixed(len));
                }
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                if value.eq_ignore_ascii_case("chunked") {
                    builder = builder.set_length_encoding(crate::api::LengthEncoding::Chunked);
                }
            } else {
                builder = builder.add_header(name, value);
            }
        }
    }

    if let Some(content) = response.body {
        match content {
            http3::Content::Bytes(vec) => {
                builder = builder.set_body(std::io::Cursor::new(vec));
            }
            http3::Content::File(body_reader) => {
                builder = builder.set_body(body_reader);
            }
        }
    }

    Ok(builder.build())
}

struct ResponseBodyReader {
    response: crate::api::HttpResponse,
}

impl tokio::io::AsyncRead for ResponseBodyReader {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let me = std::pin::Pin::into_inner(self);
        if let Some(body) = me.response.body() {
            let reader = body.reader();
            std::pin::Pin::new(reader).poll_read(cx, buf)
        } else {
            std::task::Poll::Ready(Ok(()))
        }
    }
}

/// Converts a high-level [`crate::api::HttpResponse`] into an internal [`http3::HttpResponse`].
pub(crate) async fn convert_api_http_response(
    mut response: crate::api::HttpResponse,
) -> Result<http3::HttpResponse, super::TransportError> {
    let mut headers = http3::Headers::new();
    for (k, v) in response.header().iter() {
        headers.append(k, v);
    }

    let mut http3_body: Option<http3::Content> = None;
    let has_body = response.body().is_some();
    if has_body {
        let is_small_fixed = {
            if let Some(body) = response.body() {
                headers.append("content-type", body.content_type());
                match body.encoding() {
                    crate::api::LengthEncoding::Fixed(len) if len <= 64 * 1024 => {
                        headers.append("content-length", &len.to_string());
                        Some(len)
                    }
                    crate::api::LengthEncoding::Fixed(len) => {
                        headers.append("content-length", &len.to_string());
                        None
                    }
                    crate::api::LengthEncoding::Chunked => {
                        headers.append("transfer-encoding", "chunked");
                        None
                    }
                }
            } else {
                None
            }
        };

        if let Some(len) = is_small_fixed {
            let mut buf = vec![0u8; len];
            if let Some(body) = response.body() {
                let _ = tokio::io::AsyncReadExt::read_exact(body.reader(), &mut buf)
                    .await
                    .map_err(|e| {
                        super::TransportError::Http3(std::sync::Arc::new(
                            http3::Http3Error::IoError(e),
                        ))
                    })?;
                http3_body = Some(http3::Content::Bytes(buf));
            } else {
                return Err(super::TransportError::Http3(std::sync::Arc::new(
                    http3::Http3Error::InvalidRequest("Response body disappeared".to_string()),
                )));
            }
        } else {
            let status = response.status_code().as_u16();
            let reader = ResponseBodyReader { response };
            let pinned: std::pin::Pin<Box<dyn tokio::io::AsyncRead + Send + Sync>> =
                Box::pin(reader);
            http3_body = Some(http3::Content::File(http3::BodyReader(pinned)));

            // Return early since response was moved into the reader
            return Ok(http3::HttpResponse { status, headers, body: http3_body });
        }
    }

    Ok(http3::HttpResponse { status: response.status_code().as_u16(), headers, body: http3_body })
}

/// Prepends the `ClientSessionId` to the URI path.
/// Format: `/{client_session_id}/{path}`
pub(crate) fn build_uri_with_client_session_id(
    client_session_id: &crate::api::ClientSessionId,
    path: &str,
) -> String {
    if path.starts_with('/') {
        format!("/{eq}{path}", eq = client_session_id.0, path = path)
    } else {
        format!("/{eq}/{path}", eq = client_session_id.0, path = path)
    }
}

/// Extracts the `ClientSessionId` and the remaining path from a URI formatted as
/// `/{client_session_id}/{path}`. Returns `None` if the URI doesn't match this format.
pub(crate) fn extract_client_session_id_from_uri(
    uri: &str,
) -> Option<(crate::api::ClientSessionId, String)> {
    let segments: Vec<&str> = uri.splitn(3, '/').collect();
    if let ["", client_session_id_str, remaining_path_raw] = segments.as_slice() {
        let remaining_path = format!("/{remaining_path_raw}");
        Some((crate::api::ClientSessionId(client_session_id_str.to_string()), remaining_path))
    } else {
        None
    }
}

/// Converts an internal [`http3::HttpRequest`] received from the peer into a high-level [`crate::api::HttpRequest`].
/// Also extracts the `ClientSessionId` from the URI.
pub(super) fn convert_http3_request(
    request: http3::HttpRequest,
) -> Result<(crate::api::ClientSessionId, crate::api::HttpRequest), super::TransportError> {
    let (client_session_id, remaining_path) =
        extract_client_session_id_from_uri(&request.uri.to_string()).ok_or_else(|| {
            super::TransportError::Http3(std::sync::Arc::new(http3::Http3Error::InvalidRequest(
                "Invalid URI format".to_string(),
            )))
        })?;

    let mut req_builder = crate::api::HttpRequest::builder(
        match request.method {
            http3::Method::Get => crate::api::HttpMethod::Get,
            http3::Method::Post => crate::api::HttpMethod::Post,
            _ => crate::api::HttpMethod::Get, // Fallback
        },
        &remaining_path,
    );

    let mut length_encoding = None;
    for (name, values) in request.headers.inner.into_iter() {
        if let Some(val) = values.into_iter().next() {
            if name.eq_ignore_ascii_case("content-type") {
                req_builder = req_builder.set_content_type(val.clone());
            } else if name.eq_ignore_ascii_case("content-length") {
                if let Ok(len) = val.parse::<usize>() {
                    length_encoding = Some(crate::api::LengthEncoding::Fixed(len));
                }
            } else if name.eq_ignore_ascii_case("transfer-encoding")
                && val.eq_ignore_ascii_case("chunked")
            {
                length_encoding = Some(crate::api::LengthEncoding::Chunked);
            } else {
                req_builder = req_builder.add_header(name, val);
            }
        }
    }
    if let Some(enc) = length_encoding {
        req_builder = req_builder.set_length_encoding(enc);
    }

    if let Some(content) = request.body {
        match content {
            http3::Content::Bytes(vec) => {
                req_builder = req_builder.set_body(std::io::Cursor::new(vec));
            }
            http3::Content::File(body_reader) => {
                req_builder = req_builder.set_body(body_reader);
            }
        }
    }

    Ok((client_session_id, req_builder.build()))
}
