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
    AuthMode, BodyReader, ClientAuthDelegate, Content, Headers, Http3Error, HttpRequest,
    HttpResponse, Method, PacketReceiver, PacketSender, ProgressReader, ServerAuthDelegate,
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

pub(crate) fn init_logger() {
    let _ = env_logger::builder().is_test(true).try_init();
}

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
            match tx.send((buf.to_vec(), self.source_addr)).await {
                Ok(_) => Ok(buf.len()),
                Err(_) => {
                    Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "Peer closed"))
                }
            }
        } else {
            log::error!("MockPacketSender: No route to {target}");
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "No route"))
        }
    }
}

pub(crate) struct MockPacketReceiver {
    /// Channel receiver for incoming packets.
    pub(crate) rx: Mutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
}

impl MockPacketReceiver {
    pub(crate) fn new(rx: mpsc::Receiver<(Vec<u8>, SocketAddr)>) -> Self {
        Self { rx: Mutex::new(rx) }
    }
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

#[derive(Clone)]
pub(crate) struct DropNotifier {
    dropped: Arc<std::sync::atomic::AtomicBool>,
}

impl DropNotifier {
    pub(crate) fn new() -> (Self, Arc<std::sync::atomic::AtomicBool>) {
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        (Self { dropped: flag.clone() }, flag)
    }

    pub(crate) fn is_dropped(&self) -> bool {
        self.dropped.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for DropNotifier {
    fn drop(&mut self) {
        self.dropped.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

pub(crate) struct TrackedPacketSender {
    pub(crate) inner: MockPacketSender,
    pub(crate) _drop_notifier: DropNotifier,
}

#[async_trait]
impl PacketSender for TrackedPacketSender {
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> std::io::Result<usize> {
        self.inner.send_to(buf, target).await
    }
}

pub(crate) struct TrackedPacketReceiver {
    pub(crate) inner: MockPacketReceiver,
    pub(crate) _drop_notifier: DropNotifier,
}

#[async_trait]
impl PacketReceiver for TrackedPacketReceiver {
    async fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, SocketAddr)> {
        self.inner.recv_from(buf).await
    }
}

pub(crate) struct ControllableReceiver {
    rx: Mutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
    packet_count: std::sync::atomic::AtomicUsize,
    arrived_tx: mpsc::Sender<usize>,
    proceed_rx: Mutex<mpsc::Receiver<()>>,
}

impl ControllableReceiver {
    pub(crate) fn new(
        rx: mpsc::Receiver<(Vec<u8>, SocketAddr)>,
        arrived_tx: mpsc::Sender<usize>,
        proceed_rx: mpsc::Receiver<()>,
    ) -> Self {
        Self {
            rx: Mutex::new(rx),
            packet_count: std::sync::atomic::AtomicUsize::new(0),
            arrived_tx,
            proceed_rx: Mutex::new(proceed_rx),
        }
    }
}

#[async_trait]
impl PacketReceiver for ControllableReceiver {
    async fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, SocketAddr)> {
        let mut rx = self.rx.lock().await;
        if let Some((data, addr)) = rx.recv().await {
            let count = self.packet_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;

            // Notify test
            if self.arrived_tx.send(count).await.is_err() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "Test sender dropped",
                ));
            }

            // Wait for permission
            let mut proceed = self.proceed_rx.lock().await;
            if proceed.recv().await.is_none() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "Test receiver dropped",
                ));
            }

            let len = std::cmp::min(buf.len(), data.len());
            if let (Some(target), Some(source)) = (buf.get_mut(..len), data.get(..len)) {
                target.copy_from_slice(source);
            }
            Ok((len, addr))
        } else {
            std::future::pending().await
        }
    }
}

pub(crate) type PacketIoPair = (Box<dyn PacketSender>, Box<dyn PacketReceiver>);

pub(crate) fn create_mock_packet_io_pair(
    client_addr: SocketAddr,
    server_addr: SocketAddr,
) -> (PacketIoPair, PacketIoPair) {
    let (client_tx, server_rx) = mpsc::channel(100);
    let (server_tx, client_rx) = mpsc::channel(100);

    let client_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, client_tx)]),
        source_addr: client_addr,
    });
    let client_receiver = Box::new(MockPacketReceiver::new(client_rx));

    let server_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(client_addr, server_tx)]),
        source_addr: server_addr,
    });
    let server_receiver = Box::new(MockPacketReceiver::new(server_rx));

    ((client_sender, client_receiver), (server_sender, server_receiver))
}

pub(crate) struct TestHarnessBuilder {
    client_addr: SocketAddr,
    server_addr: SocketAddr,
    client_auth: AuthMode,
    server_auth: AuthMode,
    client_io: Option<PacketIoPair>,
    server_io: Option<PacketIoPair>,
}

