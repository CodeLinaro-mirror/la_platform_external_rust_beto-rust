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
use async_trait::async_trait;
use std::cmp::min;
use std::io;
use std::sync::{
    atomic::{AtomicU16, AtomicU8, Ordering},
    Arc,
};
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

use super::{
    Connection, ConnectionEvent, Socket, SocketEvent, MAX_SUPPORTED_VERSION, MIN_SUPPORTED_VERSION,
};
use crate::packet::{CloseReason, ControlCommand, ControlPacket, DataPacket, Packet};
use crate::packet_processor::PacketProcessor;

const WEAVE_HEADER_SIZE: u16 = 1;

/// A wrapper for the data stream handler task to manage its lifecycle.
struct DataStreamHandler {
    handle: JoinHandle<()>,
}

impl Drop for DataStreamHandler {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

impl DataStreamHandler {
    fn new(
        mut control_rx: mpsc::UnboundedReceiver<ControlCommand>,
        mut data_rx: mpsc::UnboundedReceiver<Vec<u8>>,
        socket_event_tx: mpsc::Sender<SocketEvent>,
    ) -> Self {
        let handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(command) = control_rx.recv() => {
                        if let ControlCommand::Close { .. } = command {
                            if socket_event_tx.send(SocketEvent::Disconnected).await.is_err() {
                                break;
                            }
                            break;
                        }
                    },
                    Some(message) = data_rx.recv() => {
                        if socket_event_tx.send(SocketEvent::Receive(message)).await.is_err() {
                            break;
                        }
                    },
                    else => break,
                }
            }
        });
        Self { handle }
    }
}

pub(crate) struct WeaveSocket {
    connection: Arc<Mutex<Box<dyn Connection>>>,
    is_initiator: bool,
    tx_counter: Arc<AtomicU8>,
    socket_event_tx: Arc<Mutex<Option<mpsc::Sender<SocketEvent>>>>,
    negotiated_packet_size: Arc<AtomicU16>,
    negotiated_protocol_version: Arc<AtomicU16>,
    data_stream_handler: Mutex<Option<DataStreamHandler>>,
    _packet_processor: PacketProcessor,
    event_loop_handle: JoinHandle<()>,
    control_rx: Mutex<Option<mpsc::UnboundedReceiver<ControlCommand>>>,
    data_rx: Mutex<Option<mpsc::UnboundedReceiver<Vec<u8>>>>,
}

impl Drop for WeaveSocket {
    fn drop(&mut self) {
        self.event_loop_handle.abort();
    }
}

