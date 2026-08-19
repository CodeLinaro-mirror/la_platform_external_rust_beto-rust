// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Minimal QPACK (RFC 9204) encoder and decoder for WebTransport HTTP/3 headers.
//!
//! # Supported Features
//! - Hardcoded 99-entry QPACK static table lookups (RFC 9204 Appendix A).
//! - Indexed Header Field representations referencing the static table.
//! - Literal Header Field with Static Name Reference.
//! - Literal Header Field without Name Reference.
//! - Huffman decoding for header names and values.
//! - HTTP/3 pseudo-header validation (`:method`, `:scheme`, `:authority`, `:path`, `:protocol`, `:status`).
//!
//! # Limitations & Non-Supported Features
//! - **Dynamic Table**: Dynamic table insertion and lookups are **not** supported.
//!   Decoders require a 2-byte Header Block Prefix of `0x00 0x00` (Required Insert Count = 0).
//!   Any dynamic table field references will return a [`Http3Error::ProtocolSpecificError`].

#![allow(clippy::type_complexity)]

use crate::{Headers, Http3Error};

// QPACK Representation Patterns and Bitmasks (RFC 9204 Section 4.5)
const QPACK_PREFIX_MASK_2BIT: u8 = 0xc0;
const QPACK_PREFIX_MASK_3BIT: u8 = 0xe0;

/// RFC 9204 Section 4.5.2: Indexed Header Field (Static Table: 11xx xxxx)
const QPACK_PREFIX_INDEXED_STATIC: u8 = 0xc0;

/// RFC 9204 Section 4.5.3: Indexed Header Field (Dynamic Table: 10xx xxxx)
const QPACK_PREFIX_INDEXED_DYNAMIC: u8 = 0x80;

/// RFC 9204 Section 4.5.4: Literal Header Field With Name Reference (01xx xxxx)
const QPACK_PREFIX_LITERAL_WITH_NAME_REF: u8 = 0x40;

/// RFC 9204 Section 4.5.6: Literal Header Field Without Name Reference (001x xxxx)
const QPACK_PREFIX_LITERAL_WITHOUT_NAME_REF: u8 = 0x20;

/// Encodes headers into a QPACK Header Block.
///
/// See RFC 9204 Section 4.5: Header Block Representation.
pub(crate) fn encode_headers(
    method: Option<&str>,
    scheme: Option<&str>,
    authority: Option<&str>,
    path: Option<&str>,
    protocol: Option<&str>,
    status: Option<&str>,
    headers: &Headers,
) -> Vec<u8> {
    let mut buf = Vec::new();
    // Header block prefix for max capacity 0: RIC=0, Base=0
    // See RFC 9204 Section 4.5.1: Header Block Prefix
    buf.push(0x00);
    buf.push(0x00);

    let mut add_header = |name: &str, value: &str| {
        let name_bytes = name.as_bytes();
        let val_bytes = value.as_bytes();

        // 0010 0000 = 0x20
        if name_bytes.len() < 7 {
            buf.push(0x20 | (name_bytes.len() as u8));
        } else {
            buf.push(0x20 | 7);
            encode_int(name_bytes.len() as u64 - 7, &mut buf);
        }
        buf.extend_from_slice(name_bytes);

        if val_bytes.len() < 127 {
            buf.push(val_bytes.len() as u8);
        } else {
            buf.push(127);
            encode_int(val_bytes.len() as u64 - 127, &mut buf);
        }
        buf.extend_from_slice(val_bytes);
    };

    if let Some(m) = method {
        add_header(":method", m);
    }
    if let Some(s) = scheme {
        add_header(":scheme", s);
    }
    if let Some(a) = authority {
        add_header(":authority", a);
    }
    if let Some(p) = path {
        add_header(":path", p);
    }
    if let Some(proto) = protocol {
        add_header(":protocol", proto);
    }
    if let Some(s) = status {
        add_header(":status", s);
    }

    for (name, values) in &headers.inner {
        if name.starts_with(':') {
            continue;
        }
        for val in values {
            add_header(name, val);
        }
    }
    buf
}

