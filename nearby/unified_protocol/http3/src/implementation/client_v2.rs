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
//
//

use super::auth;
use super::connection::Http3ConnectionEvent;
use super::connection::{ConnectionState, QuicheHttp3Connection};
use super::{
    WorkerHandle, MAX_BATCH_SIZE, MAX_CONCURRENT_STREAM_SIZE, QUICHE_ACTIVE_CONNECTION_ID_LIMIT,
    QUICHE_IDLE_TIMEOUT_MS, QUICHE_MAX_INCOMING_BUFFER_SIZE, QUICHE_PING_INTERVAL_MS,
    QUICHE_UDP_PAYLOAD_SIZE, STREAM_CHUNK_SIZE, UDP_RECV_BUFFER_SIZE,
};
use crate::v2::{Http3Client, Http3ClientEvent};
use crate::{
    AuthMode, AuthStatus, Http3Error, HttpRequest, HttpResponse, PacketReceiver, PacketSender,
};

use async_trait::async_trait;
use log::{debug, error, info, trace, warn};
use rand::Rng;
use std::collections::VecDeque;
use std::future;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex as StdMutex};
use tokio::io::AsyncReadExt;
use tokio::sync::{mpsc, oneshot, watch, Mutex};
use tokio::task;

const CID_LEN: usize = 16;
const CHANNEL_SIZE: usize = 100;
const DRAINING_RECEIVER_TIMEOUT_MS: u64 = 500;

struct PendingRequest {
    request: HttpRequest,
    stream_tx: oneshot::Sender<Result<u64, Http3Error>>,
    response_tx: oneshot::Sender<Result<HttpResponse, Http3Error>>,
}

fn new_scid() -> [u8; CID_LEN] {
    let mut scid = [0u8; CID_LEN];
    rand::thread_rng().fill(&mut scid);
    scid
}

#[allow(unused_variables)]
fn create_quiche_config(auth_mode: &AuthMode) -> Result<quiche::Config, Http3Error> {
    let mut quiche_config = auth::create_client_quiche_config(auth_mode)?;
    let needs_verify = matches!(auth_mode, AuthMode::Client(_));
    quiche_config.verify_peer(needs_verify);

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
    quiche_config.set_active_connection_id_limit(QUICHE_ACTIVE_CONNECTION_ID_LIMIT);

    Ok(quiche_config)
}

struct DeferredWorker {
    packet_sender: Box<dyn PacketSender>,
    packet_receiver: Box<dyn PacketReceiver>,
    local_addr: SocketAddr,
    peer_addr: SocketAddr,
    h3_event_sender: mpsc::Sender<Http3ConnectionEvent>,
    internal_cmd_rx: mpsc::Receiver<Command>,
    control_stream_ready_tx: watch::Sender<bool>,
    auth_mode: AuthMode,
    h3_event_receiver: mpsc::Receiver<Http3ConnectionEvent>,
    client_event_tx: mpsc::Sender<Http3ClientEvent>,
}

pub(crate) struct QuicheHttp3Client {
    worker_handle: StdMutex<Option<WorkerHandle>>,
    deferred_worker: StdMutex<Option<Box<DeferredWorker>>>,
    client_event_rx: Arc<Mutex<mpsc::Receiver<Http3ClientEvent>>>,

    internal_cmd_tx: mpsc::Sender<Command>,
    control_stream_ready_rx: watch::Receiver<bool>,
}

struct CandidatePath {
    sender: Box<dyn PacketSender>,
    receiver: Box<dyn PacketReceiver>,
    local_addr: SocketAddr,
    peer_addr: SocketAddr,
    result_tx: oneshot::Sender<Result<(), Http3Error>>,
    recv_buf: Vec<u8>,
}

struct DrainingReceiver {
    receiver: Box<dyn PacketReceiver>,
    local_addr: SocketAddr,
    expiry: tokio::time::Instant,
    recv_buf: Vec<u8>,
}

