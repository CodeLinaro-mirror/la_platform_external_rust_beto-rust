// Copyright 2025 Google LLC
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
//

//! Provides a PhysicalSocket implementation for NFC.

#![allow(clippy::indexing_slicing)]

use crate::medium::nfc::NfcSession;
use crate::medium::{ConnectionMedium, MediumError, MediumReader, MediumWriter, PhysicalSocket};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex as AsyncMutex;

/// Configures how APDU payload data is framed over an NFC session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(unused)]
pub enum ApduFramingMode {
    /// Data is passed directly to the underlying session without any additional framing.
    Passthrough,
    /// Data is chunked into 240-byte segments with a command 0x03 prefix.
    SoftwareChunkingV1,
}

/// A wrapper around an `NfcSession` that applies APDU framing rules.
#[allow(unused)]
pub struct ApduFramedSession {
    inner: Box<dyn NfcSession>,
    mode: ApduFramingMode,
    pending_rx: Vec<u8>,
}

impl ApduFramedSession {
    #[allow(unused)]
    pub fn new(inner: Box<dyn NfcSession>, mode: ApduFramingMode) -> Self {
        Self { inner, mode, pending_rx: Vec::new() }
    }
}

#[async_trait]
impl NfcSession for ApduFramedSession {
    async fn read(&mut self) -> Result<Vec<u8>, MediumError> {
        match self.mode {
            ApduFramingMode::Passthrough => self.inner.read().await,
            ApduFramingMode::SoftwareChunkingV1 => {
                loop {
                    let packet = self.inner.read().await?;
                    if packet.is_empty() {
                        return Ok(Vec::new()); // EOF
                    }
                    if packet.first() == Some(&0x03) && packet.len() >= 2 {
                        let is_cont = packet.get(1) == Some(&0x01);
                        if let Some(slice) = packet.get(2..) {
                            self.pending_rx.extend_from_slice(slice);
                        }
                        if !is_cont {
                            return Ok(std::mem::take(&mut self.pending_rx));
                        }
                    } else {
                        // Pass non-0x03 commands through directly (e.g. for handshake protocols)
                        return Ok(packet);
                    }
                }
            }
        }
    }

    async fn write(&mut self, data: &[u8]) -> Result<(), MediumError> {
        match self.mode {
            ApduFramingMode::Passthrough => self.inner.write(data).await,
            ApduFramingMode::SoftwareChunkingV1 => {
                if data.is_empty() {
                    return self.inner.write(data).await;
                }
                let chunks: Vec<&[u8]> = data.chunks(240).collect();
                for (i, chunk) in chunks.iter().enumerate() {
                    let is_last = i == chunks.len() - 1;
                    let mut req = Vec::with_capacity(chunk.len() + 2);
                    req.push(0x03);
                    req.push(if is_last { 0x00 } else { 0x01 });
                    req.extend_from_slice(chunk);
                    self.inner.write(&req).await?;
                }
                Ok(())
            }
        }
    }
}

/// A `PhysicalSocket` implementation for NFC connections.
pub struct NfcSocketAdapter {
    reader: MediumReader,
    writer: MediumWriter,
    // Store the task handle so it gets cancelled if we drop?
    // Actually `tokio::task::JoinHandle` doesn't cancel on drop.
    // It's better to rely on duplex dropping which causes reads/writes to fail and exit the loop.
}

impl NfcSocketAdapter {
    pub fn new(mut session: Box<dyn NfcSession>) -> Self {
        // Create a duplex stream to bridge the async stream of NfcSession with AsyncRead/AsyncWrite
        let (local_io, mut session_io) = tokio::io::duplex(65536);

        // Spawn a task to ferry data between NfcSession and the duplex stream
        let _task = tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            loop {
                tokio::select! {
                    // Read from session, write to local_io
                    res = session.read() => {
                        match res {
                            Ok(data) => {
                                if data.is_empty() {
                                    break;
                                }
                                if session_io.write_all(&data).await.is_err() {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    // Read from local_io, write to session
                    res = session_io.read(&mut buf) => {
                        match res {
                            Ok(n) if n > 0 => {
                                if let Some(slice) = buf.get(..n) {
                                    if session.write(slice).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            _ => break, // Error or EOF
                        }
                    }
                }
            }
        });

        let (reader, writer) = tokio::io::split(local_io);

        Self {
            reader: MediumReader(Arc::new(AsyncMutex::new(Box::new(reader)))),
            writer: MediumWriter(Arc::new(AsyncMutex::new(Box::new(writer)))),
        }
    }
}

#[async_trait]
impl PhysicalSocket for NfcSocketAdapter {
    fn medium(&self) -> ConnectionMedium {
        ConnectionMedium::Nfc
    }

    fn reader(&self) -> MediumReader {
        self.reader.clone()
    }

    fn writer(&self) -> MediumWriter {
        self.writer.clone()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    struct FakeNfcSession {
        rx: mpsc::UnboundedReceiver<Vec<u8>>,
        tx: mpsc::UnboundedSender<Vec<u8>>,
    }

    #[async_trait]
    impl NfcSession for FakeNfcSession {
        async fn read(&mut self) -> Result<Vec<u8>, MediumError> {
            self.rx.recv().await.ok_or_else(|| MediumError::InternalError("Lost".into()))
        }
        async fn write(&mut self, data: &[u8]) -> Result<(), MediumError> {
            self.tx.send(data.to_vec()).map_err(|_| MediumError::InternalError("Lost".into()))
        }
    }

    #[tokio::test]
    async fn test_apdu_framed_session_passthrough() {
        let (tx1, rx1) = mpsc::unbounded_channel();
        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let fake = Box::new(FakeNfcSession { rx: rx1, tx: tx2 });
        let mut session = ApduFramedSession::new(fake, ApduFramingMode::Passthrough);

        tx1.send(vec![1, 2, 3]).unwrap();
        assert_eq!(session.read().await.unwrap(), vec![1, 2, 3]);

        session.write(&[4, 5, 6]).await.unwrap();
        assert_eq!(rx2.recv().await.unwrap(), vec![4, 5, 6]);
    }

    #[tokio::test]
    async fn test_apdu_framed_session_chunking() {
        let (tx1, rx1) = mpsc::unbounded_channel();
        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let fake = Box::new(FakeNfcSession { rx: rx1, tx: tx2 });
        let mut session = ApduFramedSession::new(fake, ApduFramingMode::SoftwareChunkingV1);

        // Test writing large payload
        let payload = vec![0xAA; 300];
        session.write(&payload).await.unwrap();

        let chunk1 = rx2.recv().await.unwrap();
        assert_eq!(chunk1.len(), 242);
        assert_eq!(chunk1[0], 0x03);
        assert_eq!(chunk1[1], 0x01); // continue

        let chunk2 = rx2.recv().await.unwrap();
        assert_eq!(chunk2.len(), 62);
        assert_eq!(chunk2[0], 0x03);
        assert_eq!(chunk2[1], 0x00); // end

        // Test reading large payload
        tx1.send(chunk1).unwrap();
        tx1.send(chunk2).unwrap();

        let received = session.read().await.unwrap();
        assert_eq!(received, payload);
    }
}