// RFC 9204 Section 3.1: Static Table
const STATIC_TABLE: &[(&str, &str)] = &[
    (":authority", ""),
    (":path", "/"),
    ("age", "0"),
    ("content-disposition", ""),
    ("content-length", "0"),
    ("cookie", ""),
    ("date", ""),
    ("etag", ""),
    ("if-modified-since", ""),
    ("if-none-match", ""),
    ("last-modified", ""),
    ("link", ""),
    ("location", ""),
    ("referer", ""),
    ("set-cookie", ""),
    (":method", "CONNECT"),
    (":method", "DELETE"),
    (":method", "GET"),
    (":method", "HEAD"),
    (":method", "OPTIONS"),
    (":method", "POST"),
    (":method", "PUT"),
    (":scheme", "http"),
    (":scheme", "https"),
    (":status", "103"),
    (":status", "200"),
    (":status", "304"),
    (":status", "404"),
    (":status", "503"),
    ("accept", "*/*"),
    ("accept", "application/dns-message"),
    ("accept-encoding", "gzip, deflate, br"),
    ("accept-ranges", "bytes"),
    ("access-control-allow-headers", "cache-control"),
    ("access-control-allow-headers", "content-type"),
    ("access-control-allow-origin", "*"),
    ("cache-control", "max-age=0"),
    ("cache-control", "max-age=2592000"),
    ("cache-control", "max-age=604800"),
    ("cache-control", "no-cache"),
    ("cache-control", "no-store"),
    ("cache-control", "public, max-age=31536000"),
    ("content-encoding", "br"),
    ("content-encoding", "gzip"),
    ("content-type", "application/dns-message"),
    ("content-type", "application/javascript"),
    ("content-type", "application/json"),
    ("content-type", "application/x-www-form-urlencoded"),
    ("content-type", "image/gif"),
    ("content-type", "image/jpeg"),
    ("content-type", "image/png"),
    ("content-type", "text/css"),
    ("content-type", "text/html; charset=utf-8"),
    ("content-type", "text/plain"),
    ("content-type", "text/plain;charset=utf-8"),
    ("range", "bytes=0-"),
    ("strict-transport-security", "max-age=31536000"),
    ("strict-transport-security", "max-age=31536000; includesubdomains"),
    ("strict-transport-security", "max-age=31536000; includesubdomains; preload"),
    ("vary", "accept-encoding"),
    ("vary", "origin"),
    ("x-content-type-options", "nosniff"),
    ("x-xss-protection", "1; mode=block"),
    (":status", "100"),
    (":status", "204"),
    (":status", "206"),
    (":status", "302"),
    (":status", "400"),
    (":status", "403"),
    (":status", "421"),
    (":status", "425"),
    (":status", "500"),
    ("accept-language", ""),
    ("access-control-allow-credentials", "FALSE"),
    ("access-control-allow-credentials", "TRUE"),
    ("access-control-allow-headers", "*"),
    ("access-control-allow-methods", "get"),
    ("access-control-allow-methods", "get, post, options"),
    ("access-control-allow-methods", "options"),
    ("access-control-expose-headers", "content-length"),
    ("access-control-request-headers", "content-type"),
    ("access-control-request-method", "get"),
    ("access-control-request-method", "post"),
    ("alt-svc", "clear"),
    ("authorization", ""),
    ("content-security-policy", "script-src 'none'; object-src 'none'; base-uri 'none'"),
    ("early-data", "1"),
    ("expect-ct", ""),
    ("forwarded", ""),
    ("if-range", ""),
    ("origin", ""),
    ("purpose", "prefetch"),
    ("server", ""),
    ("timing-allow-origin", "*"),
    ("upgrade-insecure-requests", "1"),
    ("user-agent", ""),
    ("x-forwarded-for", ""),
    ("x-frame-options", "deny"),
    ("x-frame-options", "sameorigin"),
];

/// The decoded headers and pseudo-headers from a QPACK Header Block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DecodedHeaders {
    /// Regular HTTP/3 headers.
    pub headers: Headers,
    /// The parsed `:method` pseudo-header, if present.
    pub method: Option<String>,
    /// The parsed `:scheme` pseudo-header, if present.
    pub scheme: Option<String>,
    /// The parsed `:authority` pseudo-header, if present.
    pub authority: Option<String>,
    /// The parsed `:path` pseudo-header, if present.
    pub path: Option<String>,
    /// The parsed `:protocol` pseudo-header, if present.
    pub protocol: Option<String>,
    /// The parsed `:status` pseudo-header, if present.
    pub status: Option<u16>,
}