struct ClientWorker {
    connect_result_tx: Option<tokio::sync::oneshot::Sender<Result<AuthStatus, Http3Error>>>,
    packet_sender: Box<dyn PacketSender>,
    packet_receiver: Box<dyn PacketReceiver>,
    local_addr: SocketAddr,
    peer_addr: SocketAddr,
    candidate_path: Option<CandidatePath>,
    draining_receiver: Option<DrainingReceiver>,
    peer: QuicheHttp3Connection,
    internal_cmd_rx: mpsc::Receiver<Command>,
    internal_cmd_tx: mpsc::Sender<Command>,
    egress_buffer: Vec<u8>,
    control_stream_ready_tx: watch::Sender<bool>,
    pending_requests_v2: VecDeque<PendingRequest>,
    active_requests_v2:
        std::collections::HashMap<u64, oneshot::Sender<Result<HttpResponse, Http3Error>>>,
    client_event_tx: mpsc::Sender<Http3ClientEvent>,
    h3_event_receiver: mpsc::Receiver<Http3ConnectionEvent>,
    disconnected_sent: bool,
    close_ack: Option<oneshot::Sender<()>>,
}

impl QuicheHttp3Client {
    pub(crate) fn new(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        peer_addr: SocketAddr,
        auth_mode: AuthMode,
    ) -> Result<Self, Http3Error> {
        let (internal_cmd_tx, internal_cmd_rx) = mpsc::channel(CHANNEL_SIZE);
        let (control_stream_ready_tx, control_stream_ready_rx) = watch::channel(false);

        let (h3_event_sender, h3_event_receiver) = mpsc::channel(CHANNEL_SIZE);
        let (client_event_tx, client_event_rx) = mpsc::channel(CHANNEL_SIZE);

        let deferred = DeferredWorker {
            packet_sender,
            packet_receiver,
            local_addr,
            peer_addr,
            internal_cmd_rx,
            control_stream_ready_tx,
            auth_mode,
            h3_event_receiver,
            client_event_tx,
            h3_event_sender,
        };

        Ok(Self {
            worker_handle: StdMutex::new(None),
            deferred_worker: StdMutex::new(Some(Box::new(deferred))),
            client_event_rx: Arc::new(Mutex::new(client_event_rx)),
            internal_cmd_tx,
            control_stream_ready_rx,
        })
    }

    #[cfg(test)]
    pub(crate) fn shutdown(&self) {
        let handle = self.worker_handle.lock().ok().and_then(|mut g| g.take());
        if let Some(h) = handle {
            h.shutdown();
        }
    }
}

/// Internal commands used by the HTTP/3 client worker.
enum Command {
    /// Send an HTTP request (V2).
    SendHttpRequestV2 {
        request: HttpRequest,
        stream_tx: oneshot::Sender<Result<u64, Http3Error>>,
        response_tx: oneshot::Sender<Result<HttpResponse, Http3Error>>,
    },
    /// Cancel a stream when the response future is dropped.
    CancelStream { stream_id: u64 },
    /// Send stream data.
    SendStreamData { stream_id: u64, data: Vec<u8>, fin: bool, ack: Option<oneshot::Sender<()>> },
    /// Close the connection.
    Close { reason: Option<Vec<u8>>, ack: oneshot::Sender<()> },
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
    /// Migrate active path to a new socket pair.
    MigratePath {
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        peer_addr: SocketAddr,
        result_tx: oneshot::Sender<Result<(), Http3Error>>,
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
                    // TODO: Propagate this error to the caller so they know the upload failed.
                    // This could be done via a new Http3ConnectionEvent (e.g., OnStreamError) OR by
                    // changing the return type of request()/send_response() to include a tokio oneshot
                    // receiver that yields the final result of the background upload task.
                    error!("Failed to read from body stream: {e}");

                    // Send fin:true to gracefully close the stream and avoid hang
                    // TODO: Send a stream reset to the peer instead of sending fin:true,
                    // otherwise the peer will accept a truncated/corrupted file as successful.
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
        auth_mode: AuthMode,
        h3_event_receiver: mpsc::Receiver<Http3ConnectionEvent>,
        client_event_tx: mpsc::Sender<Http3ClientEvent>,
        connect_result_tx: oneshot::Sender<Result<AuthStatus, Http3Error>>,
    ) -> Result<Self, Http3Error> {
        let mut config = create_quiche_config(&auth_mode)?;
        let scid = new_scid();
        info!("ClientWorker: {local_addr:?}, {peer_addr:?}");

        let mut conn = quiche::connect(
            #[cfg(not(any(feature = "blaze", feature = "soong")))]
            Some("DummyAuthCert"),
            #[cfg(any(feature = "blaze", feature = "soong"))]
            None,
            &quiche::ConnectionId::from_ref(&scid),
            local_addr,
            peer_addr,
            &mut config,
        )?;
        auth::configure_client_hello_identities(&mut conn, &auth_mode)?;
        let (state_tx, state_rx) = watch::channel(ConnectionState::Connecting);

        let peer = QuicheHttp3Connection::new(
            conn,
            local_addr,
            peer_addr,
            scid.to_vec(),
            h3_event_sender,
            false,
            state_tx,
            auth_mode,
        );

        spawn_control_stream_creator(state_rx, internal_cmd_tx.clone());

        Ok(Self {
            packet_sender,
            packet_receiver,
            local_addr,
            peer_addr,
            candidate_path: None,
            draining_receiver: None,
            peer,
            internal_cmd_rx,
            internal_cmd_tx,
            egress_buffer: vec![0; UDP_RECV_BUFFER_SIZE],
            control_stream_ready_tx,
            pending_requests_v2: VecDeque::new(),
            active_requests_v2: std::collections::HashMap::new(),
            connect_result_tx: Some(connect_result_tx),
            h3_event_receiver,
            client_event_tx,
            disconnected_sent: false,
            close_ack: None,
        })
    }

