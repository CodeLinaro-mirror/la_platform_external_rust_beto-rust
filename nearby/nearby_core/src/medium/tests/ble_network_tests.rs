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

use crate::medium::ble_network::BleNetwork;
use crate::medium::{
    ConnectionMedium, MediumReader, MediumWriter, Network, NetworkRole, NetworkType, PhysicalSocket,
};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
use unified_protocol_common::UdpSocket;

struct FakePhysicalSocket {
    medium: ConnectionMedium,
    reader: MediumReader,
    writer: MediumWriter,
}

impl PhysicalSocket for FakePhysicalSocket {
    fn medium(&self) -> ConnectionMedium {
        self.medium
    }
    fn reader(&self) -> MediumReader {
        self.reader.clone()
    }
    fn writer(&self) -> MediumWriter {
        self.writer.clone()
    }
}

#[tokio::test]
async fn test_ble_network_setup_success() {
    let (stream_client, stream_host) = duplex(1024);

    let (reader_c, writer_c) = tokio::io::split(stream_client);
    let (reader_h, writer_h) = tokio::io::split(stream_host);

    let socket_c = Box::new(FakePhysicalSocket {
        medium: ConnectionMedium::BleL2cap,
        reader: MediumReader(Arc::new(tokio::sync::Mutex::new(Box::new(reader_c)))),
        writer: MediumWriter(Arc::new(tokio::sync::Mutex::new(Box::new(writer_c)))),
    });

    let socket_h = Box::new(FakePhysicalSocket {
        medium: ConnectionMedium::BleL2cap,
        reader: MediumReader(Arc::new(tokio::sync::Mutex::new(Box::new(reader_h)))),
        writer: MediumWriter(Arc::new(tokio::sync::Mutex::new(Box::new(writer_h)))),
    });

    let (net_c_res, net_h_res) = tokio::join!(
        BleNetwork::new(socket_c, NetworkRole::Client),
        BleNetwork::new(socket_h, NetworkRole::Host)
    );

    let net_c = net_c_res.unwrap();
    let net_h = net_h_res.unwrap();

    let info_c = net_c.network_info();
    let info_h = net_h.network_info();

    assert_eq!(info_c.network_type, NetworkType::L2cap);
    assert_eq!(info_h.network_type, NetworkType::L2cap);

    // Verify IPv6 ULA constraints (fd00::/8 range, Subnet ID = 0)
    match info_c.ip_address {
        IpAddr::V6(ip) => {
            let octets = ip.octets();
            assert_eq!(octets[0], 0xfd);
            assert_eq!(octets[6], 0);
            assert_eq!(octets[7], 0);
        }
        _ => panic!("Expected IPv6 local address"),
    }

    match info_h.ip_address {
        IpAddr::V6(ip) => {
            let octets = ip.octets();
            assert_eq!(octets[0], 0xfd);
            assert_eq!(octets[6], 0);
            assert_eq!(octets[7], 0);
        }
        _ => panic!("Expected IPv6 local address"),
    }

    assert_ne!(info_c.ip_address, info_h.ip_address);
}

#[tokio::test]
async fn test_ble_network_setup_version_mismatch() {
    let (stream_client, stream_host) = duplex(1024);

    let (reader_c, writer_c) = tokio::io::split(stream_client);
    let (mut reader_h, mut writer_h) = tokio::io::split(stream_host);

    let socket_c = Box::new(FakePhysicalSocket {
        medium: ConnectionMedium::BleL2cap,
        reader: MediumReader(Arc::new(tokio::sync::Mutex::new(Box::new(reader_c)))),
        writer: MediumWriter(Arc::new(tokio::sync::Mutex::new(Box::new(writer_c)))),
    });

    let client_task =
        tokio::spawn(async move { BleNetwork::new(socket_c, NetworkRole::Client).await });

    // Simulating a custom host that returns an invalid version choice (e.g., version 1)
    let host_task = tokio::spawn(async move {
        // Read client's 2-byte length
        let mut len_bytes = [0u8; 2];
        let _ = reader_h.read_exact(&mut len_bytes).await.unwrap();
        let length = u16::from_be_bytes(len_bytes) as usize;
        let mut payload = vec![0u8; length];
        let _ = reader_h.read_exact(&mut payload).await.unwrap();

        // Write unsupported version response (version 1, flags 0)
        let response = 0x01_00_00_00u32.to_be_bytes();
        writer_h.write_all(&response).await.unwrap();
        writer_h.flush().await.unwrap();
    });

    let _ = host_task.await;
    let net_c_res = client_task.await.unwrap();
    assert!(net_c_res.is_err());
}