// RFC 9204 Section 4.5: Header Block Representation
pub(crate) fn decode_headers(buf: &[u8]) -> Result<DecodedHeaders, Http3Error> {
    // RFC 9204 Section 4.5.1: Header Block Prefix
    if buf.len() < 2 {
        return Err(Http3Error::ProtocolSpecificError("Buffer too small for QPACK prefix".into()));
    }
    if buf.get(..2) != Some(&[0x00, 0x00]) {
        return Err(Http3Error::ProtocolSpecificError("Invalid QPACK prefix".into()));
    }
    let mut pos = 2; // Skip 2-byte prefix (0x00 0x00)
    let mut headers = Headers::new();
    let mut method = None;
    let mut scheme = None;
    let mut authority = None;
    let mut path = None;
    let mut protocol = None;
    let mut status = None;
    let mut seen_regular_header = false;

    while pos < buf.len() {
        let first = buf.get(pos).copied().ok_or_else(|| {
            Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK".into())
        })?;
        let name;
        let value;

        if first & QPACK_PREFIX_MASK_2BIT == QPACK_PREFIX_INDEXED_STATIC {
            // RFC 9204 Section 4.5.2: Indexed Header Field
            pos += 1;
            let mut index = (first & 0x3f) as usize;
            if index == 63 {
                let slice = buf.get(pos..).ok_or_else(|| {
                    Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK".into())
                })?;
                let (val, len) = decode_int(slice)?;
                let limit = STATIC_TABLE.len().checked_sub(index).ok_or_else(|| {
                    Http3Error::ProtocolSpecificError("Invalid static table index".into())
                })?;
                if val >= limit as u64 {
                    return Err(Http3Error::ProtocolSpecificError(
                        "Invalid static table index".into(),
                    ));
                }
                index += val as usize;
                pos += len;
            }
            let entry = STATIC_TABLE.get(index).ok_or_else(|| {
                Http3Error::ProtocolSpecificError("Invalid static table index".into())
            })?;
            name = entry.0.to_string();
            value = entry.1.to_string();
        } else if first & QPACK_PREFIX_MASK_2BIT == QPACK_PREFIX_INDEXED_DYNAMIC {
            // Indexed Header Field (Dynamic Table) - not supported
            return Err(Http3Error::ProtocolSpecificError("Dynamic table not supported".into()));
        } else if first & QPACK_PREFIX_MASK_2BIT == QPACK_PREFIX_LITERAL_WITH_NAME_REF {
            // RFC 9204 Section 4.5.4: Literal Header Field With Name Reference
            let is_static = first & 0x10 != 0;
            if !is_static {
                return Err(Http3Error::ProtocolSpecificError(
                    "Dynamic table ref not supported".into(),
                ));
            }
            pos += 1;
            let mut index = (first & 0x0f) as usize;
            if index == 15 {
                let slice = buf.get(pos..).ok_or_else(|| {
                    Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK".into())
                })?;
                let (val, len) = decode_int(slice)?;
                let limit = STATIC_TABLE.len().checked_sub(index).ok_or_else(|| {
                    Http3Error::ProtocolSpecificError("Invalid static table index".into())
                })?;
                if val >= limit as u64 {
                    return Err(Http3Error::ProtocolSpecificError(
                        "Invalid static table index".into(),
                    ));
                }
                index += val as usize;
                pos += len;
            }
            let entry = STATIC_TABLE.get(index).ok_or_else(|| {
                Http3Error::ProtocolSpecificError("Invalid static table index".into())
            })?;
            name = entry.0.to_string();

            if pos >= buf.len() {
                return Err(Http3Error::ProtocolSpecificError("Missing value".into()));
            }
            let val_first = buf.get(pos).copied().ok_or_else(|| {
                Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK".into())
            })?;
            pos += 1;
            let is_huffman = (val_first & 0x80) != 0;
            let mut val_len = (val_first & 0x7f) as usize;
            if val_len == 127 {
                let slice = buf.get(pos..).ok_or_else(|| {
                    Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK".into())
                })?;
                let (val, len) = decode_int(slice)?;
                let val_usize = usize::try_from(val).map_err(|_| {
                    Http3Error::ProtocolSpecificError("QPACK length overflow".into())
                })?;
                val_len = val_len.checked_add(val_usize).ok_or_else(|| {
                    Http3Error::ProtocolSpecificError("QPACK length overflow".into())
                })?;
                pos += len;
            }
            if val_len > buf.len() - pos {
                return Err(Http3Error::ProtocolSpecificError("Invalid value length".into()));
            }
            let encoded_bytes = buf.get(pos..pos + val_len).ok_or_else(|| {
                Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK value".into())
            })?;
            value = if is_huffman {
                let mut oct = octets::Octets::with_slice(encoded_bytes);
                let decoded = oct.get_huffman_decoded().map_err(|_| {
                    Http3Error::ProtocolSpecificError("Huffman decode failed".into())
                })?;
                String::from_utf8(decoded).map_err(|_| {
                    Http3Error::ProtocolSpecificError("Invalid UTF-8 after Huffman decode".into())
                })?
            } else {
                std::str::from_utf8(encoded_bytes)
                    .map_err(|_| {
                        Http3Error::ProtocolSpecificError("Invalid UTF-8 in header value".into())
                    })?
                    .to_string()
            };
            pos += val_len;
        } else if first & QPACK_PREFIX_MASK_3BIT == QPACK_PREFIX_LITERAL_WITHOUT_NAME_REF {
            // RFC 9204 Section 4.5.6: Literal Header Field Without Name Reference
            // N bit (Never Index) is bit 3 (0x10). We ignore it as we don't support dynamic table.
            let _never_index = (first & 0x10) != 0;
            pos += 1;
            let is_huffman_name = (first & 0x08) != 0;
            let mut name_len = (first & 0x07) as usize;
            if name_len == 7 {
                let slice = buf.get(pos..).ok_or_else(|| {
                    Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK".into())
                })?;
                let (val, len) = decode_int(slice)?;
                let val_usize = usize::try_from(val).map_err(|_| {
                    Http3Error::ProtocolSpecificError("QPACK length overflow".into())
                })?;
                name_len = name_len.checked_add(val_usize).ok_or_else(|| {
                    Http3Error::ProtocolSpecificError("QPACK length overflow".into())
                })?;
                pos += len;
            }
            if name_len > buf.len() - pos {
                return Err(Http3Error::ProtocolSpecificError("Invalid name length".into()));
            }
            let name_encoded = buf.get(pos..pos + name_len).ok_or_else(|| {
                Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK name".into())
            })?;
            name = if is_huffman_name {
                let mut oct = octets::Octets::with_slice(name_encoded);
                let decoded = oct.get_huffman_decoded().map_err(|_| {
                    Http3Error::ProtocolSpecificError("Huffman name decode failed".into())
                })?;
                String::from_utf8(decoded).map_err(|_| {
                    Http3Error::ProtocolSpecificError(
                        "Invalid UTF-8 after Huffman name decode".into(),
                    )
                })?
            } else {
                std::str::from_utf8(name_encoded)
                    .map_err(|_| {
                        Http3Error::ProtocolSpecificError("Invalid UTF-8 in header name".into())
                    })?
                    .to_string()
            };
            pos += name_len;

            if pos >= buf.len() {
                return Err(Http3Error::ProtocolSpecificError("Missing value".into()));
            }
            let val_first = buf.get(pos).copied().ok_or_else(|| {
                Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK".into())
            })?;
            pos += 1;
            let is_huffman_val = (val_first & 0x80) != 0;
            let mut val_len = (val_first & 0x7f) as usize;
            if val_len == 127 {
                let slice = buf.get(pos..).ok_or_else(|| {
                    Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK".into())
                })?;
                let (val, len) = decode_int(slice)?;
                let val_usize = usize::try_from(val).map_err(|_| {
                    Http3Error::ProtocolSpecificError("QPACK length overflow".into())
                })?;
                val_len = val_len.checked_add(val_usize).ok_or_else(|| {
                    Http3Error::ProtocolSpecificError("QPACK length overflow".into())
                })?;
                pos += len;
            }
            if val_len > buf.len() - pos {
                return Err(Http3Error::ProtocolSpecificError("Invalid value length".into()));
            }
            let val_encoded = buf.get(pos..pos + val_len).ok_or_else(|| {
                Http3Error::ProtocolSpecificError("Unexpected end of buffer in QPACK value".into())
            })?;
            value = if is_huffman_val {
                let mut oct = octets::Octets::with_slice(val_encoded);
                let decoded = oct.get_huffman_decoded().map_err(|_| {
                    Http3Error::ProtocolSpecificError("Huffman value decode failed".into())
                })?;
                String::from_utf8(decoded).map_err(|_| {
                    Http3Error::ProtocolSpecificError(
                        "Invalid UTF-8 after Huffman value decode".into(),
                    )
                })?
            } else {
                std::str::from_utf8(val_encoded)
                    .map_err(|_| {
                        Http3Error::ProtocolSpecificError("Invalid UTF-8 in header value".into())
                    })?
                    .to_string()
            };
            pos += val_len;
        } else {
            return Err(Http3Error::ProtocolSpecificError("Unsupported QPACK format".into()));
        }

        // Lowercase check
        if name.chars().any(|c| c.is_ascii_uppercase()) {
            return Err(Http3Error::ProtocolSpecificError(
                "Upper case characters in header name".into(),
            ));
        }

        // Pseudo-header ordering check
        let is_pseudo = name.starts_with(':');
        if is_pseudo && seen_regular_header {
            return Err(Http3Error::ProtocolSpecificError(
                "Pseudo-header field appears after regular header field".into(),
            ));
        }

        match name.as_str() {
            ":method" => {
                if method.is_some() {
                    return Err(Http3Error::ProtocolSpecificError(
                        "Duplicate :method pseudo-header".into(),
                    ));
                }
                method = Some(value);
            }
            ":scheme" => {
                if scheme.is_some() {
                    return Err(Http3Error::ProtocolSpecificError(
                        "Duplicate :scheme pseudo-header".into(),
                    ));
                }
                if value != "https" {
                    return Err(Http3Error::ProtocolSpecificError("Invalid scheme".into()));
                }
                scheme = Some(value);
            }
            ":authority" => {
                if authority.is_some() {
                    return Err(Http3Error::ProtocolSpecificError(
                        "Duplicate :authority pseudo-header".into(),
                    ));
                }
                authority = Some(value);
            }
            ":path" => {
                if path.is_some() {
                    return Err(Http3Error::ProtocolSpecificError(
                        "Duplicate :path pseudo-header".into(),
                    ));
                }
                path = Some(value);
            }
            ":protocol" => {
                if protocol.is_some() {
                    return Err(Http3Error::ProtocolSpecificError(
                        "Duplicate :protocol pseudo-header".into(),
                    ));
                }
                protocol = Some(value);
            }
            ":status" => {
                if status.is_some() {
                    return Err(Http3Error::ProtocolSpecificError(
                        "Duplicate :status pseudo-header".into(),
                    ));
                }
                let status_code = value.parse::<u16>().map_err(|_| {
                    Http3Error::ProtocolSpecificError("Invalid status code format".into())
                })?;
                if !(100..=999).contains(&status_code) {
                    return Err(Http3Error::ProtocolSpecificError(
                        "Invalid status code format".into(),
                    ));
                }
                status = Some(status_code);
            }
            _ => {
                if is_pseudo {
                    return Err(Http3Error::ProtocolSpecificError(format!(
                        "Unknown pseudo-header: {name}"
                    )));
                }
                seen_regular_header = true;
                headers.append(&name, &value);
            }
        }
    }
    Ok(DecodedHeaders { headers, method, scheme, authority, path, protocol, status })
}