    async fn run(&mut self) {
        // Initiate the handshake.
        self.flush_peer_egress().await;

        let mut ping_interval =
            tokio::time::interval(std::time::Duration::from_millis(QUICHE_PING_INTERVAL_MS));
        ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut recv_buf = vec![0u8; UDP_RECV_BUFFER_SIZE];
        let mut batch_buf = vec![0u8; UDP_RECV_BUFFER_SIZE];

        loop {
            tokio::select! {
                _ = ping_interval.tick() => {
                    if self.peer.is_established() {
                        if let Err(e) = self.peer.send_ping() {
                            warn!("Failed to send ping: {e:?}");
                        }
                        self.process_and_flush_egress().await;
                    }
                }
                _ = async {
                    if let Some(timeout) = self.peer.timeout() {
                        tokio::time::sleep(timeout).await
                    } else {
                        future::pending().await
                    }
                } => {
                    self.handle_timeout().await;
                }
                res = self.packet_receiver.recv_from(&mut recv_buf) => {
                    match res {
                        Ok((len, from)) => {
                            let mut modified = false;
                            if let Some(pkt_data) = recv_buf.get_mut(..len) {
                                if self.process_single_packet(pkt_data, from, "direct").await {
                                    modified = true;
                                }
                            }

                            let mut batch_count = 0;
                            while batch_count < MAX_BATCH_SIZE {
                                match self.packet_receiver.try_recv_from(&mut batch_buf) {
                                    Ok(Some((b_len, b_from))) => {
                                        if let Some(pkt_data) = batch_buf.get_mut(..b_len) {
                                            if self.process_single_packet(pkt_data, b_from, "batch").await {
                                                modified = true;
                                            }
                                        }
                                        batch_count += 1;
                                    }
                                    _ => break,
                                }
                            }

                            if modified {
                                self.retry_pending_requests().await;
                                self.process_and_flush_egress().await;
                            }
                        }
                        Err(e) => {
                            warn!("Packet receiver socket error: {e:?}");
                            break;
                        }
                    }
                }
                res = async {
                    if let Some(ref mut cand) = self.candidate_path {
                        cand.receiver.recv_from(&mut cand.recv_buf).await
                    } else {
                        future::pending().await
                    }
                } => {
                    match res {
                        Ok((len, from)) => {
                            if let Some(ref mut cand) = self.candidate_path {
                                let cand_local = cand.local_addr;
                                let cand_peer = cand.peer_addr;
                                if from == cand_peer {
                                    let recv_info = quiche::RecvInfo { from, to: cand_local };
                                    if let Some(pkt_data) = cand.recv_buf.get_mut(..len) {
                                        if let Err(e) = self.peer.process_packet_with_info(pkt_data, recv_info).await {
                                            debug!("Failed to process packet on candidate path: {e}");
                                        }
                                    }
                                    self.process_path_events().await;
                                    self.process_and_flush_egress().await;
                                }
                            }
                        }
                        Err(e) => {
                            warn!("Candidate packet receiver socket error: {e:?}");
                            if let Some(cand) = self.candidate_path.take() {
                                let _ = cand.result_tx.send(Err(Http3Error::PathMigrationFailed(e.to_string())));
                            }
                        }
                    }
                }
                res = async {
                    if let Some(ref mut drain) = self.draining_receiver {
                        tokio::time::timeout_at(drain.expiry, drain.receiver.recv_from(&mut drain.recv_buf)).await
                    } else {
                        future::pending().await
                    }
                } => {
                    match res {
                        Ok(Ok((len, from))) => {
                            if let Some(ref mut drain) = self.draining_receiver {
                                let old_local = drain.local_addr;
                                let recv_info = quiche::RecvInfo { from, to: old_local };
                                if let Some(pkt_data) = drain.recv_buf.get_mut(..len) {
                                    let _ = self.peer.process_packet_with_info(pkt_data, recv_info).await;
                                }
                                self.process_path_events().await;
                                self.process_and_flush_egress().await;
                            }
                        }
                        Ok(Err(e)) => {
                            warn!("Draining packet receiver socket error: {e:?}");
                            self.draining_receiver = None;
                        }
                        Err(_) => {
                            debug!("ClientWorker: Draining receiver expired, dropping.");
                            self.draining_receiver = None;
                        }
                    }
                }
                command = self.internal_cmd_rx.recv() => {
                    match command {
                        Some(cmd) => {
                            if self.handle_internal_command(cmd).await {
                                break;
                            }
                        }
                        None => {
                            warn!("Command channel closed, shutting down client worker.");
                            break;
                        }
                    }
                }
                Some(_event) = async {
                    return self.h3_event_receiver.recv().await;
                } => {
                    if self.handle_connection_event(_event).await {
                        break;
                    }
                }
            }

            if self.peer.is_closed() {
                self.handle_closed().await;
                break;
            }
            // TODO: Handle connection draining.
        }
        info!("ClientWorker: exiting worker loop.");
        if let Some(ack) = self.close_ack.take() {
            let _ = ack.send(());
        }
    }

