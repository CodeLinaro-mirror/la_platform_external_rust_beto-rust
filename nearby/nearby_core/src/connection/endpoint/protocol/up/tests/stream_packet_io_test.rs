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

use crate::connection::endpoint::protocol::up::stream_packet_io::StreamPacketIO;
use crate::medium::{MediumReader, MediumWriter};
use http3::{PacketReceiver, PacketSender};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex as AsyncMutex;

#[tokio::test]
async fn test_send_framing() {
    let (client, mut server) = duplex(1024);
    let (reader, writer) = tokio::io::split(client);
    let reader = MediumReader(Arc::new(AsyncMutex::new(Box::new(reader))));
    let writer = MediumWriter(Arc::new(AsyncMutex::new(Box::new(writer))));
    let stream_io = StreamPacketIO::new(reader, writer);

    let payload = b"hello world";
    let len = stream_io
        .send_to(payload, SocketAddr::new(IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)), 0))
        .await
        .unwrap();
    assert_eq!(len, payload.len());

    let mut len_bytes = [0u8; 4];
    let _ = server.read_exact(&mut len_bytes).await.unwrap();
    assert_eq!(u32::from_be_bytes(len_bytes), payload.len() as u32);

    let mut received_payload = vec![0u8; payload.len()];
    let _ = server.read_exact(&mut received_payload).await.unwrap();
    assert_eq!(&received_payload, payload);
}

#[tokio::test]
async fn test_recv_framing() {
    let (client, mut server) = duplex(1024);
    let (reader, writer) = tokio::io::split(client);
    let reader = MediumReader(Arc::new(AsyncMutex::new(Box::new(reader))));
    let writer = MediumWriter(Arc::new(AsyncMutex::new(Box::new(writer))));
    let stream_io = StreamPacketIO::new(reader, writer);

    let payload = b"hello world";
    let len_bytes = (payload.len() as u32).to_be_bytes();
    server.write_all(&len_bytes).await.unwrap();
    server.write_all(payload).await.unwrap();

    let mut buf = [0u8; 1024];
    let (len, addr) = stream_io.recv_from(&mut buf).await.unwrap();
    assert_eq!(len, payload.len());
    assert_eq!(&buf[..len], payload);
    assert_eq!(addr.ip(), IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
    assert!(addr.port() >= 49152);
}

#[tokio::test]
async fn test_recv_eof() {
    let (client, server) = duplex(1024);
    drop(server); // Close connection immediately

    let (reader, writer) = tokio::io::split(client);
    let reader = MediumReader(Arc::new(AsyncMutex::new(Box::new(reader))));
    let writer = MediumWriter(Arc::new(AsyncMutex::new(Box::new(writer))));
    let stream_io = StreamPacketIO::new(reader, writer);

    let mut buf = [0u8; 1024];
    let (len, _) = stream_io.recv_from(&mut buf).await.unwrap();
    assert_eq!(len, 0);
}