impl WeaveSocket {
    pub(crate) fn new(
        mut connection: Box<dyn Connection>,
        is_initiator: bool,
    ) -> Result<Self, crate::SubscribedTwiceError> {
        let event_receiver = connection.event_stream()?;
        let (packet_tx, packet_rx) = mpsc::unbounded_channel();

        let rx_counter = AtomicU8::new(0);
        let socket_event_tx = Arc::new(Mutex::new(None));

        let event_loop_handle =
            Self::start_event_loop(event_receiver, packet_tx, rx_counter, socket_event_tx.clone());

        let (processor, control_rx, data_rx) = PacketProcessor::new(packet_rx);

        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            is_initiator,
            tx_counter: Arc::new(AtomicU8::new(0)),
            socket_event_tx,
            negotiated_packet_size: Arc::new(AtomicU16::new(0)),
            negotiated_protocol_version: Arc::new(AtomicU16::new(0)),
            data_stream_handler: Mutex::new(None),
            _packet_processor: processor,
            event_loop_handle,
            control_rx: Mutex::new(Some(control_rx)),
            data_rx: Mutex::new(Some(data_rx)),
        })
    }

    fn start_event_loop(
        mut event_receiver: mpsc::UnboundedReceiver<ConnectionEvent>,
        packet_tx: mpsc::UnboundedSender<Packet>,
        rx_counter: AtomicU8,
        socket_event_tx: Arc<Mutex<Option<mpsc::Sender<SocketEvent>>>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(event) = event_receiver.recv().await {
                match event {
                    ConnectionEvent::Received(bytes) => {
                        let counter_val = rx_counter.load(Ordering::SeqCst) % 8;
                        match Packet::from_bytes(&bytes, counter_val) {
                            Ok(packet) => {
                                if packet_tx.send(packet).is_err() {
                                    break;
                                }
                                let _ = rx_counter.fetch_add(1, Ordering::SeqCst);
                            }
                            Err(e) => {
                                if let Some(tx) = socket_event_tx.lock().await.as_ref() {
                                    let _ = tx.send(SocketEvent::Error(io::Error::other(e))).await;
                                    let _ = tx.send(SocketEvent::Disconnected).await;
                                }
                                break;
                            }
                        }
                    }
                    ConnectionEvent::Disconnected => {
                        if let Some(tx) = socket_event_tx.lock().await.as_ref() {
                            let _ = tx.send(SocketEvent::Disconnected).await;
                        }
                        break;
                    }
                }
            }
        })
    }

    async fn start_data_stream_handler(
        &self,
        control_rx: mpsc::UnboundedReceiver<ControlCommand>,
        data_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    ) -> io::Result<()> {
        let sender = self.socket_event_tx.lock().await.as_ref().cloned().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotConnected,
                "socket_event_tx should be Some before starting data stream handler",
            )
        })?;
        let handler = DataStreamHandler::new(control_rx, data_rx, sender);
        *self.data_stream_handler.lock().await = Some(handler);
        Ok(())
    }

    async fn connect_as_initiator(
        &self,
        event_tx: mpsc::Sender<SocketEvent>,
        initial_data: Option<Vec<u8>>,
        mut control_rx: mpsc::UnboundedReceiver<ControlCommand>,
        mut data_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    ) -> io::Result<(mpsc::UnboundedReceiver<ControlCommand>, mpsc::UnboundedReceiver<Vec<u8>>)>
    {
        let max_packet_size = self.connection.lock().await.get_max_packet_size() as u16;
        let request = Packet::Control(ControlPacket {
            command: ControlCommand::ConnectionRequest {
                min_version: MIN_SUPPORTED_VERSION,
                max_version: MAX_SUPPORTED_VERSION,
                max_packet_size,
                data: initial_data.unwrap_or_default(),
            },
        });

        let counter = self.tx_counter.fetch_add(1, Ordering::SeqCst);
        let request_bytes = request.to_bytes(counter % 8)?;
        self.connection.lock().await.transmit(&request_bytes).await?;

        tokio::select! {
            Some(command) = control_rx.recv() => {
                match command {
                    ControlCommand::ConnectionConfirm {
                        selected_version,
                        selected_packet_size,
                        data,
                    } => {
                        self.negotiated_packet_size
                            .store(selected_packet_size, Ordering::SeqCst);
                        self.negotiated_protocol_version
                            .store(selected_version, Ordering::SeqCst);
                        if !data.is_empty() {
                            event_tx.send(SocketEvent::InitialData(data)).await.map_err(|_| {
                                io::Error::new(
                                    io::ErrorKind::ConnectionAborted,
                                    "Socket event channel closed during handshake",
                                )
                            })?;
                        }
                        event_tx.send(SocketEvent::Connected).await.map_err(|_| {
                            io::Error::new(
                                io::ErrorKind::ConnectionAborted,
                                "Socket event channel closed during handshake",
                            )
                        })?;
                        Ok((control_rx, data_rx))
                    }
                    _ => Err(io::Error::new(
                        io::ErrorKind::ConnectionAborted,
                        "Handshake failed: unexpected packet",
                    )),
                }
            }
            Some(_) = data_rx.recv() => {
                Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "Handshake failed: unexpected data packet",
                ))
            }
            else => {
                Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "Handshake failed: connection closed",
                ))
            }
        }
    }

    async fn connect_as_responder(
        &self,
        event_tx: mpsc::Sender<SocketEvent>,
        initial_data: Option<Vec<u8>>,
        mut control_rx: mpsc::UnboundedReceiver<ControlCommand>,
        mut data_rx: mpsc::UnboundedReceiver<Vec<u8>>,
    ) -> io::Result<(mpsc::UnboundedReceiver<ControlCommand>, mpsc::UnboundedReceiver<Vec<u8>>)>
    {
        tokio::select! {
            Some(command) = control_rx.recv() => {
                match command {
                    ControlCommand::ConnectionRequest {
                        min_version,
                        max_version,
                        max_packet_size,
                        data,
                    } => {
                        if !data.is_empty() {
                            event_tx.send(SocketEvent::InitialData(data)).await.map_err(|_| {
                                io::Error::new(
                                    io::ErrorKind::ConnectionAborted,
                                    "Socket event channel closed during handshake",
                                )
                            })?;
                        }

                        let client_min = min_version;
                        let client_max = max_version;

                        let server_min = MIN_SUPPORTED_VERSION;
                        let server_max = MAX_SUPPORTED_VERSION;

                        let negotiated_version = min(server_max, client_max);

                        if negotiated_version < server_min || negotiated_version < client_min {
                            let close_packet = Packet::Control(ControlPacket {
                                command: ControlCommand::Close {
                                    reason: CloseReason::NoCommonVersionSupported,
                                },
                            });
                            let counter = self.tx_counter.fetch_add(1, Ordering::SeqCst);
                            let bytes = close_packet.to_bytes(counter % 8)?;
                            self.connection.lock().await.transmit(&bytes).await?;
                            return Err(io::Error::new(
                                io::ErrorKind::ConnectionRefused,
                                "No common protocol version supported",
                            ));
                        }

                        let my_max_packet_size =
                            self.connection.lock().await.get_max_packet_size() as u16;
                        let negotiated_size = my_max_packet_size.min(max_packet_size);

                        self.negotiated_packet_size.store(negotiated_size, Ordering::SeqCst);
                        self.negotiated_protocol_version
                            .store(negotiated_version, Ordering::SeqCst);

                        let response = Packet::Control(ControlPacket {
                            command: ControlCommand::ConnectionConfirm {
                                selected_version: negotiated_version,
                                selected_packet_size: negotiated_size,
                                data: initial_data.unwrap_or_default(),
                            },
                        });
                        let counter = self.tx_counter.fetch_add(1, Ordering::SeqCst);
                        let response_bytes = response.to_bytes(counter % 8)?;
                        self.connection.lock().await.transmit(&response_bytes).await?;

                        event_tx.send(SocketEvent::Connected).await.map_err(|_| {
                            io::Error::new(
                                io::ErrorKind::ConnectionAborted,
                                "Socket event channel closed during handshake",
                            )
                        })?;
                        Ok((control_rx, data_rx))
                    }
                    _ => Err(io::Error::new(
                        io::ErrorKind::ConnectionAborted,
                        "Handshake failed: unexpected packet",
                    )),
                }
            }
            Some(_) = data_rx.recv() => {
                Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "Handshake failed: unexpected data packet",
                ))
            }
            else => {
                Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "Handshake failed: connection closed",
                ))
            }
        }
    }
}

