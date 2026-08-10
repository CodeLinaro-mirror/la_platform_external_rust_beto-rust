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

use super::utils::{MAX_BLE_DATAGRAM_SIZE, MAX_PAYLOAD_SIZE};
use crate::medium::{MediumReader, MediumWriter};
use async_trait::async_trait;
use http3::{PacketReceiver, PacketSender};
use log::{error, info};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio::task::JoinHandle;

/// A PacketSender implementation that wraps a stream-based writer (`MediumWriter`) with length-prefixed framing.
///
/// This is used for http3 over BLE. Datagrams with a payload larger than 1200 bytes are silently
/// dropped and never sent over the BLE link. This ensures QUIC PMTU probes never consume BLE
/// bandwidth.
pub(in crate::session) struct StreamPacketSender {
    writer: MediumWriter,
    peer_addr: SocketAddr,
}

impl StreamPacketSender {
    pub(in crate::session) fn peer_addr(&self) -> SocketAddr {
        self.peer_addr
    }
}

#[async_trait]
impl PacketSender for StreamPacketSender {
    async fn send_to(&self, buf: &[u8], _target: SocketAddr) -> std::io::Result<usize> {
        if buf.len() > MAX_BLE_DATAGRAM_SIZE {
            info!(
                "StreamPacketIO: Silently dropping datagram of size {} (> {}) for {:?}",
                buf.len(),
                MAX_BLE_DATAGRAM_SIZE,
                self.peer_addr
            );
            return Ok(buf.len());
        }
        let mut writer_inner = self.writer.0.lock().await;
        let len = buf.len() as u32;
        writer_inner.write_u32(len).await?;
        writer_inner.write_all(buf).await?;
        writer_inner.flush().await?;
        Ok(buf.len())
    }
}

/// A PacketReceiver implementation that wraps a stream-based reader (`MediumReader`) with length-prefixed framing.
pub(in crate::session) struct StreamPacketReceiver {
    peer_addr: SocketAddr,
    incoming_rx: AsyncMutex<mpsc::Receiver<std::io::Result<Vec<u8>>>>,
    reader_handle: JoinHandle<()>,
}

impl StreamPacketReceiver {
    pub(in crate::session) fn peer_addr(&self) -> SocketAddr {
        self.peer_addr
    }
}

impl Drop for StreamPacketReceiver {
    fn drop(&mut self) {
        info!(
            "StreamPacketReceiver: aborting background reader task for peer {:?}",
            self.peer_addr
        );
        self.reader_handle.abort();
    }
}

#[async_trait]
impl PacketReceiver for StreamPacketReceiver {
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

pub(in crate::session) fn new(
    reader: MediumReader,
    writer: MediumWriter,
    peer_addr: SocketAddr,
) -> (StreamPacketSender, StreamPacketReceiver) {
    info!("stream_packet_io: New instance created for peer: {peer_addr:?}");
    let (incoming_tx, incoming_rx) = mpsc::channel(100);

    let reader_handle = tokio::spawn(async move {
        let mut reader_inner = reader.0.lock().await;
        loop {
            // Read length prefix (u32 BE)
            let len = match reader_inner.read_u32().await {
                Ok(len) => len as usize,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    info!(
                        "StreamPacketReceiver background reader: EOF received from {peer_addr:?}"
                    );
                    break;
                }
                Err(e) => {
                    error!("StreamPacketReceiver background reader: Error reading length prefix from {peer_addr:?}: {e}");
                    let _ = incoming_tx.send(Err(e)).await;
                    break;
                }
            };

            if len > MAX_PAYLOAD_SIZE {
                error!("StreamPacketReceiver background reader: Payload size {len} exceeds max {MAX_PAYLOAD_SIZE}");
                let _ = incoming_tx
                    .send(Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("Payload size {len} exceeds max {MAX_PAYLOAD_SIZE}"),
                    )))
                    .await;
                break;
            }

            // Read payload based on the length prefix
            let mut payload = vec![0u8; len];
            if let Err(e) = reader_inner.read_exact(&mut payload).await {
                error!("StreamPacketReceiver background reader: Error reading payload from {peer_addr:?}: {e}");
                let _ = incoming_tx.send(Err(e)).await;
                break;
            }

            if incoming_tx.send(Ok(payload)).await.is_err() {
                info!("StreamPacketReceiver background reader: Receiver dropped for {peer_addr:?}");
                break;
            }
        }
    });

    let sender = StreamPacketSender { writer, peer_addr };
    let receiver = StreamPacketReceiver {
        peer_addr,
        incoming_rx: AsyncMutex::new(incoming_rx),
        reader_handle,
    };
    (sender, receiver)
}
