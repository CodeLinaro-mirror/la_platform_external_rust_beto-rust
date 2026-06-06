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
//

use super::connection::{ConnectionState, QuicheHttp3Connection};
#[cfg(any(feature = "blaze", feature = "soong"))]
use super::test_certs::TEST_SERVER_NAME;
use super::{
    MAX_CONCURRENT_STREAM_SIZE, QUICHE_IDLE_TIMEOUT_MS, QUICHE_MAX_INCOMING_BUFFER_SIZE,
    QUICHE_UDP_PAYLOAD_SIZE, STREAM_CHUNK_SIZE, UDP_RECV_BUFFER_SIZE,
};
use crate::v1::Http3Client;
use crate::{Http3ConnectionEvent, Http3Error, HttpRequest, PacketReceiver, PacketSender};

use async_trait::async_trait;
use log::{debug, error, trace, warn};
use rand::Rng;
use std::collections::VecDeque;
use std::future;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::sync::{mpsc, oneshot, watch, Mutex};
use tokio::task::JoinHandle;

const CID_LEN: usize = 16;
const CHANNEL_SIZE: usize = 100;

struct PendingRequest {
    request: HttpRequest,
    completion_tx: oneshot::Sender<u64>,
}

fn new_scid() -> [u8; CID_LEN] {
    rand::thread_rng().gen()
}

#[allow(unused_variables)]
fn create_quiche_config(auth_mode: &crate::AuthMode) -> Result<quiche::Config, Http3Error> {
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    let mut quiche_config = {
        let mut builder = boring::ssl::SslContextBuilder::new(boring::ssl::SslMethod::tls())
            .map_err(|e| Http3Error::InternalError(e.to_string()))?;
        super::auth::configure_ssl_builder_for_auth(&mut builder, auth_mode, false)?;
        quiche::Config::with_boring_ssl_ctx_builder(quiche::PROTOCOL_VERSION, builder)?
    };

    #[cfg(feature = "blaze")]
    let mut quiche_config = {
        let mut config = quiche::Config::new(quiche::PROTOCOL_VERSION)?;
        super::auth::configure_ssl_builder_for_auth(&mut config, auth_mode, false)?;
        config
    };

    #[cfg(feature = "soong")]
    let mut quiche_config = {
        let config = quiche::Config::new(quiche::PROTOCOL_VERSION)?;
        config
    };

    quiche_config.verify_peer(false);

    quiche_config.set_application_protos(quiche::h3::APPLICATION_PROTOCOL)?;
    quiche_config.set_max_idle_timeout(QUICHE_IDLE_TIMEOUT_MS);
    quiche_config.set_max_recv_udp_payload_size(QUICHE_UDP_PAYLOAD_SIZE);
    quiche_config.set_max_send_udp_payload_size(QUICHE_UDP_PAYLOAD_SIZE);
    quiche_config.set_initial_max_data(QUICHE_MAX_INCOMING_BUFFER_SIZE);
    quiche_config.set_initial_max_stream_data_bidi_local(QUICHE_MAX_INCOMING_BUFFER_SIZE);
    quiche_config.set_initial_max_stream_data_bidi_remote(QUICHE_MAX_INCOMING_BUFFER_SIZE);
    quiche_config.set_initial_max_stream_data_uni(QUICHE_MAX_INCOMING_BUFFER_SIZE);
    quiche_config.set_initial_max_streams_bidi(MAX_CONCURRENT_STREAM_SIZE);
    quiche_config.set_initial_max_streams_uni(MAX_CONCURRENT_STREAM_SIZE);
    quiche_config.set_disable_active_migration(true);

    Ok(quiche_config)
}

pub(crate) struct QuicheHttp3Client {
    task_handle: JoinHandle<()>,
    h3_event_receiver: Arc<Mutex<mpsc::Receiver<Http3ConnectionEvent>>>,
    internal_cmd_tx: mpsc::Sender<Command>,
    control_stream_ready_rx: watch::Receiver<bool>,
}