impl Default for TestHarnessBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl TestHarnessBuilder {
    pub(crate) fn new() -> Self {
        Self {
            client_addr: "127.0.0.1:2345".parse().unwrap(),
            server_addr: "127.0.0.1:6789".parse().unwrap(),
            client_auth: AuthMode::Unauthenticated,
            server_auth: AuthMode::Unauthenticated,
            client_io: None,
            server_io: None,
        }
    }

    pub(crate) fn with_client_addr(mut self, addr: SocketAddr) -> Self {
        self.client_addr = addr;
        self
    }

    pub(crate) fn with_server_addr(mut self, addr: SocketAddr) -> Self {
        self.server_addr = addr;
        self
    }

    pub(crate) fn with_addrs(mut self, client: SocketAddr, server: SocketAddr) -> Self {
        self.client_addr = client;
        self.server_addr = server;
        self
    }

    pub(crate) fn with_client_auth(mut self, auth: AuthMode) -> Self {
        self.client_auth = auth;
        self
    }

    pub(crate) fn with_server_auth(mut self, auth: AuthMode) -> Self {
        self.server_auth = auth;
        self
    }

    pub(crate) fn with_auth(mut self, server: AuthMode, client: AuthMode) -> Self {
        self.server_auth = server;
        self.client_auth = client;
        self
    }

    pub(crate) fn with_client_io(
        mut self,
        sender: Box<dyn PacketSender>,
        receiver: Box<dyn PacketReceiver>,
    ) -> Self {
        self.client_io = Some((sender, receiver));
        self
    }

    pub(crate) fn with_server_io(
        mut self,
        sender: Box<dyn PacketSender>,
        receiver: Box<dyn PacketReceiver>,
    ) -> Self {
        self.server_io = Some((sender, receiver));
        self
    }

    pub(crate) fn build(self) -> (TestServerV2, TestClientV2) {
        init_logger();
        let (default_client_io, default_server_io) =
            create_mock_packet_io_pair(self.client_addr, self.server_addr);

        let (client_sender, client_receiver) = self.client_io.unwrap_or(default_client_io);
        let (server_sender, server_receiver) = self.server_io.unwrap_or(default_server_io);

        let server = crate::v2::new_server_with_packet_io(
            server_sender,
            server_receiver,
            self.server_addr,
            self.server_auth,
        )
        .unwrap();
        let client = crate::v2::new_client_with_packet_io(
            client_sender,
            client_receiver,
            self.client_addr,
            self.server_addr,
            self.client_auth,
        )
        .unwrap();

        (
            TestServerV2 { inner: server, addr: self.server_addr },
            TestClientV2 { inner: client, addr: self.client_addr },
        )
    }
}

pub(crate) fn setup_server_and_client_v2_with_controllable_receiver(
    arrived_tx: mpsc::Sender<usize>,
    proceed_rx: mpsc::Receiver<()>,
) -> (TestServerV2, TestClientV2) {
    let client_addr: SocketAddr = "127.0.0.1:2345".parse().unwrap();
    let server_addr: SocketAddr = "127.0.0.1:6789".parse().unwrap();

    let (client_tx, server_rx) = mpsc::channel(100);
    let (server_tx, client_rx) = mpsc::channel(100);

    let client_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, client_tx)]),
        source_addr: client_addr,
    });
    let client_receiver = Box::new(ControllableReceiver::new(client_rx, arrived_tx, proceed_rx));

    let server_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(client_addr, server_tx)]),
        source_addr: server_addr,
    });
    let server_receiver = Box::new(MockPacketReceiver::new(server_rx));

    TestHarnessBuilder::new()
        .with_client_io(client_sender, client_receiver)
        .with_server_io(server_sender, server_receiver)
        .build()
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

pub(crate) fn random_ipv6_addr() -> SocketAddr {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let mut octets: [u8; 16] = rng.gen();
    octets[0] = 0xfd; // ULA prefix
    let ip = std::net::Ipv6Addr::from(octets);
    let port = rng.gen_range(1024..=65535);
    SocketAddr::V6(std::net::SocketAddrV6::new(ip, port, 0, 0))
}

pub(crate) fn setup_server_and_client_v2() -> (TestServerV2, TestClientV2) {
    TestHarnessBuilder::new().build()
}

pub(crate) fn setup_server_and_client_with_addrs_v2(
    client_addr: SocketAddr,
    server_addr: SocketAddr,
) -> (TestServerV2, TestClientV2) {
    TestHarnessBuilder::new().with_addrs(client_addr, server_addr).build()
}

pub(crate) fn setup_server_and_client_with_auth_v2(
    server_auth: AuthMode,
    client_auth: AuthMode,
) -> (TestServerV2, TestClientV2) {
    TestHarnessBuilder::new().with_auth(server_auth, client_auth).build()
}

