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

#![allow(clippy::unwrap_used)]
#![allow(clippy::panic)]
#![allow(unused_imports, dead_code, unused_macros)]

use crate::{
    BodyReader, Content, Headers, Http3ConnectionEvent, Http3Error, HttpRequest, HttpResponse,
    Method, PacketReceiver, PacketSender, ProgressReader,
};
use async_trait::async_trait;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, Mutex};
use tokio::time::{timeout, Duration};

pub(crate) struct MockPacketSender {
    /// Map of peer address to the channel sender that transmits packets to that peer.
    pub(crate) peers: HashMap<SocketAddr, mpsc::Sender<(Vec<u8>, SocketAddr)>>,
    /// The address of the sender itself, included in the packet data sent to peers.
    pub(crate) source_addr: SocketAddr,
}

#[async_trait]
impl PacketSender for MockPacketSender {
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> std::io::Result<usize> {
        if let Some(tx) = self.peers.get(&target) {
            tx.send((buf.to_vec(), self.source_addr)).await.unwrap();
            Ok(buf.len())
        } else {
            log::error!("MockPacketSender: No route to {target}");
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "No route"))
        }
    }
}

pub(crate) struct MockPacketReceiver {
    /// Channel receiver for incoming packets.
    rx: Mutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
}

#[async_trait]
impl PacketReceiver for MockPacketReceiver {
    async fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, SocketAddr)> {
        let mut rx = self.rx.lock().await;
        if let Some((data, addr)) = rx.recv().await {
            let len = std::cmp::min(buf.len(), data.len());
            if let (Some(target), Some(source)) = (buf.get_mut(..len), data.get(..len)) {
                target.copy_from_slice(source);
            }
            Ok((len, addr))
        } else {
            // Emulate pending forever if channel closed,
            // similar to a socket waiting for data.
            std::future::pending().await
        }
    }
}

pub(crate) struct TestClientV1 {
    inner: Box<dyn crate::v1::Http3Client>,
    pub(crate) addr: SocketAddr,
}

impl std::ops::Deref for TestClientV1 {
    type Target = dyn crate::v1::Http3Client;

    fn deref(&self) -> &Self::Target {
        &*self.inner
    }
}

impl std::ops::DerefMut for TestClientV1 {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.inner
    }
}

pub(crate) struct TestServerV1 {
    pub(crate) inner: Box<dyn crate::v1::Http3Server>,
    pub(crate) addr: SocketAddr,
}

impl std::ops::Deref for TestServerV1 {
    type Target = dyn crate::v1::Http3Server;

    fn deref(&self) -> &Self::Target {
        &*self.inner
    }
}

impl std::ops::DerefMut for TestServerV1 {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.inner
    }
}

pub(crate) fn setup_server_and_client_v1() -> (TestServerV1, TestClientV1) {
    setup_server_and_client_with_auth_v1(
        crate::AuthMode::Unauthenticated,
        crate::AuthMode::Unauthenticated,
    )
}

pub(crate) fn setup_server_and_client_with_auth_v1(
    server_auth: crate::AuthMode,
    client_auth: crate::AuthMode,
) -> (TestServerV1, TestClientV1) {
    let client_addr: SocketAddr = "127.0.0.1:2345".parse().unwrap();
    let server_addr: SocketAddr = "127.0.0.1:6789".parse().unwrap();

    let (client_tx, server_rx) = mpsc::channel(100);
    let (server_tx, client_rx) = mpsc::channel(100);

    let client_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, client_tx)]),
        source_addr: client_addr,
    });
    let client_receiver = Box::new(MockPacketReceiver { rx: Mutex::new(client_rx) });

    let server_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(client_addr, server_tx)]),
        source_addr: server_addr,
    });
    let server_receiver = Box::new(MockPacketReceiver { rx: Mutex::new(server_rx) });

    let server = crate::v1::new_server_with_packet_io(
        server_sender,
        server_receiver,
        server_addr,
        server_auth,
    )
    .unwrap();
    let client = crate::v1::new_client_with_packet_io(
        client_sender,
        client_receiver,
        client_addr,
        server_addr,
        client_auth,
    )
    .unwrap();

    (
        TestServerV1 { inner: server, addr: server_addr },
        TestClientV1 { inner: client, addr: client_addr },
    )
}

pub(crate) fn setup_server_and_two_clients_v1() -> (TestServerV1, TestClientV1, TestClientV1) {
    let client1_addr: SocketAddr = "127.0.0.1:10009".parse().unwrap();
    let client2_addr: SocketAddr = "127.0.0.1:10010".parse().unwrap();
    let server_addr: SocketAddr = "127.0.0.1:10011".parse().unwrap();

    let (clients_to_server_tx, server_rx) = mpsc::channel(100);
    let (server_to_client1_tx, client1_rx) = mpsc::channel(100);
    let (server_to_client2_tx, client2_rx) = mpsc::channel(100);

    let server_sender = Box::new(MockPacketSender {
        peers: HashMap::from([
            (client1_addr, server_to_client1_tx),
            (client2_addr, server_to_client2_tx),
        ]),
        source_addr: server_addr,
    });
    let server_receiver = Box::new(MockPacketReceiver { rx: Mutex::new(server_rx) });

    let client1_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, clients_to_server_tx.clone())]),
        source_addr: client1_addr,
    });
    let client1_receiver = Box::new(MockPacketReceiver { rx: Mutex::new(client1_rx) });

    let client2_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, clients_to_server_tx.clone())]),
        source_addr: client2_addr,
    });
    let client2_receiver = Box::new(MockPacketReceiver { rx: Mutex::new(client2_rx) });

    let server = crate::v1::new_server_with_packet_io(
        server_sender,
        server_receiver,
        server_addr,
        crate::AuthMode::Unauthenticated,
    )
    .unwrap();
    let client1 = crate::v1::new_client_with_packet_io(
        client1_sender,
        client1_receiver,
        client1_addr,
        server_addr,
        crate::AuthMode::Unauthenticated,
    )
    .unwrap();
    let client2 = crate::v1::new_client_with_packet_io(
        client2_sender,
        client2_receiver,
        client2_addr,
        server_addr,
        crate::AuthMode::Unauthenticated,
    )
    .unwrap();

    (
        TestServerV1 { inner: server, addr: server_addr },
        TestClientV1 { inner: client1, addr: client1_addr },
        TestClientV1 { inner: client2, addr: client2_addr },
    )
}

