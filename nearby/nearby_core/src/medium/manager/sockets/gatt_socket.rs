// Copyright 2025 Google LLC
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

use crate::medium::{ConnectionMedium, MediumError, MediumReader, MediumWriter, PhysicalSocket};
use async_trait::async_trait;
use ble::api::uuids::BleUuid;
use ble::api::{GattCharacteristic, GattClient, GattClientEvent, GattServerEvent, GattWriteType};
use log::{error, info, warn};
use std::{
    collections::VecDeque,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    sync::{mpsc, Mutex as AsyncMutex},
    task::JoinHandle,
};

// UUID Constants (Big-Endian / Network Byte Order)

/// Unified Protocol 16-bit UUID 0xFC3E expanded to 128-bit
/// String: 0000fc3e-0000-1000-8000-00805f9b34fb
pub const UP_SERVICE_UUID: BleUuid = BleUuid::Uuid128([
    0x00, 0x00, 0xFC, 0x3E, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0x80, 0x5F, 0x9B, 0x34, 0xFB,
]);

/// Downstream Characteristic (UCD): Client -> Server (TX from Client perspective)
/// String: 8bf52767-5625-43ca-a678-70883a366866
pub const UP_CLIENT_TX_UUID: BleUuid = BleUuid::Uuid128([
    0x8B, 0xF5, 0x27, 0x67, 0x56, 0x25, 0x43, 0xCA, 0xA6, 0x78, 0x70, 0x88, 0x3A, 0x36, 0x68, 0x66,
]);

/// Upstream Characteristic (UCU): Server -> Client (RX from Client perspective)
/// String: ab3720c8-7fc0-41f8-aa2a-9a45c2c01a4b
pub const UP_CLIENT_RX_UUID: BleUuid = BleUuid::Uuid128([
    0xAB, 0x37, 0x20, 0xC8, 0x7F, 0xC0, 0x41, 0xF8, 0xAA, 0x2A, 0x9A, 0x45, 0xC2, 0xC0, 0x1A, 0x4B,
]);

/// Default GATT write type to use for writing characteristics and notifying characteristics.
pub const DEFAULT_GATT_WRITE_TYPE: GattWriteType = GattWriteType::WithoutResponse;

// ATT_MTU is the maximum size of a packet, including the attribute protocol overhead.
// The overhead is 3 bytes (1 byte for opcode, 2 bytes for attribute handle).
const GATT_PROTOCOL_OVERHEAD: usize = 3;

// The maximum size of a characteristic write is 512 bytes.
const MAX_CHARACTERISTIC_WRITE_SIZE: usize = 512;

/// Shared connection state that handles the actual data movement.
/// This allows Client and Server sockets to share the same Reader/Writer logic.
struct GattConnection {
    read_tx: mpsc::UnboundedSender<Vec<u8>>,
    reader: MediumReader,
    writer: MediumWriter,
}

impl GattConnection {
    fn new() -> (Self, mpsc::UnboundedReceiver<Vec<u8>>) {
        let (read_tx, read_rx) = mpsc::unbounded_channel();
        let (write_tx, write_rx) = mpsc::unbounded_channel();
        let reader = MediumReader(Arc::new(AsyncMutex::new(Box::new(GattSocketReader {
            rx: Some(read_rx),
            unprocessed_chunk: VecDeque::new(),
            error: None,
        }))));
        let writer = MediumWriter(Arc::new(AsyncMutex::new(Box::new(GattSocketWriter {
            write_tx: write_tx.clone(),
            buffer: Vec::new(),
        }))));
        (Self { read_tx, reader, writer }, write_rx)
    }
}

impl PhysicalSocket for GattConnection {
    fn medium(&self) -> ConnectionMedium {
        ConnectionMedium::BleGatt
    }

    fn reader(&self) -> MediumReader {
        self.reader.clone()
    }

    fn writer(&self) -> MediumWriter {
        self.writer.clone()
    }
}

struct GattSocketReader {
    rx: Option<mpsc::UnboundedReceiver<Vec<u8>>>,
    unprocessed_chunk: VecDeque<u8>,
    error: Option<std::io::Error>,
}

