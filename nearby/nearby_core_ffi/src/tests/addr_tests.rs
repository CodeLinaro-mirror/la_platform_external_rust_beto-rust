// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::types::SocketAddrFfi;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};

#[test]
fn test_ipv4_conversion() {
    let ffi_addr = SocketAddrFfi { address: "192.168.1.1".to_string(), port: 8080 };

    // TryFrom: Ffi -> SocketAddr
    let socket_addr = SocketAddr::try_from(ffi_addr.clone()).expect("Valid IPv4");
    assert!(socket_addr.is_ipv4());
    assert_eq!(socket_addr.ip(), "192.168.1.1".parse::<IpAddr>().unwrap());
    assert_eq!(socket_addr.port(), 8080);

    // From: SocketAddr -> Ffi
    let ffi_converted = SocketAddrFfi::from(socket_addr);
    assert_eq!(ffi_converted.address, "192.168.1.1");
    assert_eq!(ffi_converted.port, 8080);
}

#[test]
fn test_ipv6_standard_conversion() {
    let ffi_addr = SocketAddrFfi { address: "::1".to_string(), port: 8080 };

    // TryFrom: Ffi -> SocketAddr
    let socket_addr = SocketAddr::try_from(ffi_addr.clone()).expect("Valid IPv6");
    assert!(socket_addr.is_ipv6());
    assert_eq!(socket_addr.ip(), "::1".parse::<IpAddr>().unwrap());
    assert_eq!(socket_addr.port(), 8080);

    if let SocketAddr::V6(addr_v6) = socket_addr {
        assert_eq!(addr_v6.scope_id(), 0);
    } else {
        panic!("Expected IPv6 address");
    }

    // From: SocketAddr -> Ffi
    let ffi_converted = SocketAddrFfi::from(socket_addr);
    assert_eq!(ffi_converted.address, "::1");
    assert_eq!(ffi_converted.port, 8080);
}

#[test]
fn test_ipv6_with_scope_id_conversion() {
    let ffi_addr = SocketAddrFfi { address: "fe80::1%70".to_string(), port: 8080 };

    // TryFrom: Ffi -> SocketAddr (should parse scope ID correctly)
    let socket_addr = SocketAddr::try_from(ffi_addr.clone()).expect("Valid IPv6 with scope");
    assert!(socket_addr.is_ipv6());
    assert_eq!(socket_addr.port(), 8080);

    if let SocketAddr::V6(addr_v6) = socket_addr {
        assert_eq!(addr_v6.ip(), &"fe80::1".parse::<Ipv6Addr>().unwrap());
        assert_eq!(addr_v6.scope_id(), 70);
    } else {
        panic!("Expected IPv6 address");
    }

    // From: SocketAddr -> Ffi (should preserve scope ID)
    let ffi_converted = SocketAddrFfi::from(socket_addr);
    assert_eq!(ffi_converted.address, "fe80::1%70");
    assert_eq!(ffi_converted.port, 8080);
}

#[test]
fn test_conversion_invalid_ip_fails() {
    let ffi_addr = SocketAddrFfi { address: "invalid_ip".to_string(), port: 8080 };
    let res = SocketAddr::try_from(ffi_addr);
    assert!(res.is_err());
}

#[test]
fn test_conversion_invalid_scope_fails() {
    let ffi_addr = SocketAddrFfi { address: "fe80::1%invalid".to_string(), port: 8080 };
    let res = SocketAddr::try_from(ffi_addr);
    assert!(res.is_err());
}

#[test]
fn test_conversion_ipv4_with_scope_fails() {
    let ffi_addr = SocketAddrFfi { address: "192.168.1.1%70".to_string(), port: 8080 };
    let res = SocketAddr::try_from(ffi_addr);
    assert!(res.is_err());
}
