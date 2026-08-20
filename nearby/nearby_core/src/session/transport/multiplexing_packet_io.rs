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

use super::utils::{generate_ula_socket_addr, MAX_BLE_DATAGRAM_SIZE, MAX_PAYLOAD_SIZE};
use crate::medium::{MediumWriter, PhysicalSocket};
use async_trait::async_trait;
use http3::{PacketReceiver, PacketSender};
use log::{error, info};
use rand::Rng;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio::task::JoinHandle;

pub(in crate::session) struct PeerConnectionState {
    writer: MediumWriter,
    reader_handle: Option<JoinHandle<()>>,
    socket: Option<Box<dyn PhysicalSocket>>,
}

/// A `PacketSender` implementation that adapts outgoing QUIC packets to multiple
/// stream-based physical sockets (e.g., L2CAP) using length-prefixed framing.
///
/// This is used for http3 over BLE. Datagrams with a payload larger than 1200 bytes are silently
/// dropped and never sent over the BLE link. This ensures QUIC PMTU probes never consume BLE
/// bandwidth.
///
/// Each target `SocketAddr` corresponds to a virtual address assigned during connection acceptance.
pub(in crate::session) struct MultiplexingPacketSender {
    connections: Arc<Mutex<HashMap<SocketAddr, PeerConnectionState>>>,
}

#[async_trait]
impl PacketSender for MultiplexingPacketSender {
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> std::io::Result<usize> {
        info!("MultiplexingPacketIO: Sending packet of size {} to {:?}", buf.len(), target);
        #[allow(clippy::expect_used)]
        let writer =
            self.connections.lock().expect("mutex poisoned").get(&target).map(|s| s.writer.clone());
        if let Some(writer) = writer {
            if buf.len() > MAX_BLE_DATAGRAM_SIZE {
                info!(
                    "MultiplexingPacketIO: Silently dropping datagram of size {} (> {}) for {:?}",
                    buf.len(),
                    MAX_BLE_DATAGRAM_SIZE,
                    target
                );
                return Ok(buf.len());
            }
            let len = buf.len() as u32;
            let mut writer_inner = writer.0.lock().await;
            writer_inner.write_u32(len).await?;
            writer_inner.write_all(buf).await?;
            writer_inner.flush().await?;
            return Ok(buf.len());
        }
        Err(std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "Peer not found"))
    }
}

/// A `PacketReceiver` implementation that demultiplexes incoming framed streams from multiple
/// peers into a single unified packet interface for the HTTP/3 server.
///
/// Features:
/// - Assigns a unique virtual `SocketAddr` (IPv6 ULA fd00::/8) to each incoming connection to prevent collisions.
/// - Spawns dedicated background listener and reader tasks with clean RAII cancellation on `Drop`.
pub(in crate::session) struct MultiplexingPacketReceiver {
    incoming_rx: AsyncMutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
    listener_handle: JoinHandle<()>,
    connections: Arc<Mutex<HashMap<SocketAddr, PeerConnectionState>>>,
}

impl Drop for MultiplexingPacketReceiver {
    fn drop(&mut self) {
        info!(
            "MultiplexingPacketReceiver: aborting listener and all active connection reader tasks"
        );
        self.listener_handle.abort();
        #[allow(clippy::expect_used)]
        let mut connections = self.connections.lock().expect("mutex poisoned");
        for (addr, state) in connections.drain() {
            info!("MultiplexingPacketReceiver: aborting reader task for peer {addr:?}");
            if let Some(handle) = state.reader_handle {
                handle.abort();
            }
        }
    }
}

#[async_trait]
impl PacketReceiver for MultiplexingPacketReceiver {
    async fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, SocketAddr)> {
        let mut rx = self.incoming_rx.lock().await;
        if let Some((data, addr)) = rx.recv().await {
            if data.len() > buf.len() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Packet too large",
                ));
            }
            if let Some(dest) = buf.get_mut(..data.len()) {
                dest.copy_from_slice(&data);
                Ok((data.len(), addr))
            } else {
                Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Buffer too small"))
            }
        } else {
            Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Packet channel closed"))
        }
    }
}

pub(in crate::session) struct MultiplexerHandle {
    connections: Arc<Mutex<HashMap<SocketAddr, PeerConnectionState>>>,
}