pub(crate) fn setup_tracked_server_and_tracked_client_with_addrs_v2(
    client_addr: SocketAddr,
    server_addr: SocketAddr,
) -> (
    TestServerV2,
    TestClientV2,
    Arc<std::sync::atomic::AtomicBool>,
    Arc<std::sync::atomic::AtomicBool>,
    Arc<std::sync::atomic::AtomicBool>,
    Arc<std::sync::atomic::AtomicBool>,
) {
    let (client_tx, server_rx) = mpsc::channel(100);
    let (server_tx, client_rx) = mpsc::channel(100);

    let (client_sender_notifier, client_sender_dropped) = DropNotifier::new();
    let (client_receiver_notifier, client_receiver_dropped) = DropNotifier::new();
    let (server_sender_notifier, server_sender_dropped) = DropNotifier::new();
    let (server_receiver_notifier, server_receiver_dropped) = DropNotifier::new();

    let client_sender = Box::new(TrackedPacketSender {
        inner: MockPacketSender {
            peers: HashMap::from([(server_addr, client_tx)]),
            source_addr: client_addr,
        },
        _drop_notifier: client_sender_notifier,
    });
    let client_receiver = Box::new(TrackedPacketReceiver {
        inner: MockPacketReceiver::new(client_rx),
        _drop_notifier: client_receiver_notifier,
    });

    let server_sender = Box::new(TrackedPacketSender {
        inner: MockPacketSender {
            peers: HashMap::from([(client_addr, server_tx)]),
            source_addr: server_addr,
        },
        _drop_notifier: server_sender_notifier,
    });
    let server_receiver = Box::new(TrackedPacketReceiver {
        inner: MockPacketReceiver::new(server_rx),
        _drop_notifier: server_receiver_notifier,
    });

    let (server, client) = TestHarnessBuilder::new()
        .with_addrs(client_addr, server_addr)
        .with_client_io(client_sender, client_receiver)
        .with_server_io(server_sender, server_receiver)
        .build();

    (
        server,
        client,
        client_sender_dropped,
        client_receiver_dropped,
        server_sender_dropped,
        server_receiver_dropped,
    )
}

pub(crate) fn setup_server_and_two_clients_v2() -> (TestServerV2, TestClientV2, TestClientV2) {
    init_logger();
    let client1_addr: SocketAddr = "127.0.0.1:10009".parse().unwrap();
    let client2_addr: SocketAddr = "127.0.0.1:10010".parse().unwrap();
    let server_addr: SocketAddr = "127.0.0.1:10011".parse().unwrap();
    setup_server_and_two_clients_with_addrs_v2(client1_addr, client2_addr, server_addr)
}

pub(crate) fn setup_server_and_two_clients_with_addrs_v2(
    client1_addr: SocketAddr,
    client2_addr: SocketAddr,
    server_addr: SocketAddr,
) -> (TestServerV2, TestClientV2, TestClientV2) {
    init_logger();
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
    let server_receiver = Box::new(MockPacketReceiver::new(server_rx));

    let client1_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, clients_to_server_tx.clone())]),
        source_addr: client1_addr,
    });
    let client1_receiver = Box::new(MockPacketReceiver::new(client1_rx));

    let client2_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, clients_to_server_tx.clone())]),
        source_addr: client2_addr,
    });
    let client2_receiver = Box::new(MockPacketReceiver::new(client2_rx));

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

pub(crate) struct NotifyingPacketSender {
    pub(crate) inner: MockPacketSender,
    pub(crate) notify_tx: mpsc::Sender<usize>,
}

#[async_trait]
impl PacketSender for NotifyingPacketSender {
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> std::io::Result<usize> {
        let len = self.inner.send_to(buf, target).await?;
        let _ = self.notify_tx.try_send(len);
        Ok(len)
    }
}

pub(crate) struct StallablePacketReceiver {
    pub(crate) inner: MockPacketReceiver,
    pub(crate) stalled: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait]
impl PacketReceiver for StallablePacketReceiver {
    async fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, SocketAddr)> {
        loop {
            if !self.stalled.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.inner.recv_from(buf).await
    }
}

pub(crate) fn setup_server_and_client_with_io_v2(
    server_sender: Box<dyn PacketSender>,
    server_receiver: Box<dyn PacketReceiver>,
    client_sender: Box<dyn PacketSender>,
    client_receiver: Box<dyn PacketReceiver>,
    server_auth: crate::AuthMode,
    client_auth: crate::AuthMode,
) -> (TestServerV2, TestClientV2) {
    TestHarnessBuilder::new()
        .with_server_io(server_sender, server_receiver)
        .with_client_io(client_sender, client_receiver)
        .with_auth(server_auth, client_auth)
        .build()
}
