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

use crate::medium::{ConnectionMedium, MediumReader, MediumWriter, PhysicalSocket};
use crate::session::transport::multiplexing_packet_io::{
    self, MultiplexingPacketReceiver, MultiplexingPacketSender,
};
use crate::session::transport::stream_packet_io::{self, StreamPacketReceiver, StreamPacketSender};
use async_trait::async_trait;
use http3::{PacketReceiver, PacketSender};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, Mutex};

struct FakePhysicalSocket {
    reader: MediumReader,
    writer: MediumWriter,
}

impl FakePhysicalSocket {
    fn new(stream: DuplexStream) -> Self {
        let (reader, writer) = tokio::io::split(stream);
        Self {
            reader: MediumReader(Arc::new(Mutex::new(Box::new(reader)))),
            writer: MediumWriter(Arc::new(Mutex::new(Box::new(writer)))),
        }
    }
}

#[async_trait]
impl PhysicalSocket for FakePhysicalSocket {
    fn medium(&self) -> ConnectionMedium {
        ConnectionMedium::BleL2cap
    }

    fn reader(&self) -> MediumReader {
        self.reader.clone()
    }

    fn writer(&self) -> MediumWriter {
        self.writer.clone()
    }
}

#[tokio::test(start_paused = true)]
async fn test_single_packet_framing() {
    let (client_rw, server_rw) = tokio::io::duplex(4096);
    let client_socket = FakePhysicalSocket::new(client_rw);
    let server_socket = FakePhysicalSocket::new(server_rw);

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (client_tx, _client_rx) =
        stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);
    let (_server_tx, server_rx) =
        stream_packet_io::new(server_socket.reader(), server_socket.writer(), peer_addr);

    let payload = b"Hello, StreamPacketIO!";
    let _ = client_tx.send_to(payload, peer_addr).await.unwrap();

    let mut buf = [0u8; 1024];
    let (len, addr) = server_rx.recv_from(&mut buf).await.unwrap();
    assert_eq!(len, payload.len());
    assert_eq!(&buf[..len], payload);
    assert_eq!(addr, peer_addr);
}

#[tokio::test(start_paused = true)]
async fn test_multi_packet_stream() {
    let (client_rw, server_rw) = tokio::io::duplex(65536);
    let client_socket = FakePhysicalSocket::new(client_rw);
    let server_socket = FakePhysicalSocket::new(server_rw);

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (client_tx, _client_rx) =
        stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);
    let (_server_tx, server_rx) =
        stream_packet_io::new(server_socket.reader(), server_socket.writer(), peer_addr);

    let packets = [
        b"Packet 1".to_vec(),
        vec![42u8; 500],
        vec![7u8; 1000],
        b"Packet 4".to_vec(),
        vec![99u8; 200],
    ];

    for packet in &packets {
        let _ = client_tx.send_to(packet, peer_addr).await.unwrap();
    }

    let mut buf = [0u8; 2048];
    for expected in &packets {
        let (len, _) = server_rx.recv_from(&mut buf).await.unwrap();
        assert_eq!(len, expected.len());
        assert_eq!(&buf[..len], expected);
    }
}

#[tokio::test(start_paused = true)]
async fn test_multiplexer_demuxing() {
    let (socket_tx, socket_rx) = mpsc::channel(10);
    let (_multiplexer_tx, multiplexer_rx, _mux_handle) = multiplexing_packet_io::new(socket_rx);

    let mut client_txs = Vec::new();
    let mut _client_rxs = Vec::new();
    for _ in 0..3 {
        let (client_rw, server_rw) = tokio::io::duplex(4096);
        let client_socket = FakePhysicalSocket::new(client_rw);
        let server_socket = Box::new(FakePhysicalSocket::new(server_rw));

        socket_tx.send(server_socket).await.unwrap();

        let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
        let (client_tx, client_rx) =
            stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);
        client_txs.push(client_tx);
        _client_rxs.push(client_rx);
    }

    // Give multiplexer listener task a moment to accept sockets
    tokio::task::yield_now().await;

    for (i, client_tx) in client_txs.iter().enumerate() {
        let payload = format!("Payload {i}").into_bytes();
        let _ = client_tx.send_to(&payload, client_tx.peer_addr()).await.unwrap();
    }

    let mut buf = [0u8; 1024];
    let mut received_addrs = std::collections::HashSet::new();
    for _ in 0..3 {
        let (len, addr) = multiplexer_rx.recv_from(&mut buf).await.unwrap();
        assert!(len > 0);
        let _ = received_addrs.insert(addr);
    }
    assert_eq!(received_addrs.len(), 3);
}