struct ClientWorker {
    packet_sender: Box<dyn PacketSender>,
    packet_receiver: Box<dyn PacketReceiver>,
    peer_addr: SocketAddr,
    peer: QuicheHttp3Connection,
    internal_cmd_rx: mpsc::Receiver<Command>,
    internal_cmd_tx: mpsc::Sender<Command>,
    buffer: Vec<u8>,
    control_stream_ready_tx: watch::Sender<bool>,
    pending_requests: VecDeque<PendingRequest>,
}

impl QuicheHttp3Client {
    pub(crate) fn new(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        peer_addr: SocketAddr,
        auth_mode: crate::AuthMode,
    ) -> Result<Self, Http3Error> {
        let (internal_cmd_tx, internal_cmd_rx) = mpsc::channel(CHANNEL_SIZE);
        let (control_stream_ready_tx, control_stream_ready_rx) = watch::channel(false);

        let (h3_event_sender, h3_event_receiver) = mpsc::channel(CHANNEL_SIZE);
        let mut worker = ClientWorker::new(
            packet_sender,
            packet_receiver,
            local_addr,
            peer_addr,
            h3_event_sender,
            internal_cmd_rx,
            internal_cmd_tx.clone(),
            control_stream_ready_tx,
            auth_mode,
        )?;
        let task_handle = tokio::spawn(async move {
            worker.run().await;
        });
        Ok(Self {
            task_handle,
            h3_event_receiver: Arc::new(Mutex::new(h3_event_receiver)),
            internal_cmd_tx,
            control_stream_ready_rx,
        })
    }
}

/// Internal commands used by the HTTP/3 client worker.
enum Command {
    /// Send an HTTP request.
    SendHttpRequest { request: HttpRequest, completion_tx: oneshot::Sender<u64> },
    /// Send stream data.
    SendStreamData { stream_id: u64, data: Vec<u8>, fin: bool, ack: Option<oneshot::Sender<()>> },
    /// Close the connection.
    Close { reason: Option<Vec<u8>> },
    /// Send a control message.
    SendControlMessage { message: Vec<u8> },
    /// Create a bidirectional stream.
    CreateBidiStream { stream_type: CreateBidiStreamType },
    /// Export TLS keying material.
    ExportTlsKeyingMaterial {
        out_len: usize,
        label: String,
        result_tx: oneshot::Sender<Result<Vec<u8>, Http3Error>>,
    },
}

enum CreateBidiStreamType {
    ControlStream,
}

fn spawn_control_stream_creator(
    mut connected_rx: watch::Receiver<ConnectionState>,
    cmd_tx: mpsc::Sender<Command>,
) {
    #[allow(clippy::let_underscore_future)]
    let _ = tokio::spawn(async move {
        if connected_rx.wait_for(|&state| state == ConnectionState::Connected).await.is_err() {
            // The sender was dropped because the connection handshake failed.
            return;
        }

        if let Err(e) = cmd_tx
            .send(Command::CreateBidiStream { stream_type: CreateBidiStreamType::ControlStream })
            .await
        {
            warn!("Failed to send CreateBidiStream command: {e:?}");
        }
    });
}