    async fn process_path_events(&mut self) {
        while let Some(ev) = self.peer.pop_path_event() {
            debug!("ClientWorker: pop_path_event: {ev:?}");
            match ev {
                quiche::PathEvent::Validated(local, peer) => {
                    if let Some(candidate) = self.candidate_path.take() {
                        if candidate.local_addr == local && candidate.peer_addr == peer {
                            info!(
                                "ClientWorker: Path validated for {local:?} -> {peer:?}. Migrating active egress."
                            );
                            if let Err(e) = self.peer.migrate(local, peer) {
                                warn!("Failed to migrate quiche connection: {e:?}");
                                let _ = candidate
                                    .result_tx
                                    .send(Err(Http3Error::PathMigrationFailed(e.to_string())));
                            } else {
                                let drain_expiry = tokio::time::Instant::now()
                                    + std::time::Duration::from_millis(
                                        DRAINING_RECEIVER_TIMEOUT_MS,
                                    );
                                let old_rx = std::mem::replace(
                                    &mut self.packet_receiver,
                                    candidate.receiver,
                                );
                                let old_local_addr = self.local_addr;
                                self.packet_sender = candidate.sender;
                                self.local_addr = candidate.local_addr;
                                self.peer_addr = candidate.peer_addr;
                                self.peer.set_local_addr(candidate.local_addr);
                                self.peer.set_remote_addr(candidate.peer_addr);
                                self.draining_receiver = Some(DrainingReceiver {
                                    receiver: old_rx,
                                    local_addr: old_local_addr,
                                    expiry: drain_expiry,
                                    recv_buf: candidate.recv_buf,
                                });

                                let _ = candidate.result_tx.send(Ok(()));
                            }
                        } else {
                            self.candidate_path = Some(candidate);
                        }
                    }
                }
                quiche::PathEvent::FailedValidation(local, peer) => {
                    if let Some(candidate) = self.candidate_path.take() {
                        if candidate.local_addr == local && candidate.peer_addr == peer {
                            warn!(
                                "ClientWorker: Path validation failed for {local:?} -> {peer:?}."
                            );
                            let _ = candidate.result_tx.send(Err(Http3Error::PathMigrationFailed(
                                format!("Path validation failed for {local} -> {peer}"),
                            )));
                        } else {
                            self.candidate_path = Some(candidate);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    async fn handle_connection_event(&mut self, event: Http3ConnectionEvent) -> bool {
        let mut should_exit = false;
        match event {
            Http3ConnectionEvent::OnResponseReceived {
                stream_id,
                status,
                headers,
                body_reader,
                ..
            } => {
                if let Some(tx) = self.active_requests_v2.remove(&stream_id) {
                    let response = HttpResponse {
                        status,
                        headers,
                        body: body_reader.map(crate::api::Content::File),
                    };
                    let _ = tx.send(Ok(response));
                } else {
                    warn!("Received response for unknown stream {stream_id}");
                }
            }
            // For other events (OnConnected, OnDisconnected, OnControlMessageReceived), we forward to V2 event sender.
            Http3ConnectionEvent::OnConnected { auth_status, .. } => {
                if let Some(tx) = self.connect_result_tx.take() {
                    let _ = tx.send(Ok(auth_status));
                }
            }
            Http3ConnectionEvent::OnDisconnected { reason, .. } => {
                // If `connect_result_tx` is present, the connection is still in the handshake phase,
                // so route the disconnect reason back to the `connect()` caller as an error.
                // Otherwise, the connection was already established, so emit an `OnDisconnected`
                // event to the user's event loop.
                if let Some(tx) = self.connect_result_tx.take() {
                    let _ =
                        tx.send(Err(Http3Error::ConnectError(format!("Disconnected: {reason:?}"))));
                } else {
                    let _ = self
                        .client_event_tx
                        .send(Http3ClientEvent::OnDisconnected { reason })
                        .await;
                }
                self.disconnected_sent = true;
                should_exit = true;
            }
            Http3ConnectionEvent::OnControlMessageReceived { message, .. } => {
                let _ = self
                    .client_event_tx
                    .send(Http3ClientEvent::OnControlMessageReceived(message))
                    .await;
            }
            _ => {}
        }
        should_exit
    }

    async fn handle_closed(&mut self) {
        info!("Handling closed connection");
        if let Some(tx) = self.connect_result_tx.take() {
            // Case 1: Connection closed during handshake. Route the error to the connect() caller.
            let _ = tx.send(Err(Http3Error::ConnectError(
                "Connection closed before establishment".to_string(),
            )));
        } else if !self.disconnected_sent {
            // Case 2: Connection closed after establishment. Notify the user via event loop.
            let reason = self.peer.peer_error().map(|e| e.reason.to_vec());
            let _ = self.client_event_tx.send(Http3ClientEvent::OnDisconnected { reason }).await;
            self.disconnected_sent = true;
        }
    }

    fn replenish_scids(&mut self) {
        while self.peer.scids_left() > 0 {
            let mut scid = [0u8; CID_LEN];
            rand::thread_rng().fill(&mut scid);
            let reset_token = rand::random::<u128>();
            if self
                .peer
                .new_scid(&quiche::ConnectionId::from_ref(&scid), reset_token, false)
                .is_ok()
            {
                debug!("Client issued new SCID {scid:?}");
            } else {
                break;
            }
        }
    }

    async fn flush_peer_egress(&mut self) {
        while let Ok((v, send_info)) = self.peer.flush_egress(&mut self.egress_buffer) {
            let sender: &dyn PacketSender = if let Some(ref candidate) = self.candidate_path {
                if send_info.from == candidate.local_addr {
                    candidate.sender.as_ref()
                } else {
                    self.packet_sender.as_ref()
                }
            } else {
                self.packet_sender.as_ref()
            };
            if let Err(e) = sender.send_to(v, send_info.to).await {
                warn!("Failed to send packet to {:?}: {:?}", send_info.to, e);
                break;
            }
        }
    }

    async fn process_and_flush_egress(&mut self) {
        self.replenish_scids();
        if let Err(e) = self.peer.process_pending_writes() {
            warn!("Failed to resume writes: {e:?}");
        }
        self.flush_peer_egress().await;
    }

    async fn handle_timeout(&mut self) {
        trace!("Client timeout");
        if let Some(ref drain) = self.draining_receiver {
            if tokio::time::Instant::now() >= drain.expiry {
                debug!("ClientWorker: Draining receiver expired, dropping.");
                self.draining_receiver = None;
            }
        }
        self.peer.on_timeout().await;
        self.process_path_events().await;
        self.process_and_flush_egress().await;
    }

    async fn process_single_packet(
        &mut self,
        data: &mut [u8],
        from: SocketAddr,
        context: &str,
    ) -> bool {
        let is_same_peer = from.ip() == self.peer_addr.ip() && from.port() == self.peer_addr.port();
        if is_same_peer {
            let recv_info = quiche::RecvInfo { from, to: self.local_addr };
            match self.peer.process_packet_with_info(data, recv_info).await {
                Ok(_) => {
                    self.process_path_events().await;
                    true
                }
                Err(e) => {
                    debug!("Failed to process {context} QUIC packet: {e}");
                    if let Some(tx) = self.connect_result_tx.take() {
                        let _ = tx.send(Err(e));
                        self.disconnected_sent = true;
                    }
                    false
                }
            }
        } else {
            trace!("Received packet from unknown peer: {from}");
            false
        }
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
                if pending.stream_tx.send(Ok(stream_id)).is_err() {
                    self.peer.cancel_stream(stream_id);
                    return Ok(());
                }
                let _ = self.active_requests_v2.insert(stream_id, pending.response_tx);

                if let Some(body) = pending.request.body {
                    match body {
                        crate::api::Content::Bytes(data) => {
                            if let Err(e) = self.peer.send_body(stream_id, data, true, None) {
                                error!("Failed to send body data: {e:?}");
                            }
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
                let err_msg = format!("Request failed before stream creation: {e:?}");
                let _ = pending.stream_tx.send(Err(e));
                let _ = pending.response_tx.send(Err(Http3Error::InternalError(err_msg)));
                Ok(())
            }
        }
    }

    /// Attempts to send the pending HTTP requests in the queue.
    async fn retry_pending_requests(&mut self) {
        while let Some(pending) = self.pending_requests_v2.pop_front() {
            match self.try_send_request(pending).await {
                Ok(()) => {}
                Err((pending, e)) => {
                    warn!("Request is still throttled: {e:?}. Requeuing request.");
                    self.pending_requests_v2.push_front(pending);
                    break;
                }
            }
        }
    }

    async fn handle_internal_command(&mut self, command: Command) -> bool {
        let mut should_exit = false;
        match command {
            Command::SendHttpRequestV2 { request, stream_tx, response_tx } => {
                info!(
                    "Processing SendHttpRequestV2: method: {}, has_body: {}",
                    request.method,
                    request.body.is_some()
                );
                let request = PendingRequest { request, stream_tx, response_tx };
                if let Err((request, e)) = self.try_send_request(request).await {
                    warn!("Request throttled: {e:?}. Queueing request.");
                    self.pending_requests_v2.push_back(request);
                }
                self.process_and_flush_egress().await;
            }
            Command::CancelStream { stream_id } => {
                info!("Processing CancelStream: [{stream_id}]");
                // First remove from active_requests_v2
                let _ = self.active_requests_v2.remove(&stream_id);
                self.peer.cancel_stream(stream_id);
                self.process_and_flush_egress().await;
            }
            Command::SendStreamData { stream_id, data, fin, ack } => {
                trace!(
                    "Processing SendStreamData: [{stream_id}] (len: {}, fin: {fin})",
                    data.len()
                );
                if let Err(e) = self.peer.send_body(stream_id, data, fin, ack) {
                    error!("Failed to send body data: {e:?}");
                }
                self.process_and_flush_egress().await;
            }
            Command::Close { reason, ack } => {
                let reason_bytes = reason.as_deref().unwrap_or(b"");
                info!("Processing Close: reason={:?}", String::from_utf8_lossy(reason_bytes));
                if let Err(e) = self.peer.close(true, 0, reason_bytes) {
                    warn!("Failed to close connection: {e:?}");
                }
                self.process_and_flush_egress().await;
                self.close_ack = Some(ack);
                let _ = self
                    .client_event_tx
                    .send(Http3ClientEvent::OnDisconnected { reason: None })
                    .await;
                should_exit = true;
            }
            Command::CreateBidiStream { stream_type } => match stream_type {
                CreateBidiStreamType::ControlStream => {
                    info!("Processing CreateBidiStream: ControlStream");
                    let request = HttpRequest {
                        method: crate::api::Method::Connect,
                        uri: super::connection::CONTROL_STREAM_URI.to_string(),
                        headers: crate::api::Headers::new(),
                        body: None,
                    };
                    match self.peer.send_request_headers(&request) {
                        Ok(stream_id) => {
                            info!("Control stream created: [{stream_id}]");
                            self.peer.set_control_stream_id(stream_id);
                            let _ = self.control_stream_ready_tx.send(true);
                        }
                        Err(e) => {
                            error!("Failed to create control stream: {e:?}");
                        }
                    }
                    self.process_and_flush_egress().await;
                }
            },
            Command::SendControlMessage { message } => {
                info!("Processing SendControlMessage");
                if let Err(e) = self.peer.send_control_message(&message) {
                    error!("Failed to send control message: {e:?}");
                }
                self.process_and_flush_egress().await;
            }
            Command::ExportTlsKeyingMaterial { out_len, label, result_tx } => {
                info!("Processing ExportTlsKeyingMaterial");
                let res = self.peer.export_tls_keying_material(out_len, &label);
                let _ = result_tx.send(res);
            }
            Command::MigratePath {
                packet_sender,
                packet_receiver,
                local_addr,
                peer_addr,
                result_tx,
            } => {
                info!("ClientWorker: Initiating path migration to {local_addr:?} -> {peer_addr:?}");
                if self.candidate_path.is_some() {
                    let _ = result_tx.send(Err(Http3Error::InvalidRequest(
                        "A path migration is already in progress".to_string(),
                    )));
                } else {
                    match self.peer.probe_path(local_addr, peer_addr) {
                        Ok(_) => {
                            self.candidate_path = Some(CandidatePath {
                                sender: packet_sender,
                                receiver: packet_receiver,
                                local_addr,
                                peer_addr,
                                result_tx,
                                recv_buf: vec![0u8; UDP_RECV_BUFFER_SIZE],
                            });
                            self.flush_peer_egress().await;
                        }
                        Err(e) => {
                            warn!("Failed to probe path {local_addr:?} -> {peer_addr:?}: {e:?}");
                            let _ =
                                result_tx.send(Err(Http3Error::PathMigrationFailed(e.to_string())));
                        }
                    }
                }
            }
        }
        should_exit
    }
}

impl Drop for QuicheHttp3Client {
    fn drop(&mut self) {
        let handle = self.worker_handle.lock().ok().and_then(|mut guard| guard.take());
        drop(handle);
    }
}

/// RAII guard ensuring cancellation safety during `connect()`.
///
/// If `connect().await` is dropped mid-handshake (e.g., via `tokio::time::timeout`), normal error
/// recovery is bypassed. This guard extracts and shuts down the background worker thread on drop
/// unless `drop_needed` is explicitly set to `false` upon successful connection establishment.
struct ConnectCleanupGuard<'a> {
    worker_handle: &'a StdMutex<Option<WorkerHandle>>,
    drop_needed: bool,
}

impl<'a> Drop for ConnectCleanupGuard<'a> {
    fn drop(&mut self) {
        if self.drop_needed {
            let handle = self.worker_handle.lock().ok().and_then(|mut guard| guard.take());
            drop(handle);
        }
    }
}

#[async_trait]
impl Http3Client for QuicheHttp3Client {
    async fn migrate_path(
        &self,
        new_packet_sender: Box<dyn PacketSender>,
        new_packet_receiver: Box<dyn PacketReceiver>,
        new_local_addr: std::net::SocketAddr,
        new_peer_addr: std::net::SocketAddr,
    ) -> Result<(), Http3Error> {
        let (result_tx, result_rx) = oneshot::channel();
        self.internal_cmd_tx
            .send(Command::MigratePath {
                packet_sender: new_packet_sender,
                packet_receiver: new_packet_receiver,
                local_addr: new_local_addr,
                peer_addr: new_peer_addr,
                result_tx,
            })
            .await
            .map_err(|e| {
                error!("Failed to send MigratePath command: {e:?}");
                Http3Error::InternalError(format!("Failed to send MigratePath command: {e}"))
            })?;
        result_rx
            .await
            .unwrap_or_else(|_| Err(Http3Error::InternalError("Worker closed".to_string())))
    }
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    async fn connect(&self) -> Result<AuthStatus, Http3Error> {
        let deferred_opt = self.deferred_worker.lock().unwrap().take();
        let Some(deferred) = deferred_opt else {
            return Err(Http3Error::ConnectError(
                "Client already connected or connecting".to_string(),
            ));
        };

        let (result_tx, result_rx) = oneshot::channel();
        let internal_cmd_tx_clone = self.internal_cmd_tx.clone();

        // spawn_worker blocks the calling thread to spawn an OS thread, build a Tokio runtime,
        // and run CPU-heavy initialization (including crypto setup). We use spawn_blocking
        // to avoid stalling the async executor.
        let worker_handle = task::spawn_blocking(move || {
            WorkerHandle::spawn_worker("http3-client-v2", move || {
                let mut worker = ClientWorker::new(
                    deferred.packet_sender,
                    deferred.packet_receiver,
                    deferred.local_addr,
                    deferred.peer_addr,
                    deferred.h3_event_sender,
                    deferred.internal_cmd_rx,
                    internal_cmd_tx_clone,
                    deferred.control_stream_ready_tx,
                    deferred.auth_mode,
                    deferred.h3_event_receiver,
                    deferred.client_event_tx,
                    result_tx,
                )?;
                Ok(async move { worker.run().await })
            })
        })
        .await
        .map_err(|e| Http3Error::ConnectError(format!("Spawn task join error: {e}")))??;

        *self.worker_handle.lock().expect("mutex poisoned") = Some(worker_handle);

        let mut guard =
            ConnectCleanupGuard { worker_handle: &self.worker_handle, drop_needed: true };

        match result_rx.await {
            Ok(Ok(auth_status)) => {
                guard.drop_needed = false;
                Ok(auth_status)
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err(Http3Error::ConnectError(
                "Worker panicked or closed during handshake".to_string(),
            )),
        }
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
        let (tx, rx) = oneshot::channel();
        self.internal_cmd_tx
            .send(Command::Close { reason: reason.map(|r| r.to_vec()), ack: tx })
            .await
            .map_err(|e| {
                error!("Failed to send Close command: {e:?}");
                Http3Error::ProtocolSpecificError(quiche::Error::Done.to_string())
            })?;
        let _ = rx.await;
        Ok(())
    }

    async fn send_request(&self, request: HttpRequest) -> Result<HttpResponse, Http3Error> {
        if request.method == crate::api::Method::Connect {
            return Err(Http3Error::InvalidRequest(
                "Method CONNECT is for internal use only".to_string(),
            ));
        }

        let (stream_tx, stream_rx) = oneshot::channel();
        let (response_tx, response_rx) = oneshot::channel();

        self.internal_cmd_tx
            .send(Command::SendHttpRequestV2 { request, stream_tx, response_tx })
            .await
            .map_err(|e| {
                error!("Failed to send HttpRequest (V2): {e:?}");
                Http3Error::InternalError(format!("Failed to send HttpRequest: {e}"))
            })?;

        let stream_id = stream_rx.await.map_err(|e| {
            error!("Failed to receive stream ID: {e:?}");
            Http3Error::InternalError(format!("Failed to receive stream ID: {e}"))
        })??;

        struct ResponseReceiver {
            stream_id: u64,
            internal_cmd_tx: mpsc::Sender<Command>,
            rx: oneshot::Receiver<Result<HttpResponse, Http3Error>>,
            completed: bool,
        }

        impl std::future::Future for ResponseReceiver {
            type Output = Result<HttpResponse, Http3Error>;
            fn poll(
                mut self: std::pin::Pin<&mut Self>,
                cx: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Self::Output> {
                let res = std::pin::Pin::new(&mut self.rx).poll(cx);
                if res.is_ready() {
                    self.completed = true;
                }
                res.map(|res| {
                    res.unwrap_or_else(|_| {
                        Err(Http3Error::InternalError("Response channel closed".to_string()))
                    })
                })
            }
        }

        impl Drop for ResponseReceiver {
            fn drop(&mut self) {
                if !self.completed {
                    let _ = self
                        .internal_cmd_tx
                        .try_send(Command::CancelStream { stream_id: self.stream_id });
                }
            }
        }

        let receiver = ResponseReceiver {
            stream_id,
            internal_cmd_tx: self.internal_cmd_tx.clone(),
            rx: response_rx,
            completed: false,
        };

        receiver.await
    }

    async fn next_event(&self) -> Option<Http3ClientEvent> {
        let mut receiver = self.client_event_rx.lock().await;
        receiver.recv().await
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
