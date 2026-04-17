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

use crate::medium::{MediumWriter, PhysicalSocket};
use async_trait::async_trait;
use http3::{PacketReceiver, PacketSender};
use log::error;
use log::info;
use rand::Rng;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Mutex as AsyncMutex};

type IncomingRx = Arc<AsyncMutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>>>;

/// Adapts multiple stream-based connections (e.g., L2CAP, TCP) into a single
/// packet-based interface (`PacketSender` / `PacketReceiver`) suitable for the `Http3` server.
///
/// This struct:
/// 1. Accepts incoming `PhysicalSocket`s from a channel.
/// 2. Assigns a unique virtual `SocketAddr` (127.0.0.1:RandomPort) to each connection.
/// 3. Spawns background tasks to read from each socket, framing the stream data into packets (4-byte length prefix).
/// 4. Aggregates all incoming packets into a single mpsc channel for `PacketReceiver::recv_from`.
/// 5. Routes outgoing packets to the correct socket based on the destination `SocketAddr` in `PacketSender::send_to`.
#[derive(Clone)]
pub(crate) struct MultiplexingPacketIO {
    /// Maps virtual peer addresses to their corresponding write interfaces.
    writers: Arc<Mutex<HashMap<SocketAddr, MediumWriter>>>,
    /// A shared receiver for incoming packets from all connected peers.
    incoming_rx: IncomingRx,
}

impl MultiplexingPacketIO {
    /// Creates a new `MultiplexingPacketIO`.
    ///
    /// `socket_rx`: A channel that provides new incoming connections (e.g., from `ServerSocket::accept`).
    #[allow(clippy::unwrap_used)]
    pub(crate) fn new(mut socket_rx: mpsc::Receiver<Box<dyn PhysicalSocket>>) -> Self {
        let writers = Arc::new(Mutex::new(HashMap::new()));
        let (incoming_tx, incoming_rx) = mpsc::channel(100);

        let writers_clone = writers.clone();
        // Spawn a background task to handle new connections.
        drop(tokio::spawn(async move {
            while let Some(socket) = socket_rx.recv().await {
                // Assign a unique virtual address for this connection.
                // We use the ephemeral port range to minimize collision risk and align with client behavior.
                let mut peer_addr;
                loop {
                    let port = rand::thread_rng().gen_range(49152..=65535);
                    peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), port);
                    if !writers_clone.lock().unwrap().contains_key(&peer_addr) {
                        break;
                    }
                }

                // Initialize reader and writer from the socket.
                let reader = socket.reader();
                let writer = socket.writer();

                // Register the writer for this peer address.
                let _ = writers_clone.lock().unwrap().insert(peer_addr, writer);
                info!(
                    "MultiplexingPacketIO: Registered writer for {:?}. Total writers: {}",
                    peer_addr,
                    writers_clone.lock().unwrap().len()
                );

                // Spawn a dedicated reader task for this connection.
                let incoming_tx_clone = incoming_tx.clone();
                let writers_cleanup = writers_clone.clone();
                drop(tokio::spawn(async move {
                    info!("MultiplexingPacketIO: New connection accepted from: {peer_addr:?}");
                    let mut reader_inner = reader.0.lock().await;
                    while let Ok(len) = reader_inner.read_u32().await {
                        let len = len as usize;

                        // Read payload
                        let mut buf = vec![0u8; len];
                        if let Err(e) = reader_inner.read_exact(&mut buf).await {
                            error!(
                                "MultiplexingPacketIO: Error reading payload from {peer_addr:?}: {e}"
                            );
                            drop(socket);
                            break;
                        }

                        // Send the packet to the central receiver queue.
                        if incoming_tx_clone.send((buf, peer_addr)).await.is_err() {
                            error!(
                                "MultiplexingPacketIO: Receiver closed, stopping reader for {peer_addr:?}"
                            );
                            break; // Receiver closed
                        }
                    }

                    // Cleanup: Remove the writer when the connection closes.
                    info!("Connection closed: {peer_addr:?}");
                    let _ = writers_cleanup.lock().unwrap().remove(&peer_addr);
                }));
            }
        }));

        Self { writers, incoming_rx: Arc::new(AsyncMutex::new(incoming_rx)) }
    }
}

#[async_trait]
impl PacketSender for MultiplexingPacketIO {
    #[allow(clippy::unwrap_used)]
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> std::io::Result<usize> {
        let writer = self.writers.lock().unwrap().get(&target).cloned();
        // Look up the writer corresponding to the virtual target address.
        if let Some(writer) = writer {
            let len = buf.len() as u32;
            let mut writer_inner = writer.0.lock().await;
            // Send length prefix followed by payload.
            if writer_inner.write_u32(len).await.is_ok()
                && writer_inner.write_all(buf).await.is_ok()
                && writer_inner.flush().await.is_ok()
            {
                info!("MultiplexingPacketIO: Successfully sent packet to {target:?}");
                return Ok(buf.len());
            } else {
                // Write failed, likely connection dropped.
                return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Write failed"));
            }
        }
        Err(std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "Peer not found"))
    }
}

#[async_trait]
impl PacketReceiver for MultiplexingPacketIO {
    async fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, SocketAddr)> {
        let mut rx = self.incoming_rx.lock().await;
        // Receive the next available packet from any connected peer.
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
            // Channel closed, meaning the MultiplexingPacketIO is shutting down or dropped.
            Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Packet channel closed"))
        }
    }
}