fn spawn_body_reader_task(
    mut reader: crate::api::BodyReader,
    stream_id: u64,
    cmd_tx: mpsc::Sender<Command>,
) {
    #[allow(clippy::let_underscore_future)]
    let _ = tokio::spawn(async move {
        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => {
                    // EOF
                    let _ = cmd_tx
                        .send(Command::SendStreamData {
                            stream_id,
                            data: Vec::new(),
                            fin: true,
                            ack: None,
                        })
                        .await;
                    break;
                }
                Ok(n) => {
                    if let Some(slice) = buf.get(..n) {
                        let data = slice.to_vec();
                        let (ack_tx, ack_rx) = oneshot::channel();
                        if cmd_tx
                            .send(Command::SendStreamData {
                                stream_id,
                                data,
                                fin: false,
                                ack: Some(ack_tx),
                            })
                            .await
                            .is_err()
                        {
                            break;
                        }

                        if ack_rx.await.is_err() {
                            break;
                        }
                    }
                }
                Err(e) => {
                    error!("Failed to read from body stream: {e}");

                    // Send fin:true to gracefully close the stream and avoid hang
                    let _ = cmd_tx
                        .send(Command::SendStreamData {
                            stream_id,
                            data: Vec::new(),
                            fin: true,
                            ack: None,
                        })
                        .await;
                    break;
                }
            }
        }
    });
}

impl ClientWorker {
    #[allow(clippy::too_many_arguments)]
    fn new(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        peer_addr: SocketAddr,
        h3_event_sender: mpsc::Sender<Http3ConnectionEvent>,
        internal_cmd_rx: mpsc::Receiver<Command>,
        internal_cmd_tx: mpsc::Sender<Command>,
        control_stream_ready_tx: watch::Sender<bool>,
        auth_mode: crate::AuthMode,
    ) -> Result<Self, Http3Error> {
        let mut config = create_quiche_config(&auth_mode)?;
        let scid = new_scid();
        debug!("ClientWorker: {local_addr:?}, {peer_addr:?}");

        let conn = quiche::connect(
            #[cfg(not(any(feature = "blaze", feature = "soong")))]
            Some("DummyAuthCert"),
            #[cfg(any(feature = "blaze", feature = "soong"))]
            Some(TEST_SERVER_NAME),
            &quiche::ConnectionId::from_ref(&scid),
            local_addr,
            peer_addr,
            &mut config,
        )?;
        let (state_tx, state_rx) = watch::channel(ConnectionState::Connecting);

        let peer = QuicheHttp3Connection::new(
            conn,
            local_addr,
            peer_addr,
            scid.to_vec(),
            h3_event_sender,
            false,
            state_tx,
        );

        spawn_control_stream_creator(state_rx, internal_cmd_tx.clone());

        Ok(Self {
            packet_sender,
            packet_receiver,
            peer_addr,
            peer,
            internal_cmd_rx,
            internal_cmd_tx,
            buffer: vec![0; UDP_RECV_BUFFER_SIZE],
            control_stream_ready_tx,
            pending_requests: VecDeque::new(),
        })
    }

    async fn run(&mut self) {
        // Initiate the handshake.
        self.flush_peer_egress().await;

        loop {
            tokio::select! {
                _ = async {
                    if let Some(timeout) = self.peer.timeout() {
                        tokio::time::sleep(timeout).await
                    } else {
                        future::pending().await
                    }
                } => {
                    self.handle_timeout().await;
                }
                Ok((len, from)) = self.packet_receiver.recv_from(&mut self.buffer) => {
                    if from == self.peer_addr {
                        self.handle_socket_input(len).await;
                    } else {
                        trace!("Received packet from unknown peer: {from}");
                    }
                }
                Some(command) = self.internal_cmd_rx.recv() => {
                    self.handle_internal_command(command).await;
                }
            }
        }
    }

    async fn flush_peer_egress(&mut self) {
        while let Ok(v) = self.peer.flush_egress() {
            if let Err(e) = self.packet_sender.send_to(&v, self.peer_addr).await {
                error!("Failed to send packet: {e:?}");
            }
        }
    }

    async fn handle_timeout(&mut self) {
        log::info!("Client timeout");
        self.peer.on_timeout().await;
        self.flush_peer_egress().await;
    }