impl MultiplexerHandle {
    pub(in crate::session) fn take_socket(
        &self,
        addr: &SocketAddr,
    ) -> Option<Box<dyn PhysicalSocket>> {
        #[allow(clippy::expect_used)]
        if let Some(state) = self.connections.lock().expect("mutex poisoned").get_mut(addr) {
            state.socket.take()
        } else {
            None
        }
    }
}

/// Creates a new multiplexed packet I/O pair (`MultiplexingPacketSender`, `MultiplexingPacketReceiver`)
/// that listens for incoming physical sockets from `socket_rx`.
pub(in crate::session) fn new(
    mut socket_rx: mpsc::Receiver<Box<dyn PhysicalSocket>>,
) -> (MultiplexingPacketSender, MultiplexingPacketReceiver, MultiplexerHandle) {
    let connections = Arc::new(Mutex::new(HashMap::new()));
    let (incoming_tx, incoming_rx) = mpsc::channel(100);

    let connections_clone = connections.clone();

    let listener_handle = tokio::spawn(async move {
        while let Some(socket) = socket_rx.recv().await {
            let mut peer_addr;
            loop {
                peer_addr = generate_ula_socket_addr();
                #[allow(clippy::expect_used)]
                if !connections_clone.lock().expect("mutex poisoned").contains_key(&peer_addr) {
                    break;
                }
            }

            let reader = socket.reader();
            let writer = socket.writer();

            let state = PeerConnectionState { writer, reader_handle: None, socket: Some(socket) };

            #[allow(clippy::expect_used)]
            let _ = connections_clone.lock().expect("mutex poisoned").insert(peer_addr, state);

            #[allow(clippy::expect_used)]
            let total_connections = connections_clone.lock().expect("mutex poisoned").len();
            info!(
                "MultiplexingPacketIO: Registered connection for {peer_addr:?}. Total connections: {total_connections}"
            );

            let incoming_tx_clone = incoming_tx.clone();
            let connections_cleanup = connections_clone.clone();

            let handle = tokio::spawn(async move {
                info!("MultiplexingPacketIO: New connection accepted from: {peer_addr:?}");
                let mut reader_inner = reader.0.lock().await;
                loop {
                    info!(
                        "MultiplexingPacketIO reader: Waiting for length prefix from {peer_addr:?}"
                    );
                    let len = match reader_inner.read_u32().await {
                        Ok(len) => {
                            info!("MultiplexingPacketIO reader: Read length prefix {len} from {peer_addr:?}");
                            len as usize
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                            info!("MultiplexingPacketIO reader: EOF received from {peer_addr:?}");
                            break;
                        }
                        Err(e) => {
                            error!("MultiplexingPacketIO reader: Error reading length prefix from {peer_addr:?}: {e}");
                            break;
                        }
                    };

                    if len > MAX_PAYLOAD_SIZE {
                        error!("MultiplexingPacketIO reader: Payload size {len} exceeds max {MAX_PAYLOAD_SIZE} for {peer_addr:?}");
                        break;
                    }

                    let mut buf = vec![0u8; len];
                    if let Err(e) = reader_inner.read_exact(&mut buf).await {
                        error!("MultiplexingPacketIO reader: Error reading payload from {peer_addr:?}: {e}");
                        break;
                    }

                    if incoming_tx_clone.send((buf, peer_addr)).await.is_err() {
                        error!("MultiplexingPacketIO reader: Receiver closed, stopping reader for {peer_addr:?}");
                        break;
                    }
                }

                info!("MultiplexingPacketIO: Connection closed/cleaned up for {peer_addr:?}");
                #[allow(clippy::expect_used)]
                let _ = connections_cleanup.lock().expect("mutex poisoned").remove(&peer_addr);
            });

            #[allow(clippy::expect_used)]
            if let Some(state) =
                connections_clone.lock().expect("mutex poisoned").get_mut(&peer_addr)
            {
                state.reader_handle = Some(handle);
            }
        }
    });

    let sender = MultiplexingPacketSender { connections: connections.clone() };
    let receiver = MultiplexingPacketReceiver {
        incoming_rx: AsyncMutex::new(incoming_rx),
        listener_handle,
        connections: connections.clone(),
    };
    let handle = MultiplexerHandle { connections };
    (sender, receiver, handle)
}