#[async_trait]
impl Socket for WeaveSocket {
    async fn connect(
        &self,
        initial_data: Option<Vec<u8>>,
    ) -> Result<mpsc::Receiver<SocketEvent>, io::Error> {
        let (event_tx, event_rx) = mpsc::channel(10);
        *self.socket_event_tx.lock().await = Some(event_tx.clone());

        let control_rx = self.control_rx.lock().await.take().ok_or_else(|| {
            io::Error::new(io::ErrorKind::AlreadyExists, "connect() called more than once")
        })?;
        let data_rx = self.data_rx.lock().await.take().ok_or_else(|| {
            io::Error::new(io::ErrorKind::AlreadyExists, "connect() called more than once")
        })?;

        let (control_rx, data_rx) = if self.is_initiator {
            self.connect_as_initiator(event_tx, initial_data, control_rx, data_rx).await?
        } else {
            self.connect_as_responder(event_tx, initial_data, control_rx, data_rx).await?
        };

        self.start_data_stream_handler(control_rx, data_rx).await?;

        Ok(event_rx)
    }

    async fn disconnect(self: Box<Self>) {
        // Taking the handler will drop it, aborting the task.
        let _ = self.data_stream_handler.lock().await.take();

        let close_packet = Packet::Control(ControlPacket {
            command: ControlCommand::Close { reason: CloseReason::CloseWithoutError },
        });

        let counter = self.tx_counter.fetch_add(1, Ordering::SeqCst);
        if let Ok(packet_bytes) = close_packet.to_bytes(counter % 8) {
            let mut conn = self.connection.lock().await;
            let _ = conn.transmit(&packet_bytes).await;
        }
        if let Some(tx) = self.socket_event_tx.lock().await.as_ref() {
            let _ = tx.send(SocketEvent::Disconnected).await;
        }
    }

    async fn write(&self, message: &[u8]) -> Result<(), io::Error> {
        let negotiated_size = self.negotiated_packet_size.load(Ordering::SeqCst);
        if negotiated_size == 0 {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "Cannot write before connection handshake is complete",
            ));
        }

        let max_payload_size = (negotiated_size - WEAVE_HEADER_SIZE) as usize;
        let mut conn = self.connection.lock().await;

        if message.is_empty() {
            let counter = self.tx_counter.fetch_add(1, Ordering::SeqCst) % 8;
            let packet = Packet::Data(DataPacket {
                first_packet: true,
                last_packet: true,
                payload: Vec::new(),
            });
            let bytes = packet.to_bytes(counter)?;
            conn.transmit(&bytes).await?;
            return Ok(());
        }

        let mut chunks = message.chunks(max_payload_size).peekable();
        while let Some(chunk) = chunks.next() {
            let is_first = chunk.as_ptr() == message.as_ptr();
            let is_last = chunks.peek().is_none();
            let counter = self.tx_counter.fetch_add(1, Ordering::SeqCst) % 8;

            let packet = Packet::Data(DataPacket {
                first_packet: is_first,
                last_packet: is_last,
                payload: chunk.to_vec(),
            });

            let bytes = packet.to_bytes(counter)?;
            conn.transmit(&bytes).await?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests;