#[tokio::test(start_paused = true)]
async fn test_multiplexer_routing() {
    let (socket_tx, socket_rx) = mpsc::channel(10);
    let (multiplexer_tx, multiplexer_rx, _mux_handle) = multiplexing_packet_io::new(socket_rx);

    let (client1_rw, server1_rw) = tokio::io::duplex(4096);
    let (client2_rw, server2_rw) = tokio::io::duplex(4096);

    let client1_socket = FakePhysicalSocket::new(client1_rw);
    let client2_socket = FakePhysicalSocket::new(client2_rw);

    socket_tx.send(Box::new(FakePhysicalSocket::new(server1_rw))).await.unwrap();
    socket_tx.send(Box::new(FakePhysicalSocket::new(server2_rw))).await.unwrap();

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (_client1_tx, client1_rx) =
        stream_packet_io::new(client1_socket.reader(), client1_socket.writer(), peer_addr);
    let (client2_tx, client2_rx) =
        stream_packet_io::new(client2_socket.reader(), client2_socket.writer(), peer_addr);

    tokio::task::yield_now().await;

    // Send a packet from client2 to discover its server-assigned virtual address
    let _ = client2_tx.send_to(b"Ping", peer_addr).await.unwrap();
    let mut buf = [0u8; 1024];
    let (_, client2_virtual_addr) = multiplexer_rx.recv_from(&mut buf).await.unwrap();

    // Send response from multiplexer targeting client2
    let response = b"Response to Client 2";
    let _ = multiplexer_tx.send_to(response, client2_virtual_addr).await.unwrap();

    let (len, _) = client2_rx.recv_from(&mut buf).await.unwrap();
    assert_eq!(&buf[..len], response);

    // Verify client1 did not receive anything (recv_from would block/timeout)
    let result =
        tokio::time::timeout(std::time::Duration::from_millis(10), client1_rx.recv_from(&mut buf))
            .await;
    assert!(result.is_err());
}

#[tokio::test(start_paused = true)]
async fn test_full_duplex_concurrency() {
    let (client_rw, server_rw) = tokio::io::duplex(65536);
    let client_socket = FakePhysicalSocket::new(client_rw);
    let server_socket = FakePhysicalSocket::new(server_rw);

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (client_tx, _client_rx) =
        stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);
    let (_server_tx, server_rx) =
        stream_packet_io::new(server_socket.reader(), server_socket.writer(), peer_addr);

    let client_io_tx = Arc::new(client_tx);
    let tx_task = tokio::spawn(async move {
        for i in 0u8..100 {
            let payload = vec![i; 100];
            let _ = client_io_tx.send_to(&payload, peer_addr).await.unwrap();
        }
    });

    let client_io_rx = Arc::new(server_rx);
    let rx_task = tokio::spawn(async move {
        let mut buf = [0u8; 1024];
        for i in 0u8..100 {
            let (len, _) = client_io_rx.recv_from(&mut buf).await.unwrap();
            assert_eq!(len, 100);
            assert_eq!(buf[0], i);
        }
    });

    tokio::try_join!(tx_task, rx_task).unwrap();
}

#[tokio::test(start_paused = true)]
async fn test_multi_client_stress_test() {
    let (socket_tx, socket_rx) = mpsc::channel(50);
    let (_multiplexer_tx, multiplexer_rx, _mux_handle) = multiplexing_packet_io::new(socket_rx);
    let multiplexer_rx = Arc::new(multiplexer_rx);

    let mut client_txs = Vec::new();
    let mut _client_rxs = Vec::new();
    for _ in 0..10 {
        let (client_rw, server_rw) = tokio::io::duplex(65536);
        let client_socket = FakePhysicalSocket::new(client_rw);
        socket_tx.send(Box::new(FakePhysicalSocket::new(server_rw))).await.unwrap();

        let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
        let (client_tx, client_rx) =
            stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);
        client_txs.push(Arc::new(client_tx));
        _client_rxs.push(client_rx);
    }

    tokio::task::yield_now().await;

    let mut tx_tasks = Vec::new();
    for client_tx in client_txs {
        let task = tokio::spawn(async move {
            for _ in 0..50 {
                let _ = client_tx.send_to(b"Stress Packet", client_tx.peer_addr()).await.unwrap();
            }
        });
        tx_tasks.push(task);
    }

    let multiplexer_rx = multiplexer_rx.clone();
    let rx_task = tokio::spawn(async move {
        let mut buf = [0u8; 1024];
        for _ in 0..500 {
            let (len, _) = multiplexer_rx.recv_from(&mut buf).await.unwrap();
            assert_eq!(len, 13); // "Stress Packet".len()
        }
    });

    for task in tx_tasks {
        task.await.unwrap();
    }
    rx_task.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn test_stream_packet_io_drop_cleanup() {
    let (client_rw, _server_rw) = tokio::io::duplex(4096);
    let client_socket = FakePhysicalSocket::new(client_rw);
    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);

    let (_client_tx, client_rx) =
        stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);
    tokio::task::yield_now().await;

    // Dropping client_rx should abort the background reader
    drop(client_rx);
    tokio::task::yield_now().await;
}

