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

use crate::medium::{MediumReader, MediumWriter};
use async_trait::async_trait;
use http3::{PacketReceiver, PacketSender};
use log::{error, info};
use rand::Rng;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Mutex as AsyncMutex};

/// A simple implementation of PacketSender and PacketReceiver that wraps a stream-based
/// connection (AsyncRead + AsyncWrite) and applies a simple length-prefixed framing.
///
/// Framing Format:
/// - Length (4 bytes): u32 BE
/// - Payload (Length bytes)
#[derive(Clone)]
pub(crate) struct StreamPacketIO {
    writer: MediumWriter,
    /// The virtual address assigned to the peer. Since L2CAP/TCP are point-to-point,
    /// we assign a local virtual IP/Port to represent the remote peer for the
    /// Http3 layer which expects UDP-like addressing.
    peer_addr: SocketAddr,
    incoming_rx: Arc<AsyncMutex<mpsc::Receiver<std::io::Result<Vec<u8>>>>>,
}

impl StreamPacketIO {
    #[allow(clippy::unwrap_used)]
    pub(crate) fn new(reader: MediumReader, writer: MediumWriter) -> Self {
        // Use a random port in the ephemeral range (49152-65535) for the peer.
        // This helps distinguish different connections in logs and traces,
        // and avoids collisions if the upper layer manages multiple such connections.
        let port = rand::thread_rng().gen_range(49152..=65535);
        let peer_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), port);
        info!("StreamPacketIO: New instance created for peer: {peer_addr:?}");

        let (incoming_tx, incoming_rx) = mpsc::channel(100);

        // Spawn a background task to read from the stream to prevent state loss if recv_from is cancelled.
        drop(tokio::spawn(async move {
            let mut reader_inner = reader.0.lock().await;
            loop {
                // Read length prefix (u32 BE)
                let len = match reader_inner.read_u32().await {
                    Ok(len) => len as usize,
                    Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                        info!("StreamPacketIO background reader: EOF received from {peer_addr:?}");
                        break;
                    }
                    Err(e) => {
                        error!("StreamPacketIO background reader: Error reading length prefix from {peer_addr:?}: {e}");
                        let _ = incoming_tx.send(Err(e)).await;
                        break;
                    }
                };

                // Read payload based on the length prefix
                let mut payload = vec![0u8; len];
                if let Err(e) = reader_inner.read_exact(&mut payload).await {
                    error!("StreamPacketIO background reader: Error reading payload from {peer_addr:?}: {e}");
                    let _ = incoming_tx.send(Err(e)).await;
                    break;
                }

                if incoming_tx.send(Ok(payload)).await.is_err() {
                    info!("StreamPacketIO background reader: Receiver dropped for {peer_addr:?}");
                    break;
                }
            }
        }));

        Self { writer, peer_addr, incoming_rx: Arc::new(AsyncMutex::new(incoming_rx)) }
    }

    pub(crate) fn peer_addr(&self) -> SocketAddr {
        self.peer_addr
    }
}

#[async_trait]
impl PacketSender for StreamPacketIO {
    async fn send_to(&self, buf: &[u8], _target: SocketAddr) -> std::io::Result<usize> {
        let mut writer_inner = self.writer.0.lock().await;
        let len = buf.len() as u32;
        // Write the length prefix (u32 BE) followed by the payload.
        writer_inner.write_u32(len).await?;
        writer_inner.write_all(buf).await?;
        writer_inner.flush().await?;
        Ok(buf.len())
    }
}

#[async_trait]
impl PacketReceiver for StreamPacketIO {
    async fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, SocketAddr)> {
        let mut rx = self.incoming_rx.lock().await;
        match rx.recv().await {
            Some(Ok(payload)) => {
                if payload.len() > buf.len() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("Packet too large: {} > {}", payload.len(), buf.len()),
                    ));
                }
                if let Some(dest) = buf.get_mut(..payload.len()) {
                    dest.copy_from_slice(&payload);
                    Ok((payload.len(), self.peer_addr))
                } else {
                    Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Buffer too small"))
                }
            }
            Some(Err(e)) => Err(e),
            None => {
                // Channel closed means EOF or background task terminated.
                Ok((0, self.peer_addr))
            }
        }
    }
}