impl AsyncRead for GattSocketReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some(ref error) = self.error {
            return Poll::Ready(Err(std::io::Error::new(error.kind(), error.to_string())));
        }

        // 1. Return leftovers from previous reads
        if !self.unprocessed_chunk.is_empty() {
            let n = std::cmp::min(self.unprocessed_chunk.len(), buf.remaining());
            let chunk: Vec<u8> = self.unprocessed_chunk.drain(..n).collect();
            buf.put_slice(&chunk);
            return Poll::Ready(Ok(()));
        }

        let Some(ref mut rx) = self.rx else {
            return Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "GattSocketReader: No receiver",
            )));
        };

        // 2. Poll the data channel (Tokio handles the waker/signal internally)
        match rx.poll_recv(cx) {
            Poll::Ready(Some(data)) => {
                let n = std::cmp::min(data.len(), buf.remaining());
                info!(
                    "GattSocketReader: Received data len: {}, writing to buffer len: {}",
                    data.len(),
                    n
                );
                if let Some(slice) = data.get(..n) {
                    buf.put_slice(slice);
                } else {
                    // This case should not happen given the min() check above
                    error!("GattSocketReader: Data slice out of bounds");
                }
                if data.len() > n {
                    if let Some(slice) = data.get(n..) {
                        self.unprocessed_chunk.extend(slice);
                    } else {
                        // This case should not happen given the data.len() > n check
                        error!("GattSocketReader: Remainder slice out of bounds");
                    }
                }
                Poll::Ready(Ok(()))
            }
            Poll::Ready(None) => {
                warn!("GattSocketReader: Read channel closed");
                Poll::Ready(Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Closed")))
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

struct GattSocketWriter {
    write_tx: mpsc::UnboundedSender<Vec<u8>>,
    buffer: Vec<u8>,
}

impl GattSocketWriter {
    fn flush_buffer(this: Pin<&mut Self>) -> std::io::Result<()> {
        let self_mut = this.get_mut();
        if self_mut.buffer.is_empty() {
            return Ok(());
        }

        info!("GattSocketWriter: Flushing buffer, len: {}", self_mut.buffer.len());
        let buffer = std::mem::take(&mut self_mut.buffer);

        match self_mut.write_tx.send(buffer) {
            Ok(_) => Ok(()),
            Err(e) => {
                error!("GattSocketWriter: Failed to send to write channel: {e:?}");
                Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Write channel error"))
            }
        }
    }
}

impl AsyncWrite for GattSocketWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        info!("GattSocketWriter: Buffering data for write, len: {}", buf.len());
        self.buffer.extend_from_slice(buf);
        Poll::<std::io::Result<usize>>::Ready(Ok(buf.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        info!("GattSocketWriter: poll_flush called");
        match Self::flush_buffer(self) {
            Ok(_) => Poll::Ready(Ok(())),
            Err(e) => Poll::Ready(Err(e)),
        }
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        info!("GattSocketWriter: poll_shutdown called");
        match Self::flush_buffer(self.as_mut()) {
            Ok(_) => Poll::Ready(Ok(())),
            Err(e) => Poll::Ready(Err(e)),
        }
        // mpsc channel is closed when the sender is dropped
    }
}

pub struct GattClientSocket {
    _client: Arc<dyn GattClient>,
    rx_char: GattCharacteristic,
    connection: Arc<GattConnection>,
    mtu: Arc<AsyncMutex<usize>>,
    _tasks: Vec<JoinHandle<()>>,
    event_task: Arc<std::sync::Mutex<Option<JoinHandle<()>>>>,
}

impl GattClientSocket {
    pub fn new(client: Arc<dyn GattClient>) -> Result<Self, MediumError> {
        let service = client
            .get_service(UP_SERVICE_UUID)
            .map_err(|e| MediumError::ConnectionFailed(format!("{e:?}")))?;
        let tx_char = service
            .get_characteristic(UP_CLIENT_TX_UUID)
            .ok_or(MediumError::ConnectionFailed("No TX".into()))?;
        let rx_char = service
            .get_characteristic(UP_CLIENT_RX_UUID)
            .ok_or(MediumError::ConnectionFailed("No RX".into()))?;

        let (connection, mut write_rx) = GattConnection::new();
        let connection = Arc::new(connection);
        let mtu = Arc::new(AsyncMutex::new(23));

        // Shared Write Loop
        let client_c = client.clone();
        let mtu_c = mtu.clone();
        let tx_c = tx_char.clone();
        let write_task = tokio::spawn(async move {
            while let Some(data) = write_rx.recv().await {
                let current_mtu: usize = *mtu_c.lock().await;
                let max_chunk_size = std::cmp::min(
                    current_mtu.saturating_sub(GATT_PROTOCOL_OVERHEAD),
                    MAX_CHARACTERISTIC_WRITE_SIZE,
                );
                for chunk in data.chunks(max_chunk_size) {
                    let _ =
                        client_c.write_characteristic(&tx_c, chunk, DEFAULT_GATT_WRITE_TYPE).await;
                }
            }
        });

        let client_c2 = client.clone();
        let rx_c2 = rx_char.clone();
        let sub_task = tokio::spawn(async move {
            let _ = client_c2.set_characteristic_notification(&rx_c2, true).await;
        });

        Ok(Self {
            _client: client,
            rx_char: rx_char.clone(),
            connection,
            mtu,
            _tasks: vec![write_task, sub_task],
            event_task: Arc::new(std::sync::Mutex::new(None)),
        })
    }

    pub async fn handle_gatt_client_event(&self, event: GattClientEvent) {
        match event {
            GattClientEvent::Notification { uuid, data, .. } if uuid == self.rx_char.uuid => {
                let _ = self.connection.read_tx.send(data);
            }
            GattClientEvent::MtuChanged { mtu } => {
                info!("GattClientSocket: MTU changed event received, new MTU: {mtu}");
                *self.mtu.lock().await = mtu;
            }
            _ => {}
        }
    }

    pub fn set_event_task(&self, task: JoinHandle<()>) {
        if let Ok(mut t) = self.event_task.lock() {
            *t = Some(task);
        } else {
            error!("GattClientSocket: Failed to lock event_task mutex");
        }
    }
}

pub struct GattServerSocket {
    connection: Arc<GattConnection>,
    mtu: Arc<AsyncMutex<usize>>,
    _tasks: Vec<JoinHandle<()>>,
    event_task: Arc<std::sync::Mutex<Option<JoinHandle<()>>>>,
}

impl GattServerSocket {
    pub fn new(
        client_id: ble::api::identifier::Identifier,
        gatt_server: Arc<AsyncMutex<Box<dyn ble::api::GattServer>>>,
        event_rx: mpsc::UnboundedReceiver<GattServerEvent>,
    ) -> Result<Arc<Self>, MediumError> {
        let (connection, mut write_rx) = GattConnection::new();
        let connection = Arc::new(connection);
        let mtu = Arc::new(AsyncMutex::new(23));

        let tx_char = {
            let guard =
                gatt_server.try_lock().map_err(|_| MediumError::ConnectionFailed("Lock".into()))?;
            let svc = guard
                .get_service(UP_SERVICE_UUID)
                .map_err(|_| MediumError::ConnectionFailed("Svc".into()))?;
            svc.get_characteristic(UP_CLIENT_RX_UUID)
                .ok_or(MediumError::ConnectionFailed("Char".into()))?
                .clone()
        };

        let server_c = gatt_server.clone();
        let mtu_c = mtu.clone();
        let tx_c = tx_char.clone();
        let cid = client_id;
        let write_task = tokio::spawn(async move {
            while let Some(data) = write_rx.recv().await {
                let current_mtu: usize = *mtu_c.lock().await;
                let server = server_c.lock().await;
                let max_chunk_size = std::cmp::min(
                    current_mtu.saturating_sub(GATT_PROTOCOL_OVERHEAD),
                    MAX_CHARACTERISTIC_WRITE_SIZE,
                );
                for chunk in data.chunks(max_chunk_size) {
                    let _ = server
                        .notify_characteristic(cid, &tx_c, chunk, DEFAULT_GATT_WRITE_TYPE)
                        .await;
                }
            }
        });

        let socket = Arc::new(Self {
            connection,
            mtu,
            _tasks: vec![write_task],
            event_task: Arc::new(std::sync::Mutex::new(None)),
        });

        let s_c = socket.clone();
        let event_task = tokio::spawn(async move {
            let mut rx = event_rx;
            while let Some(event) = rx.recv().await {
                s_c.handle_gatt_server_event(event).await;
            }
        });
        if let Ok(mut t) = socket.event_task.lock() {
            *t = Some(event_task);
        }

        Ok(socket)
    }

    async fn handle_gatt_server_event(&self, event: GattServerEvent) {
        match event {
            GattServerEvent::CharacteristicWriteRequest { uuid, data, .. }
                if uuid == UP_CLIENT_TX_UUID =>
            {
                let _ = self.connection.read_tx.send(data);
            }
            GattServerEvent::MtuChanged { mtu, client } => {
                info!(
                    "GattServerSocket: MTU changed event received from client {client:?}: new MTU: {mtu}"
                );
                *self.mtu.lock().await = mtu;
            }
            _ => {}
        }
    }
}

impl PhysicalSocket for GattClientSocket {
    fn medium(&self) -> ConnectionMedium {
        self.connection.medium()
    }
    fn reader(&self) -> MediumReader {
        self.connection.reader()
    }
    fn writer(&self) -> MediumWriter {
        self.connection.writer()
    }
}

impl PhysicalSocket for GattServerSocket {
    fn medium(&self) -> ConnectionMedium {
        self.connection.medium()
    }
    fn reader(&self) -> MediumReader {
        self.connection.reader()
    }
    fn writer(&self) -> MediumWriter {
        self.connection.writer()
    }
}

#[async_trait]
impl PhysicalSocket for Arc<GattServerSocket> {
    fn medium(&self) -> ConnectionMedium {
        self.as_ref().medium()
    }
    fn reader(&self) -> MediumReader {
        self.as_ref().reader()
    }
    fn writer(&self) -> MediumWriter {
        self.as_ref().writer()
    }
}
#[async_trait]
impl PhysicalSocket for Arc<GattClientSocket> {
    fn medium(&self) -> ConnectionMedium {
        self.as_ref().medium()
    }
    fn reader(&self) -> MediumReader {
        self.as_ref().reader()
    }
    fn writer(&self) -> MediumWriter {
        self.as_ref().writer()
    }
}