#[tokio::test(start_paused = true)]
async fn test_multiplexer_drop_cleanup() {
    let (socket_tx, socket_rx) = mpsc::channel(10);
    let (_multiplexer_tx, multiplexer_rx, _mux_handle) = multiplexing_packet_io::new(socket_rx);

    let (client_rw, server_rw) = tokio::io::duplex(4096);
    let _client_socket = FakePhysicalSocket::new(client_rw);
    socket_tx.send(Box::new(FakePhysicalSocket::new(server_rw))).await.unwrap();

    tokio::task::yield_now().await;

    // Dropping multiplexer_rx should abort listener and all connection reader tasks
    drop(multiplexer_rx);
    tokio::task::yield_now().await;
}

#[tokio::test(start_paused = true)]
async fn test_peer_disconnection_cleanup() {
    let (socket_tx, socket_rx) = mpsc::channel(10);
    let (_multiplexer_tx, multiplexer_rx, _mux_handle) = multiplexing_packet_io::new(socket_rx);

    let (client_rw, server_rw) = tokio::io::duplex(4096);
    let client_socket = FakePhysicalSocket::new(client_rw);
    socket_tx.send(Box::new(FakePhysicalSocket::new(server_rw))).await.unwrap();

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (client_tx, client_rx) =
        stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);

    tokio::task::yield_now().await;
    let _ = client_tx.send_to(b"Ping", peer_addr).await.unwrap();

    let mut buf = [0u8; 1024];
    let (_, _) = multiplexer_rx.recv_from(&mut buf).await.unwrap();

    // Simulate physical socket closure by dropping client side
    drop(client_tx);
    drop(client_rx);
    drop(client_socket);

    tokio::task::yield_now().await;
    // Multiplexer reader task should exit cleanly on EOF
}

#[tokio::test(start_paused = true)]
async fn test_malicious_length_prefix_dos() {
    let (mut client_rw, server_rw) = tokio::io::duplex(4096);
    let server_socket = FakePhysicalSocket::new(server_rw);

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (_server_tx, server_rx) =
        stream_packet_io::new(server_socket.reader(), server_socket.writer(), peer_addr);

    // Send a malicious length prefix (50 MB) directly into the raw stream
    let malicious_len: u32 = 50_000_000;
    client_rw.write_u32(malicious_len).await.unwrap();
    client_rw.flush().await.unwrap();

    let mut buf = [0u8; 1024];
    let result = server_rx.recv_from(&mut buf).await;
    assert!(result.is_err());
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
}

#[tokio::test(start_paused = true)]
async fn test_buffer_too_small() {
    let (client_rw, server_rw) = tokio::io::duplex(4096);
    let client_socket = FakePhysicalSocket::new(client_rw);
    let server_socket = FakePhysicalSocket::new(server_rw);

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (client_tx, _client_rx) =
        stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);
    let (_server_tx, server_rx) =
        stream_packet_io::new(server_socket.reader(), server_socket.writer(), peer_addr);

    let payload = vec![42u8; 500];
    let _ = client_tx.send_to(&payload, peer_addr).await.unwrap();

    let mut small_buf = [0u8; 100]; // Buffer smaller than 500
    let result = server_rx.recv_from(&mut small_buf).await;
    assert!(result.is_err());
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
}

#[tokio::test(start_paused = true)]
async fn test_unknown_target_routing() {
    let (_socket_tx, socket_rx) = mpsc::channel(10);
    let (multiplexer_tx, _multiplexer_rx, _mux_handle) = multiplexing_packet_io::new(socket_rx);

    let unknown_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 54321);
    let result = multiplexer_tx.send_to(b"Lost Packet", unknown_addr).await;
    assert!(result.is_err());
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::AddrNotAvailable);
}