pub(crate) struct TestClientV2 {
    inner: Box<dyn crate::v2::Http3Client>,
    pub(crate) addr: SocketAddr,
}

impl std::ops::Deref for TestClientV2 {
    type Target = dyn crate::v2::Http3Client;

    fn deref(&self) -> &Self::Target {
        &*self.inner
    }
}

impl std::ops::DerefMut for TestClientV2 {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.inner
    }
}

pub(crate) struct TestServerV2 {
    pub(crate) inner: Box<dyn crate::v2::Http3Server>,
    pub(crate) addr: SocketAddr,
}

impl std::ops::Deref for TestServerV2 {
    type Target = dyn crate::v2::Http3Server;

    fn deref(&self) -> &Self::Target {
        &*self.inner
    }
}

impl std::ops::DerefMut for TestServerV2 {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.inner
    }
}

pub(crate) fn setup_server_and_client_v2() -> (TestServerV2, TestClientV2) {
    setup_server_and_client_with_auth_v2(
        crate::AuthMode::Unauthenticated,
        crate::AuthMode::Unauthenticated,
    )
}

pub(crate) fn setup_server_and_client_with_auth_v2(
    server_auth: crate::AuthMode,
    client_auth: crate::AuthMode,
) -> (TestServerV2, TestClientV2) {
    let client_addr: SocketAddr = "127.0.0.1:2345".parse().unwrap();
    let server_addr: SocketAddr = "127.0.0.1:6789".parse().unwrap();

    let (client_tx, server_rx) = mpsc::channel(100);
    let (server_tx, client_rx) = mpsc::channel(100);

    let client_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, client_tx)]),
        source_addr: client_addr,
    });
    let client_receiver = Box::new(MockPacketReceiver { rx: Mutex::new(client_rx) });

    let server_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(client_addr, server_tx)]),
        source_addr: server_addr,
    });
    let server_receiver = Box::new(MockPacketReceiver { rx: Mutex::new(server_rx) });

    let server = crate::v2::new_server_with_packet_io(
        server_sender,
        server_receiver,
        server_addr,
        server_auth,
    )
    .unwrap();
    let client = crate::v2::new_client_with_packet_io(
        client_sender,
        client_receiver,
        client_addr,
        server_addr,
        client_auth,
    )
    .unwrap();

    (
        TestServerV2 { inner: server, addr: server_addr },
        TestClientV2 { inner: client, addr: client_addr },
    )
}

pub(crate) fn setup_server_and_two_clients_v2() -> (TestServerV2, TestClientV2, TestClientV2) {
    let client1_addr: SocketAddr = "127.0.0.1:10009".parse().unwrap();
    let client2_addr: SocketAddr = "127.0.0.1:10010".parse().unwrap();
    let server_addr: SocketAddr = "127.0.0.1:10011".parse().unwrap();

    let (clients_to_server_tx, server_rx) = mpsc::channel(100);
    let (server_to_client1_tx, client1_rx) = mpsc::channel(100);
    let (server_to_client2_tx, client2_rx) = mpsc::channel(100);

    let server_sender = Box::new(MockPacketSender {
        peers: HashMap::from([
            (client1_addr, server_to_client1_tx),
            (client2_addr, server_to_client2_tx),
        ]),
        source_addr: server_addr,
    });
    let server_receiver = Box::new(MockPacketReceiver { rx: Mutex::new(server_rx) });

    let client1_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, clients_to_server_tx.clone())]),
        source_addr: client1_addr,
    });
    let client1_receiver = Box::new(MockPacketReceiver { rx: Mutex::new(client1_rx) });

    let client2_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, clients_to_server_tx.clone())]),
        source_addr: client2_addr,
    });
    let client2_receiver = Box::new(MockPacketReceiver { rx: Mutex::new(client2_rx) });

    let server = crate::v2::new_server_with_packet_io(
        server_sender,
        server_receiver,
        server_addr,
        crate::AuthMode::Unauthenticated,
    )
    .unwrap();
    let client1 = crate::v2::new_client_with_packet_io(
        client1_sender,
        client1_receiver,
        client1_addr,
        server_addr,
        crate::AuthMode::Unauthenticated,
    )
    .unwrap();
    let client2 = crate::v2::new_client_with_packet_io(
        client2_sender,
        client2_receiver,
        client2_addr,
        server_addr,
        crate::AuthMode::Unauthenticated,
    )
    .unwrap();

    (
        TestServerV2 { inner: server, addr: server_addr },
        TestClientV2 { inner: client1, addr: client1_addr },
        TestClientV2 { inner: client2, addr: client2_addr },
    )
}