#[tokio::test]
async fn test_ble_udp_transmission_success() {
    let (stream_client, stream_host) = duplex(1024);

    let (reader_c, writer_c) = tokio::io::split(stream_client);
    let (reader_h, writer_h) = tokio::io::split(stream_host);

    let socket_c = Box::new(FakePhysicalSocket {
        medium: ConnectionMedium::BleL2cap,
        reader: MediumReader(Arc::new(tokio::sync::Mutex::new(Box::new(reader_c)))),
        writer: MediumWriter(Arc::new(tokio::sync::Mutex::new(Box::new(writer_c)))),
    });

    let socket_h = Box::new(FakePhysicalSocket {
        medium: ConnectionMedium::BleL2cap,
        reader: MediumReader(Arc::new(tokio::sync::Mutex::new(Box::new(reader_h)))),
        writer: MediumWriter(Arc::new(tokio::sync::Mutex::new(Box::new(writer_h)))),
    });

    let (net_c_res, net_h_res) = tokio::join!(
        BleNetwork::new(socket_c, NetworkRole::Client),
        BleNetwork::new(socket_h, NetworkRole::Host)
    );

    let net_c = net_c_res.unwrap();
    let net_h = net_h_res.unwrap();

    let udp_c = net_c.create_udp_socket(1234).unwrap();
    let udp_h = net_h.create_udp_socket(5678).unwrap();

    // Verify local/peer addresses
    let local_addr_c = udp_c.local_addr().unwrap();
    let peer_addr_c = udp_c.peer_addr().unwrap();
    assert_eq!(local_addr_c.port(), 1234);
    assert_eq!(peer_addr_c.port(), 443);

    // Send payload (<= 1200 bytes) from Client (1234) to Host (5678)
    let payload = b"hello ble network";
    let target = SocketAddr::new(peer_addr_c.ip(), 5678);
    let bytes_sent = udp_c.send_to(payload, target).await.unwrap();
    assert_eq!(bytes_sent, payload.len());
    assert_eq!(udp_c.peer_addr().unwrap().port(), 5678);

    // Receive on Host
    let mut buf = [0u8; 100];
    let (bytes_received, from_addr) = udp_h.recv_from(&mut buf).await.unwrap();
    assert_eq!(bytes_received, payload.len());
    assert_eq!(&buf[..bytes_received], payload);
    assert_eq!(from_addr.port(), 1234);
    assert_eq!(udp_h.peer_addr().unwrap().port(), 1234);
}

#[tokio::test]
async fn test_ble_udp_transmission_oversized_dropped() {
    let (stream_client, stream_host) = duplex(2048);

    let (reader_c, writer_c) = tokio::io::split(stream_client);
    let (reader_h, writer_h) = tokio::io::split(stream_host);

    let socket_c = Box::new(FakePhysicalSocket {
        medium: ConnectionMedium::BleL2cap,
        reader: MediumReader(Arc::new(tokio::sync::Mutex::new(Box::new(reader_c)))),
        writer: MediumWriter(Arc::new(tokio::sync::Mutex::new(Box::new(writer_c)))),
    });

    let socket_h = Box::new(FakePhysicalSocket {
        medium: ConnectionMedium::BleL2cap,
        reader: MediumReader(Arc::new(tokio::sync::Mutex::new(Box::new(reader_h)))),
        writer: MediumWriter(Arc::new(tokio::sync::Mutex::new(Box::new(writer_h)))),
    });

    let (net_c_res, net_h_res) = tokio::join!(
        BleNetwork::new(socket_c, NetworkRole::Client),
        BleNetwork::new(socket_h, NetworkRole::Host)
    );

    let net_c = net_c_res.unwrap();
    let net_h = net_h_res.unwrap();

    let udp_c = net_c.create_udp_socket(1234).unwrap();
    let udp_h = net_h.create_udp_socket(5678).unwrap();

    let peer_addr_c = udp_c.peer_addr().unwrap();
    let target = SocketAddr::new(peer_addr_c.ip(), 5678);

    // Send oversized payload (1201 bytes) - should be silently dropped
    let oversized_payload = vec![0x41u8; 1201];
    let bytes_sent = udp_c.send_to(&oversized_payload, target).await.unwrap();
    assert_eq!(bytes_sent, 1201); // Returns successful count, but dropped silently

    // Send valid payload (1200 bytes)
    let valid_payload = vec![0x42u8; 1200];
    let bytes_sent_valid = udp_c.send_to(&valid_payload, target).await.unwrap();
    assert_eq!(bytes_sent_valid, 1200);

    // Receive on Host - should receive the 1200-byte packet, NOT the 1201-byte one
    let mut recv_buf = vec![0u8; 2000];
    let (bytes_received, from_addr) = udp_h.recv_from(&mut recv_buf).await.unwrap();
    assert_eq!(bytes_received, 1200);
    assert_eq!(&recv_buf[..bytes_received], &valid_payload);
    assert_eq!(from_addr.port(), 1234);
}