#[tokio::test(start_paused = true)]
async fn test_broken_pipe_on_write() {
    let (socket_tx, socket_rx) = mpsc::channel(10);
    let (multiplexer_tx, multiplexer_rx, _mux_handle) = multiplexing_packet_io::new(socket_rx);

    let (client_rw, server_rw) = tokio::io::duplex(4096);
    let client_socket = FakePhysicalSocket::new(client_rw);
    socket_tx.send(Box::new(FakePhysicalSocket::new(server_rw))).await.unwrap();

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (client_tx, client_rx) =
        stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);

    tokio::task::yield_now().await;
    let _ = client_tx.send_to(b"Ping", peer_addr).await.unwrap();

    let mut buf = [0u8; 1024];
    let (_, virtual_addr) = multiplexer_rx.recv_from(&mut buf).await.unwrap();

    // Forcefully close client side to break pipe
    drop(client_tx);
    drop(client_rx);
    drop(client_socket);
    tokio::task::yield_now().await;

    let result = multiplexer_tx.send_to(b"Response", virtual_addr).await;
    assert!(result.is_err());
}

#[tokio::test(start_paused = true)]
async fn test_stream_packet_io_pmtu_probe_drop() {
    let (client_rw, server_rw) = tokio::io::duplex(4096);
    let client_socket = FakePhysicalSocket::new(client_rw);
    let server_socket = FakePhysicalSocket::new(server_rw);

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (client_tx, _client_rx) =
        stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);
    let (_server_tx, server_rx) =
        stream_packet_io::new(server_socket.reader(), server_socket.writer(), peer_addr);

    // Send a payload larger than 1200 bytes (e.g. 1500 bytes)
    let payload = vec![42u8; 1500];
    let sent_len = client_tx.send_to(&payload, peer_addr).await.unwrap();
    assert_eq!(sent_len, payload.len());

    // Verify server_rx did not receive anything (recv_from would block/timeout)
    let mut buf = [0u8; 2048];
    let result =
        tokio::time::timeout(std::time::Duration::from_millis(10), server_rx.recv_from(&mut buf))
            .await;
    assert!(result.is_err());
}

#[tokio::test(start_paused = true)]
async fn test_multiplexer_pmtu_probe_drop() {
    let (socket_tx, socket_rx) = mpsc::channel(10);
    let (multiplexer_tx, multiplexer_rx, _mux_handle) = multiplexing_packet_io::new(socket_rx);

    let (client_rw, server_rw) = tokio::io::duplex(4096);
    let client_socket = FakePhysicalSocket::new(client_rw);
    socket_tx.send(Box::new(FakePhysicalSocket::new(server_rw))).await.unwrap();

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (client_tx, client_rx) =
        stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);

    tokio::task::yield_now().await;

    // Send a small packet from client to establish virtual address
    let _ = client_tx.send_to(b"Ping", peer_addr).await.unwrap();
    let mut buf = [0u8; 2048];
    let (_, virtual_addr) = multiplexer_rx.recv_from(&mut buf).await.unwrap();

    // Send a payload larger than 1200 bytes (e.g. 1500 bytes) from multiplexer to client
    let payload = vec![42u8; 1500];
    let sent_len = multiplexer_tx.send_to(&payload, virtual_addr).await.unwrap();
    assert_eq!(sent_len, payload.len());

    // Verify client_rx did not receive anything (recv_from would block/timeout)
    let result =
        tokio::time::timeout(std::time::Duration::from_millis(10), client_rx.recv_from(&mut buf))
            .await;
    assert!(result.is_err());
}

#[tokio::test(start_paused = true)]
async fn test_multiplexer_assigns_ipv6_ula() {
    let (socket_tx, socket_rx) = mpsc::channel(10);
    let (_multiplexer_tx, multiplexer_rx, _mux_handle) = multiplexing_packet_io::new(socket_rx);

    let (client_rw, server_rw) = tokio::io::duplex(4096);
    let client_socket = FakePhysicalSocket::new(client_rw);
    socket_tx.send(Box::new(FakePhysicalSocket::new(server_rw))).await.unwrap();

    let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345);
    let (client_tx, _client_rx) =
        stream_packet_io::new(client_socket.reader(), client_socket.writer(), peer_addr);

    tokio::task::yield_now().await;
    let _ = client_tx.send_to(b"Ping", peer_addr).await.unwrap();

    let mut buf = [0u8; 1024];
    let (_, virtual_addr) = multiplexer_rx.recv_from(&mut buf).await.unwrap();

    assert!(matches!(virtual_addr.ip(), IpAddr::V6(_)), "Expected IPv6 ULA address");
    if let IpAddr::V6(ipv6) = virtual_addr.ip() {
        assert_eq!(ipv6.octets()[0], 0xfd);
        assert_eq!(&ipv6.octets()[6..=7], &[0, 0]);
    }
    assert!(virtual_addr.port() >= 49152);
}