    async fn handle_socket_input(&mut self, len: usize) {
        trace!("Got {len} bytes from peer");
        let Some(pkt_buf) = self.buffer.get_mut(..len) else {
            error!("Buffer size less than data size {len}");
            return;
        };
        match self.peer.process_packet(pkt_buf).await {
            Ok(_) => {
                // handle_http3_request now sends events internally
            }
            Err(e) => {
                debug!("Failed to process QUIC packet: {e}");
                return;
            }
        }

        // Prioritize pending requests by attempting to establish their streams first.
        // Afterwards, always process pending writes for existing streams to ensure
        // full utilization of the connection's remaining flow-control window.
        self.retry_pending_requests().await;

        if let Err(e) = self.peer.process_pending_writes() {
            warn!("Failed to resume writes: {e:?}");
        }

        self.flush_peer_egress().await;
    }

    /// Attempts to send an HTTP request.
    /// Returns `Err((PendingRequest, Http3Error))` if the request is throttled and needs to be queued.
    async fn try_send_request(
        &mut self,
        pending: PendingRequest,
    ) -> Result<(), (PendingRequest, Http3Error)> {
        let result = self.peer.send_request_headers(&pending.request);

        match result {
            Ok(stream_id) => {
                self.flush_peer_egress().await;

                if pending.completion_tx.send(stream_id).is_err() {
                    warn!("Failed to send completion for stream {stream_id} to caller");
                }

                if let Some(body) = pending.request.body {
                    match body {
                        crate::api::Content::Bytes(data) => {
                            if let Err(e) = self.peer.send_body(stream_id, data, true, None) {
                                error!("Failed to send body data: {e:?}");
                            }
                            self.flush_peer_egress().await;
                        }
                        crate::api::Content::File(reader) => {
                            spawn_body_reader_task(reader, stream_id, self.internal_cmd_tx.clone());
                        }
                    }
                }
                Ok(())
            }
            Err(e @ (Http3Error::StreamBlocked | Http3Error::StreamLimit)) => Err((pending, e)),
            Err(e) => {
                error!("Failed to send HTTP request: {e:?}");
                Ok(())
            }
        }
    }

    /// Attempts to send the pending HTTP requests in the queue.
    async fn retry_pending_requests(&mut self) {
        while let Some(pending) = self.pending_requests.pop_front() {
            match self.try_send_request(pending).await {
                Ok(()) => {}
                Err((pending, e)) => {
                    warn!("Request is still throttled: {e:?}. Requeuing request.");
                    self.pending_requests.push_front(pending);
                    break;
                }
            }
        }
    }

    async fn handle_internal_command(&mut self, command: Command) {
        match command {
            Command::SendHttpRequest { request, completion_tx } => {
                debug!("Got HttpRequest: {request:?}");
                let request = PendingRequest { request, completion_tx };
                if let Err((request, e)) = self.try_send_request(request).await {
                    warn!("Request throttled: {e:?}. Queueing request.");
                    self.pending_requests.push_back(request);
                }
            }
            Command::SendStreamData { stream_id, data, fin, ack } => {
                if let Err(e) = self.peer.send_body(stream_id, data, fin, ack) {
                    error!("Failed to send body data: {e:?}");
                }
                self.flush_peer_egress().await;
            }
            Command::Close { reason } => {
                let reason_bytes = reason.as_deref().unwrap_or(b"");
                log::info!(
                    "Closing connection: reason={:?}",
                    String::from_utf8_lossy(reason_bytes)
                );
                if let Err(e) = self.peer.close(true, 0, reason_bytes) {
                    warn!("Failed to close connection: {e:?}");
                }
                self.flush_peer_egress().await;
            }
            Command::CreateBidiStream { stream_type } => match stream_type {
                CreateBidiStreamType::ControlStream => {
                    let request = HttpRequest {
                        method: crate::api::Method::Connect,
                        uri: super::connection::CONTROL_STREAM_URI.to_string(),
                        headers: crate::api::Headers::new(),
                        body: None,
                    };
                    match self.peer.send_request_headers(&request) {
                        Ok(stream_id) => {
                            debug!("Control stream created: {stream_id}");
                            self.peer.set_control_stream_id(stream_id);
                            let _ = self.control_stream_ready_tx.send(true);
                        }
                        Err(e) => {
                            error!("Failed to create control stream: {e:?}");
                        }
                    }
                    self.flush_peer_egress().await;
                }
            },
            Command::SendControlMessage { message } => {
                if let Err(e) = self.peer.send_control_message(&message) {
                    error!("Failed to send control message: {e:?}");
                }
                self.flush_peer_egress().await;
            }
            Command::ExportTlsKeyingMaterial { out_len, label, result_tx } => {
                let res = self.peer.export_tls_keying_material(out_len, &label);
                let _ = result_tx.send(res);
            }
        }
    }
}

