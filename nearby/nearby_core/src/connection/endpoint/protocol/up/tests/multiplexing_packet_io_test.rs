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

use crate::connection::endpoint::protocol::up::multiplexing_packet_io::MultiplexingPacketIO;
use crate::medium::{ConnectionMedium, MediumReader, MediumWriter, PhysicalSocket};
use async_trait::async_trait;
use http3::{PacketReceiver, PacketSender};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::sync::Mutex as AsyncMutex;

struct FakeSocket {
    reader: MediumReader,
    writer: MediumWriter,
}

#[async_trait]
impl PhysicalSocket for FakeSocket {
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

#[tokio::test]
async fn test_multiplex_receive() {
    let (socket_tx, socket_rx) = mpsc::channel(1);
    let multiplex_io = MultiplexingPacketIO::new(socket_rx);

    let (client, mut server) = duplex(1024);
    let (reader, writer) = tokio::io::split(client);
    let fake_socket = FakeSocket {
        reader: MediumReader(Arc::new(AsyncMutex::new(Box::new(reader)))),
        writer: MediumWriter(Arc::new(AsyncMutex::new(Box::new(writer)))),
    };
    socket_tx.send(Box::new(fake_socket)).await.expect("send socket");

    // Write framed data from the "peer"
    let payload = b"hello multiplex";
    let len_bytes = (payload.len() as u32).to_be_bytes();
    server.write_all(&len_bytes).await.expect("write len");
    server.write_all(payload).await.expect("write payload");

    let mut buf = [0u8; 1024];
    let (len, addr) = multiplex_io.recv_from(&mut buf).await.expect("recv_from");
    assert_eq!(len, payload.len());
    assert_eq!(Some(payload.as_slice()), buf.get(..len));
    assert_eq!(addr.ip(), IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
    assert!(addr.port() >= 49152);
}

#[tokio::test]
async fn test_multiplex_send() {
    let (socket_tx, socket_rx) = mpsc::channel(1);
    let multiplex_io = MultiplexingPacketIO::new(socket_rx);

    let (client, mut server) = duplex(1024);
    let (reader, writer) = tokio::io::split(client);
    let fake_socket = FakeSocket {
        reader: MediumReader(Arc::new(AsyncMutex::new(Box::new(reader)))),
        writer: MediumWriter(Arc::new(AsyncMutex::new(Box::new(writer)))),
    };
    socket_tx.send(Box::new(fake_socket)).await.expect("send socket");

    // Send dummy data to establish address mapping (receive first)
    let init_payload = b"init";
    let len_bytes = (init_payload.len() as u32).to_be_bytes();
    server.write_all(&len_bytes).await.expect("write len");
    server.write_all(init_payload).await.expect("write payload");

    let mut buf = [0u8; 1024];
    let (_, addr) = multiplex_io.recv_from(&mut buf).await.expect("recv_from");

    // Now send back to that address
    let response_payload = b"response";
    let len = multiplex_io.send_to(response_payload, addr).await.expect("send_to");
    assert_eq!(len, response_payload.len());

    // Verify "peer" received framed data
    let mut len_bytes = [0u8; 4];
    let _ = server.read_exact(&mut len_bytes).await.expect("read len");
    assert_eq!(u32::from_be_bytes(len_bytes), response_payload.len() as u32);

    let mut received_payload = vec![0u8; response_payload.len()];
    let _ = server.read_exact(&mut received_payload).await.expect("read payload");
    assert_eq!(&received_payload, response_payload);
}