// RFC 9204 Section 4.1.1: Integer Representation
fn encode_int(mut val: u64, buf: &mut Vec<u8>) {
    while val >= 128 {
        buf.push((val % 128 + 128) as u8);
        val /= 128;
    }
    buf.push(val as u8);
}

// RFC 9204 Section 4.1.1: Integer Representation
fn decode_int(buf: &[u8]) -> Result<(u64, usize), Http3Error> {
    let mut val: u64 = 0;
    let mut shift = 0;
    for (i, &b) in buf.iter().enumerate() {
        let val_byte: u64 = (b & 127) as u64;
        if shift > 63 || val_byte > (u64::MAX >> shift) {
            return Err(Http3Error::ProtocolSpecificError("QPACK integer overflow".into()));
        }
        let term = val_byte << shift;
        val = val
            .checked_add(term)
            .ok_or_else(|| Http3Error::ProtocolSpecificError("QPACK integer overflow".into()))?;
        if b < 128 {
            return Ok((val, i + 1));
        }
        shift += 7;
    }
    Err(Http3Error::ProtocolSpecificError("Truncated QPACK integer".into()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::same_item_push, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn test_qpack_encode_decode_basic() {
        let mut headers = Headers::new();
        headers.append("custom-key", "custom-value");
        headers.append("another-key", "another-value");

        let encoded = encode_headers(
            Some("CONNECT"),
            Some("https"),
            Some("localhost"),
            Some("/test-path"),
            Some("webtransport"),
            Some("200"),
            &headers,
        );

        let decoded = decode_headers(&encoded);
        assert!(decoded.is_ok());
        let decoded = decoded.unwrap();
        assert_eq!(decoded.method.as_deref(), Some("CONNECT"));
        assert_eq!(decoded.scheme.as_deref(), Some("https"));
        assert_eq!(decoded.authority.as_deref(), Some("localhost"));
        assert_eq!(decoded.path.as_deref(), Some("/test-path"));
        assert_eq!(decoded.protocol.as_deref(), Some("webtransport"));
        assert_eq!(decoded.status, Some(200));
        assert_eq!(
            decoded.headers.get("custom-key").and_then(|v| v.first().map(|s| s.as_str())),
            Some("custom-value")
        );
        assert_eq!(
            decoded.headers.get("another-key").and_then(|v| v.first().map(|s| s.as_str())),
            Some("another-value")
        );
    }

    #[test]
    fn test_qpack_varint_overflow_protection() {
        let mut buf = vec![0x00, 0x00]; // prefix
        buf.push(0xc0 | 63); // Indexed Header Field, index = 63 (starts varint)
        for _ in 0..15 {
            buf.push(0xff); // continuous varint bytes
        }
        buf.push(0x00); // terminate varint

        let res = decode_headers(&buf);
        assert!(res.is_err());
        if let Err(Http3Error::ProtocolSpecificError(msg)) = res {
            assert!(msg.contains("integer overflow"));
        } else {
            panic!("Expected ProtocolSpecificError with integer overflow, got {res:?}");
        }
    }

    #[test]
    fn test_qpack_varint_overflow_shift_63() {
        let mut buf = vec![0x00, 0x00]; // prefix
        buf.push(0xc0 | 63); // Indexed Header Field, index = 63 (starts varint)
        for _ in 0..9 {
            buf.push(0xff);
        }
        buf.push(0x02); // shift = 63, value = 2 -> overflow

        let res = decode_headers(&buf);
        assert!(res.is_err());
        if let Err(Http3Error::ProtocolSpecificError(msg)) = res {
            assert!(msg.contains("integer overflow"));
        } else {
            panic!("Expected ProtocolSpecificError with integer overflow, got {res:?}");
        }
    }

    #[test]
    fn test_qpack_varint_truncated() {
        let mut buf = vec![0x00, 0x00]; // prefix
        buf.push(0xc0 | 63);
        buf.push(0xff);
        buf.push(0xff); // no terminator (all bytes have MSB set)

        let res = decode_headers(&buf);
        assert!(res.is_err());
        if let Err(Http3Error::ProtocolSpecificError(msg)) = res {
            assert!(msg.contains("Truncated"));
        } else {
            panic!("Expected ProtocolSpecificError with Truncated, got {res:?}");
        }
    }

    #[test]
    fn test_qpack_bounds_overflow_protection() {
        let mut buf = vec![0x00, 0x00]; // prefix
        buf.push(0x40 | 0x10 | 1); // Literal Header Field With Name Reference, static index 1 (:path)
        buf.push(127); // value len prefix
        let target_len = usize::MAX - 132;
        let mut val_len_bytes = Vec::new();
        let mut val = target_len as u64;
        while val >= 128 {
            val_len_bytes.push((val % 128 + 128) as u8);
            val /= 128;
        }
        val_len_bytes.push(val as u8);
        buf.extend(val_len_bytes);
        buf.push(0x00); // dummy value byte

        let res = decode_headers(&buf);
        assert!(res.is_err());
        if let Err(Http3Error::ProtocolSpecificError(msg)) = res {
            assert!(msg.contains("Invalid value length"));
        } else {
            panic!("Expected ProtocolSpecificError with Invalid value length, got {res:?}");
        }
    }

    #[test]
    fn test_qpack_index_overflow_protection() {
        let mut buf = vec![0x00, 0x00]; // prefix
        buf.push(0xc0 | 63); // Indexed, index starts at 63
        let mut val = (usize::MAX - 63) as u64;
        while val >= 128 {
            buf.push((val % 128 + 128) as u8);
            val /= 128;
        }
        buf.push(val as u8);

        let res = decode_headers(&buf);
        assert!(res.is_err());
        if let Err(Http3Error::ProtocolSpecificError(msg)) = res {
            assert!(
                msg.contains("Invalid static table index") || msg.contains("QPACK index overflow")
            );
        } else {
            panic!("Expected ProtocolSpecificError, got {res:?}");
        }
    }

    #[test]
    fn test_qpack_literal_prefix_compliance() {
        for len in 8..=14 {
            let name = "a".repeat(len);
            let mut headers = Headers::new();
            headers.append(&name, "value");

            let encoded = encode_headers(None, None, None, None, None, None, &headers);
            let first_byte = encoded[2];
            assert_eq!(first_byte & 0xe0, 0x20); // prefix 0010
            assert_eq!(first_byte & 0x10, 0x00); // N = 0
            assert_eq!(first_byte & 0x08, 0x00); // H = 0

            let decoded = decode_headers(&encoded);
            assert!(decoded.is_ok());
            let decoded = decoded.unwrap();
            assert_eq!(
                decoded.headers.get(&name).and_then(|v| v.first().map(|s| s.as_str())),
                Some("value")
            );
        }
    }

    #[test]
    fn test_qpack_huffman_decoding() {
        let mut buf = vec![0x00, 0x00]; // prefix
        buf.push(0x40 | 0x10 | 15); // Literal with Static Name Reference, index 15 (":method")
        buf.push(0x00); // varint 0 (index = 15 + 0 = 15)

        let value_to_encode = b"CONNECT";
        let mut enc_buf = vec![0; 100];
        let mut oct_enc = octets::OctetsMut::with_slice(&mut enc_buf);
        let start_off = oct_enc.off();
        oct_enc.put_huffman_encoded::<false>(value_to_encode).unwrap();
        let enc_len = oct_enc.off() - start_off;

        let val_first = 0x80 | (enc_len as u8); // H = 1
        buf.push(val_first);
        buf.extend_from_slice(&enc_buf[..enc_len]);

        let decoded = decode_headers(&buf);
        assert!(decoded.is_ok());
        let decoded = decoded.unwrap();
        assert_eq!(decoded.method.as_deref(), Some("CONNECT"));
    }

    #[test]
    fn test_qpack_status_code_parsing_error() {
        // status code: "abc"
        let buf_abc = vec![0x00, 0x00, 0x5f, 0x09, 0x03, b'a', b'b', b'c'];
        let res_abc = decode_headers(&buf_abc);
        assert!(res_abc.is_err());
        if let Err(Http3Error::ProtocolSpecificError(msg)) = res_abc {
            assert!(msg.contains("Invalid status code format"));
        } else {
            panic!("Expected ProtocolSpecificError for 'abc', got {res_abc:?}");
        }

        // status code: "70000"
        let buf_70000 = vec![0x00, 0x00, 0x5f, 0x09, 0x05, b'7', b'0', b'0', b'0', b'0'];
        let res_70000 = decode_headers(&buf_70000);
        assert!(res_70000.is_err());
        if let Err(Http3Error::ProtocolSpecificError(msg)) = res_70000 {
            assert!(msg.contains("Invalid status code format"));
        } else {
            panic!("Expected ProtocolSpecificError for '70000', got {res_70000:?}");
        }
    }

    #[test]
    fn test_qpack_prefix_validation() {
        // Too small
        let buf_small = vec![0x00];
        let res_small = decode_headers(&buf_small);
        assert!(res_small.is_err());
        assert!(matches!(res_small, Err(Http3Error::ProtocolSpecificError(_))));

        // Invalid prefix: [0x00, 0x01]
        let buf_invalid_1 = vec![0x00, 0x01, 0x99]; // 0x99 is index 25 (":status 200") -> normally valid, but prefix is bad
        let res_invalid_1 = decode_headers(&buf_invalid_1);
        assert!(res_invalid_1.is_err());
        assert!(matches!(res_invalid_1, Err(Http3Error::ProtocolSpecificError(_))));

        // Invalid prefix: [0x01, 0x00]
        let buf_invalid_2 = vec![0x01, 0x00, 0x99];
        let res_invalid_2 = decode_headers(&buf_invalid_2);
        assert!(res_invalid_2.is_err());
        assert!(matches!(res_invalid_2, Err(Http3Error::ProtocolSpecificError(_))));
    }

    #[test]
    fn test_qpack_int_roundtrip() {
        let boundary_values = [
            0u64,
            1,
            62,
            63,
            64,
            127,
            128,
            254,
            255,
            256,
            16383,
            16384,
            u32::MAX as u64,
            (u32::MAX as u64) + 1,
            u64::MAX - 1,
        ];
        for &val in &boundary_values {
            let mut buf = Vec::new();
            encode_int(val, &mut buf);
            let (decoded, len) = decode_int(&buf).unwrap();
            assert_eq!(decoded, val);
            assert_eq!(len, buf.len());
        }

        let mut seed: u64 = 0x1234_5678_9ABC_DEF0;
        for _ in 0..1000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let val = seed;
            let mut buf = Vec::new();
            encode_int(val, &mut buf);
            let (decoded, len) = decode_int(&buf).unwrap();
            assert_eq!(decoded, val);
            assert_eq!(len, buf.len());
        }
    }

    #[test]
    fn test_qpack_decode_int_no_panic() {
        let mut seed: u64 = 0xFEDC_BA98_7654_3210;
        for len in 0..100 {
            let mut bytes = Vec::with_capacity(len);
            for _ in 0..len {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                bytes.push(seed as u8);
            }
            let _ = decode_int(&bytes);
        }
    }

    #[test]
    fn test_qpack_h3_compliance_and_validation() {
        // 1. Case sensitivity: Uppercase header name must be rejected
        let mut buf_upper = vec![0x00, 0x00];
        buf_upper.push(0x27); // Literal without ref, name_len prefix = 7
        encode_int(3, &mut buf_upper); // excess len = 3, total name_len = 10
        buf_upper.extend_from_slice(b"Custom-Key");
        buf_upper.push(5); // val_len = 5
        buf_upper.extend_from_slice(b"value");

        let res_upper = decode_headers(&buf_upper);
        assert!(matches!(res_upper, Err(Http3Error::ProtocolSpecificError(_))));

        // 2. Pseudo-header order: Pseudo-header after regular header must be rejected
        let mut buf_bad_order = vec![0x00, 0x00];
        buf_bad_order.push(0x27);
        encode_int(3, &mut buf_bad_order);
        buf_bad_order.extend_from_slice(b"custom-key");
        buf_bad_order.push(12);
        buf_bad_order.extend_from_slice(b"custom-value");
        buf_bad_order.push(0x40 | 0x10 | 15);
        buf_bad_order.push(0);
        buf_bad_order.push(7);
        buf_bad_order.extend_from_slice(b"CONNECT");

        let res_bad_order = decode_headers(&buf_bad_order);
        assert!(matches!(res_bad_order, Err(Http3Error::ProtocolSpecificError(_))));
        if let Err(Http3Error::ProtocolSpecificError(msg)) = res_bad_order {
            assert!(msg.contains("after regular header"));
        } else {
            panic!("Expected ProtocolSpecificError, got {res_bad_order:?}");
        }

        // 3. Duplicate checks: Duplicate :method must be rejected
        let mut buf_dup = vec![0x00, 0x00];
        buf_dup.push(0x40 | 0x10 | 15);
        buf_dup.push(0);
        buf_dup.push(7);
        buf_dup.extend_from_slice(b"CONNECT");
        buf_dup.push(0x40 | 0x10 | 15);
        buf_dup.push(0);
        buf_dup.push(7);
        buf_dup.extend_from_slice(b"CONNECT");
        let res_dup = decode_headers(&buf_dup);
        assert!(matches!(res_dup, Err(Http3Error::ProtocolSpecificError(_))));
        if let Err(Http3Error::ProtocolSpecificError(msg)) = res_dup {
            assert!(msg.contains("Duplicate :method"));
        } else {
            panic!("Expected ProtocolSpecificError, got {res_dup:?}");
        }
    }
}