impl Drop for QuicheHttp3Client {
    #[allow(clippy::unwrap_used)]
    fn drop(&mut self) {
        self.task_handle.abort();
    }
}

#[async_trait]
impl Http3Client for QuicheHttp3Client {
    async fn event(&self) -> Option<Http3ConnectionEvent> {
        let mut receiver = self.h3_event_receiver.lock().await;
        receiver.recv().await
    }

    async fn request(&self, request: HttpRequest) -> Result<u64, Http3Error> {
        if request.method == crate::api::Method::Connect {
            return Err(Http3Error::InvalidRequest(
                "Method CONNECT is for internal use only".to_string(),
            ));
        }
        let (completion_tx, completion_rx) = oneshot::channel();
        self.internal_cmd_tx
            .send(Command::SendHttpRequest { request, completion_tx })
            .await
            .map_err(|e| {
                error!("Failed to send HttpRequest: {e:?}");
                Http3Error::InternalError(format!("Failed to send HttpRequest: {e}"))
            })?;
        completion_rx.await.map_err(|e| {
            error!("Failed to receive completion: {e:?}");
            Http3Error::InternalError(format!("Failed to receive completion: {e}"))
        })
    }

    async fn send_control_message(&self, message: &[u8]) -> Result<(), Http3Error> {
        if message.len() > crate::implementation::MAX_CONTROL_MESSAGE_SIZE {
            return Err(Http3Error::InvalidRequest(format!(
                "Control message size {} exceeds maximum allowed size {}",
                message.len(),
                crate::implementation::MAX_CONTROL_MESSAGE_SIZE
            )));
        }

        let mut ready_rx = self.control_stream_ready_rx.clone();
        if ready_rx.wait_for(|&ready| ready).await.is_err() {
            return Err(Http3Error::InternalError(
                "Failed to send SendControlMessage, connection closed before control stream was ready".to_string(),
            ));
        }

        self.internal_cmd_tx
            .send(Command::SendControlMessage { message: message.to_vec() })
            .await
            .map_err(|e| {
                error!("Failed to send SendControlMessage command: {e:?}");
                Http3Error::InternalError(format!("Failed to send SendControlMessage command: {e}"))
            })
    }

    async fn close(&self, reason: Option<&[u8]>) -> Result<(), Http3Error> {
        self.internal_cmd_tx
            .send(Command::Close { reason: reason.map(|r| r.to_vec()) })
            .await
            .map_err(|e| {
                error!("Failed to send Close command: {e:?}");
                Http3Error::ProtocolSpecificError(quiche::Error::Done.to_string())
            })
    }

    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, Http3Error> {
        let (result_tx, result_rx) = oneshot::channel();
        self.internal_cmd_tx
            .send(Command::ExportTlsKeyingMaterial { out_len, label: label.to_string(), result_tx })
            .await
            .map_err(|e| {
                error!("Failed to send ExportTlsKeyingMaterial command: {e:?}");
                Http3Error::InternalError(format!(
                    "Failed to send ExportTlsKeyingMaterial command: {e}"
                ))
            })?;
        result_rx
            .await
            .unwrap_or_else(|_| Err(Http3Error::InternalError("Worker closed".to_string())))
    }
}
