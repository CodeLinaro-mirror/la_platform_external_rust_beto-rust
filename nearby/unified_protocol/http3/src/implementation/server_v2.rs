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
use super::connection::{ConnectionState, QuicheHttp3Connection};

use super::connection::Http3ConnectionEvent;
use super::{
    WorkerHandle, MAX_BATCH_SIZE, MAX_CONCURRENT_STREAM_SIZE, QUICHE_ACTIVE_CONNECTION_ID_LIMIT,
    QUICHE_IDLE_TIMEOUT_MS, QUICHE_MAX_INCOMING_BUFFER_SIZE, QUICHE_PING_INTERVAL_MS,
    QUICHE_UDP_PAYLOAD_SIZE, STREAM_CHUNK_SIZE, UDP_RECV_BUFFER_SIZE,
};
use crate::v2::{
    Http3Server, Http3ServerEvent, HttpResponder, PeerConnection, PeerConnectionEvent,
};
use crate::{
    AuthMode, ConnectionID, Http3Error, HttpResponse, PacketReceiver, PacketSender, PeerInfo,
};
use async_trait::async_trait;
use log::{debug, error, info, trace, warn};
use rand::Rng;
use std::collections::{hash_map, HashMap, HashSet, VecDeque};
use std::future;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::sync::{mpsc, oneshot, watch, Mutex};

type PacketReturnTx = mpsc::Sender<Vec<u8>>;

/// An incoming UDP packet received from the network.
///
/// `buffer` is a pre-allocated chunk of memory (with capacity `UDP_RECV_BUFFER_SIZE`)
/// recycled through `return_tx` to avoid per-packet heap allocations.
/// `len` is the actual number of valid received payload bytes from `recv_from`.
struct IncomingPacket {
    buffer: Vec<u8>,
    len: usize,
    peer_addr: SocketAddr,
    local_addr: SocketAddr,
    return_tx: PacketReturnTx,
}

// Per RFC 9000 section 7.2, an Initial packet's dcid from a new client must be
// at least 8 bytes in length. We use the first 8 bytes of dcid as new connection
// ID to identify the client.
// This is helpful to identify 0-RTT packets. In 0-RTT handshake, 0-RTT packets
// are followed after the Initial packet with the same dcid. With this function, we
// know which 0-RTT packets belong to which client.
const CONN_ID_LEN: usize = 8;
const CHANNEL_SIZE: usize = 100;

#[derive(Debug)]
struct PendingResponse {
    peer_info: PeerInfo,
    stream_id: u64,
    response: HttpResponse,
}

fn get_conn_id(hdr: &quiche::Header) -> Result<ConnectionID, Http3Error> {
    if let Some(v) = hdr.dcid.as_ref().get(0..CONN_ID_LEN) {
        return Ok(v.to_vec());
    }
    Err(Http3Error::InvalidConnectionID)
}

fn new_scid() -> [u8; CONN_ID_LEN] {
    let mut scid = [0u8; CONN_ID_LEN];
    rand::thread_rng().fill(&mut scid);
    scid
}

#[allow(unused_variables)]
fn create_quiche_config(auth_mode: &AuthMode) -> Result<quiche::Config, Http3Error> {
    let mut quiche_config = auth::create_server_quiche_config(auth_mode)?;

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
    quiche_config.enable_early_data();

    Ok(quiche_config)
}

struct ConnectionManager {
    clients: HashMap<ConnectionID, QuicheHttp3Connection>,
    cid_to_primary: HashMap<ConnectionID, ConnectionID>,
    config: quiche::Config,
    auth_mode: AuthMode,
}

impl ConnectionManager {
    #[allow(clippy::too_many_arguments)]
    fn new(config: quiche::Config, auth_mode: AuthMode) -> Result<ConnectionManager, Http3Error> {
        Ok(ConnectionManager {
            clients: HashMap::new(),
            cid_to_primary: HashMap::new(),
            config,
            auth_mode,
        })
    }

    fn get_or_create(
        &mut self,
        hdr: &quiche::Header,
        peer: SocketAddr,
        local: SocketAddr,
        h3_event_sender: &mpsc::Sender<Http3ConnectionEvent>,
    ) -> Result<&mut QuicheHttp3Connection, Http3Error> {
        let conn_id = get_conn_id(hdr)?;
        let primary_id = if let Some(primary) = self.cid_to_primary.get(&conn_id) {
            primary.clone()
        } else if self.clients.contains_key(&conn_id) {
            conn_id.clone()
        } else {
            if hdr.ty != quiche::Type::Initial {
                debug!("Packet is not Initial for unknown CID: {conn_id:?}");
                return Err(Http3Error::InvalidConnectionID);
            }
            if !quiche::version_is_supported(hdr.version) {
                debug!("Protocol version not supported");
                return Err(Http3Error::InvalidConnectionID);
            }
            let conn = quiche::accept(
                &quiche::ConnectionId::from_ref(&conn_id),
                None, /* odcid */
                local,
                peer,
                &mut self.config,
            )?;
            let (state_tx, _state_rx) = watch::channel(ConnectionState::Connecting);
            let client = QuicheHttp3Connection::new(
                conn,
                local,
                peer,
                conn_id.clone(),
                h3_event_sender.clone(),
                true,
                state_tx,
                self.auth_mode.clone(),
            );
            info!("New client: {client:?}");
            let _ = self.cid_to_primary.insert(conn_id.clone(), conn_id.clone());
            let _ = self.clients.insert(conn_id.clone(), client);
            conn_id
        };

        self.clients.get_mut(&primary_id).ok_or(Http3Error::InvalidConnectionID)
    }

    fn replenish_scids(&mut self, primary_id: &ConnectionID) {
        if let Some(client) = self.clients.get_mut(primary_id) {
            while client.scids_left() > 0 {
                let scid = new_scid();
                let reset_token = rand::random::<u128>();
                if client
                    .new_scid(&quiche::ConnectionId::from_ref(&scid), reset_token, false)
                    .is_ok()
                {
                    debug!("Issued new SCID {scid:?} for connection {primary_id:?}");
                    let _ = self.cid_to_primary.insert(scid.to_vec(), primary_id.clone());
                } else {
                    break;
                }
            }
        }
    }

    fn get_mut(&mut self, id: &[u8]) -> Option<&mut QuicheHttp3Connection> {
        let primary = self.cid_to_primary.get(id).map(|p| p.as_slice()).unwrap_or(id);
        self.clients.get_mut(primary)
    }

    fn iter_mut(&mut self) -> hash_map::IterMut<'_, ConnectionID, QuicheHttp3Connection> {
        self.clients.iter_mut()
    }

    fn remove_scid(&mut self, scid: &[u8]) {
        let _ = self.cid_to_primary.remove(scid);
    }

    fn remove(&mut self, id: &[u8]) -> Option<QuicheHttp3Connection> {
        self.cid_to_primary.retain(|_, primary| primary.as_slice() != id);
        self.clients.remove(id)
    }

    fn has_connection_for_hdr(&self, hdr: &quiche::Header) -> bool {
        if let Ok(conn_id) = get_conn_id(hdr) {
            let primary = self.cid_to_primary.get(&conn_id).unwrap_or(&conn_id);
            self.clients.contains_key(primary)
        } else {
            false
        }
    }

    fn get_local_addr_for_hdr(&self, hdr: &quiche::Header) -> Option<SocketAddr> {
        if let Ok(conn_id) = get_conn_id(hdr) {
            let primary = self.cid_to_primary.get(&conn_id).unwrap_or(&conn_id);
            self.clients.get(primary).map(|c| c.local_addr())
        } else {
            None
        }
    }

    fn values(&self) -> hash_map::Values<'_, ConnectionID, QuicheHttp3Connection> {
        self.clients.values()
    }
}

pub(crate) struct QuicheHttp3Server {
    _worker_handle: WorkerHandle,
    internal_cmd_tx: mpsc::Sender<Command>,
    server_event_rx: Arc<Mutex<mpsc::Receiver<Http3ServerEvent>>>,
}

struct QuichePeerConnection {
    peer_info: PeerInfo,
    rx: tokio::sync::Mutex<mpsc::Receiver<PeerConnectionEvent>>,
    internal_cmd_tx: mpsc::Sender<Command>,
}

#[async_trait]
impl PeerConnection for QuichePeerConnection {
    fn peer_info(&self) -> &PeerInfo {
        &self.peer_info
    }

    async fn next_event(&self) -> Option<PeerConnectionEvent> {
        let mut rx = self.rx.lock().await;
        rx.recv().await
    }

    async fn send_control_message(&self, message: &[u8]) -> Result<(), Http3Error> {
        if message.len() > crate::implementation::MAX_CONTROL_MESSAGE_SIZE {
            return Err(Http3Error::InvalidRequest(format!(
                "Control message size {} exceeds maximum allowed size {}",
                message.len(),
                crate::implementation::MAX_CONTROL_MESSAGE_SIZE
            )));
        }

        self.internal_cmd_tx
            .send(Command::SendControlMessage {
                peer_info: self.peer_info.clone(),
                message: message.to_vec(),
            })
            .await
            .map_err(|e| {
                Http3Error::InternalError(format!("Failed to send SendControlMessage command: {e}"))
            })
    }

    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, Http3Error> {
        let (result_tx, result_rx) = oneshot::channel();
        self.internal_cmd_tx
            .send(Command::ExportTlsKeyingMaterial {
                peer_info: self.peer_info.clone(),
                out_len,
                label: label.to_string(),
                result_tx,
            })
            .await
            .map_err(|e| {
                Http3Error::InternalError(format!(
                    "Failed to send ExportTlsKeyingMaterial command: {e}"
                ))
            })?;
        result_rx
            .await
            .unwrap_or_else(|_| Err(Http3Error::InternalError("Worker closed".to_string())))
    }
}

struct QuicheHttpResponder {
    peer_info: PeerInfo,
    stream_id: u64,
    internal_cmd_tx: mpsc::Sender<Command>,
    completed: bool,
}

#[async_trait]
impl HttpResponder for QuicheHttpResponder {
    async fn respond(mut self: Box<Self>, response: HttpResponse) -> Result<(), Http3Error> {
        self.completed = true;
        self.internal_cmd_tx
            .send(Command::SendHttpResponse {
                peer_info: self.peer_info.clone(),
                stream_id: self.stream_id,
                response,
            })
            .await
            .map_err(|e| Http3Error::InternalError(format!("Failed to send response command: {e}")))
    }
}

impl Drop for QuicheHttpResponder {
    fn drop(&mut self) {
        if !self.completed {
            let _ = self.internal_cmd_tx.try_send(Command::CancelStream {
                peer_info: self.peer_info.clone(),
                stream_id: self.stream_id,
            });
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PacketIoState {
    Active,
    Draining,
}

struct RegisteredPacketIo {
    sender: Arc<dyn PacketSender>,
    abort_handle: tokio::task::AbortHandle,
    state: PacketIoState,
}

struct ServerWorker {
    packet_ios: HashMap<SocketAddr, RegisteredPacketIo>,
    incoming_packet_rx: mpsc::Receiver<IncomingPacket>,
    incoming_packet_tx: mpsc::Sender<IncomingPacket>,
    clients: ConnectionManager,
    internal_cmd_rx: mpsc::Receiver<Command>,
    internal_cmd_tx: mpsc::Sender<Command>,
    egress_buffer: Vec<u8>,
    h3_event_sender: mpsc::Sender<Http3ConnectionEvent>,
    pending_responses: HashMap<ConnectionID, VecDeque<PendingResponse>>,
    server_event_tx: mpsc::Sender<Http3ServerEvent>,
    h3_event_receiver: mpsc::Receiver<Http3ConnectionEvent>,
    peer_channels: HashMap<ConnectionID, mpsc::Sender<PeerConnectionEvent>>,
}

impl Drop for ServerWorker {
    fn drop(&mut self) {
        for packet_io in self.packet_ios.values() {
            packet_io.abort_handle.abort();
        }
    }
}

impl QuicheHttp3Server {
    pub(crate) fn new(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        auth_mode: AuthMode,
    ) -> Result<Self, Http3Error> {
        let (h3_event_sender, h3_event_receiver) = mpsc::channel(CHANNEL_SIZE);
        let (internal_cmd_tx, internal_cmd_rx) = mpsc::channel(CHANNEL_SIZE);
        let (server_event_tx, server_event_rx) = mpsc::channel(CHANNEL_SIZE);

        let internal_cmd_tx_clone = internal_cmd_tx.clone();
        let worker_handle = WorkerHandle::spawn_worker("http3-server-v2", move || {
            let mut worker = ServerWorker::new(
                packet_sender,
                packet_receiver,
                local_addr,
                h3_event_sender,
                internal_cmd_rx,
                internal_cmd_tx_clone,
                auth_mode,
                h3_event_receiver,
                server_event_tx,
            )?;
            Ok(async move { worker.run().await })
        })?;

        Ok(Self {
            _worker_handle: worker_handle,
            internal_cmd_tx,
            server_event_rx: Arc::new(Mutex::new(server_event_rx)),
        })
    }
}

/// Internal commands used by the HTTP/3 server worker.
enum Command {
    /// Send an HTTP response.
    SendHttpResponse { peer_info: PeerInfo, stream_id: u64, response: HttpResponse },
    /// Cancel a stream when the responder is dropped.
    CancelStream { peer_info: PeerInfo, stream_id: u64 },
    /// Send stream data.
    SendStreamData {
        connection_id: ConnectionID,
        stream_id: u64,
        data: Vec<u8>,
        fin: bool,
        ack: Option<oneshot::Sender<()>>,
    },
    /// Send a control message.
    SendControlMessage { peer_info: PeerInfo, message: Vec<u8> },
    /// Close all connections.
    CloseAll { reason: Option<Vec<u8>> },
    /// Export TLS keying material.
    ExportTlsKeyingMaterial {
        peer_info: PeerInfo,
        out_len: usize,
        label: String,
        result_tx: oneshot::Sender<Result<Vec<u8>, Http3Error>>,
    },
    /// Register a new packet I/O channel.
    AddPacketIO {
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        result_tx: oneshot::Sender<Result<(), Http3Error>>,
    },
    /// Deregister a packet I/O channel.
    RemovePacketIO { local_addr: SocketAddr, result_tx: oneshot::Sender<Result<(), Http3Error>> },
}

fn spawn_body_reader_task(
    mut reader: crate::api::BodyReader,
    connection_id: ConnectionID,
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
                            connection_id,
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
                                connection_id: connection_id.clone(),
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
                            connection_id,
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

/// Spawns a dedicated background task that reads incoming packets from `packet_receiver`
/// and forwards them to `ServerWorker` via `incoming_packet_tx`.
///
/// # Zero-Copy & Buffer Pool Mechanism
/// To eliminate per-packet heap allocations in high-throughput streams:
/// - A bounded channel (`return_tx`/`return_rx`) is initialized with `MAX_BATCH_SIZE` pre-allocated
///   buffers of size `UDP_RECV_BUFFER_SIZE`.
/// - On each iteration, the task grabs an existing buffer from `return_rx` (or allocates one on demand
///   if the pool is temporarily exhausted under burst traffic, automatically scaling up).
/// - The received payload is read directly into this buffer and transferred by value to `ServerWorker`
///   inside `IncomingPacket` (zero payload copy).
/// - Once `ServerWorker` finishes processing the packet, it sends the buffer back via `packet.return_tx`
///   for immediate reuse.
fn spawn_receiver_task(
    packet_receiver: Box<dyn PacketReceiver>,
    local_addr: SocketAddr,
    incoming_packet_tx: mpsc::Sender<IncomingPacket>,
) -> tokio::task::AbortHandle {
    let (return_tx, mut return_rx) = mpsc::channel(MAX_BATCH_SIZE);
    for _ in 0..MAX_BATCH_SIZE {
        let _ = return_tx.try_send(vec![0u8; UDP_RECV_BUFFER_SIZE]);
    }
    let task = tokio::spawn(async move {
        loop {
            let mut buf = return_rx.try_recv().unwrap_or_else(|_| vec![0u8; UDP_RECV_BUFFER_SIZE]);
            buf.resize(UDP_RECV_BUFFER_SIZE, 0);
            match packet_receiver.recv_from(&mut buf).await {
                Ok((len, peer_addr)) => {
                    let rtx = return_tx.clone();
                    let packet =
                        IncomingPacket { buffer: buf, len, peer_addr, local_addr, return_tx: rtx };
                    if incoming_packet_tx.send(packet).await.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    warn!("Server packet I/O {local_addr:?} receiver error: {e:?}");
                    break;
                }
            }
        }
    });
    task.abort_handle()
}

impl ServerWorker {
    #[allow(clippy::too_many_arguments)]
    fn new(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        h3_event_sender: mpsc::Sender<Http3ConnectionEvent>,
        internal_cmd_rx: mpsc::Receiver<Command>,
        internal_cmd_tx: mpsc::Sender<Command>,
        auth_mode: AuthMode,
        h3_event_receiver: mpsc::Receiver<Http3ConnectionEvent>,
        server_event_tx: mpsc::Sender<Http3ServerEvent>,
    ) -> Result<Self, Http3Error> {
        let clients = ConnectionManager::new(create_quiche_config(&auth_mode)?, auth_mode)?;
        let mut packet_ios = HashMap::new();
        let (incoming_packet_tx, incoming_packet_rx) = mpsc::channel(CHANNEL_SIZE * 10);

        let handle = spawn_receiver_task(packet_receiver, local_addr, incoming_packet_tx.clone());
        let _ = packet_ios.insert(
            local_addr,
            RegisteredPacketIo {
                sender: Arc::from(packet_sender),
                abort_handle: handle,
                state: PacketIoState::Active,
            },
        );

        Ok(Self {
            packet_ios,
            incoming_packet_rx,
            incoming_packet_tx,
            clients,
            internal_cmd_rx,
            internal_cmd_tx,
            egress_buffer: vec![0; UDP_RECV_BUFFER_SIZE],
            h3_event_sender,
            pending_responses: HashMap::new(),
            server_event_tx,
            h3_event_receiver,
            peer_channels: HashMap::new(),
        })
    }

    async fn run(&mut self) {
        let mut ping_interval =
            tokio::time::interval(std::time::Duration::from_millis(QUICHE_PING_INTERVAL_MS));
        ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = ping_interval.tick() => {
                    let mut modified_clients = Vec::new();
                    for (conn_id, client) in self.clients.iter_mut() {
                        if client.is_established() {
                            if let Err(e) = client.send_ping() {
                                warn!("Failed to send ping to client {conn_id:?}: {e:?}");
                            }
                            modified_clients.push(conn_id.clone());
                        }
                    }
                    for conn_id in modified_clients {
                        self.process_and_flush_egress(&conn_id).await;
                    }
                }
                // Selects the earliest timeout among all clients.
                _ = async {
                    let min_peer_timeout = self.clients.values().filter_map(|c| c.timeout()).min();
                    if let Some(timeout) = min_peer_timeout {
                        tokio::time::sleep(timeout).await
                    } else {
                        future::pending().await
                    }
                } => {
                    self.handle_timeout().await;
                }
                 incoming = self.incoming_packet_rx.recv() => {
                    match incoming {
                        Some(mut packet) => {
                            let mut conn_ids_to_flush = HashSet::new();
                            if let Some(pkt_data) = packet.buffer.get_mut(..packet.len) {
                                if let Ok(Some(conn_id)) = self
                                    .handle_incoming_packet(pkt_data, packet.peer_addr, packet.local_addr)
                                    .await
                                {
                                    let _ = conn_ids_to_flush.insert(conn_id);
                                }
                            }
                            let _ = packet.return_tx.try_send(packet.buffer);

                            let mut batch_count = 1;
                            while batch_count < MAX_BATCH_SIZE {
                                match self.incoming_packet_rx.try_recv() {
                                    Ok(mut b_packet) => {
                                        batch_count += 1;
                                        if let Some(p_data) = b_packet.buffer.get_mut(..b_packet.len) {
                                            if let Ok(Some(c_id)) = self
                                                .handle_incoming_packet(
                                                    p_data,
                                                    b_packet.peer_addr,
                                                    b_packet.local_addr,
                                                )
                                                .await
                                            {
                                                let _ = conn_ids_to_flush.insert(c_id);
                                            }
                                        }
                                        let _ = b_packet.return_tx.try_send(b_packet.buffer);
                                    }
                                    Err(_) => break,
                                }
                            }

                            for conn_id in conn_ids_to_flush {
                                self.retry_pending_responses(&conn_id).await;
                                self.process_and_flush_egress(&conn_id).await;
                            }
                        }
                        None => {
                            warn!("Incoming packet channel closed.");
                            break;
                        }
                    }
                }
                command = self.internal_cmd_rx.recv() => {
                    match command {
                        Some(cmd) => self.handle_internal_command(cmd).await,
                        None => {
                            warn!("Command channel closed, shutting down server worker.");
                            break;
                        }
                    }
                }
                Some(_event) = async {
                    return self.h3_event_receiver.recv().await;
                } => {
                    self.handle_connection_event(_event).await;
                }
            }
        }
    }

    async fn handle_connection_event(&mut self, event: Http3ConnectionEvent) {
        match event {
            Http3ConnectionEvent::OnConnected { peer_info, auth_status } => {
                let (tx, rx) = mpsc::channel(CHANNEL_SIZE);
                let _ = self.peer_channels.insert(peer_info.connection_id.clone(), tx);

                let peer_connection = QuichePeerConnection {
                    peer_info: peer_info.clone(),
                    rx: tokio::sync::Mutex::new(rx),
                    internal_cmd_tx: self.internal_cmd_tx.clone(),
                };

                let server_event = Http3ServerEvent::OnPeerConnected {
                    peer_connection: Box::new(peer_connection),
                    auth_status,
                };
                let _ = self.server_event_tx.send(server_event).await;
            }
            Http3ConnectionEvent::OnDisconnected { peer_info, reason } => {
                let local_addr =
                    self.clients.get_mut(&peer_info.connection_id).map(|c| c.local_addr());
                if let Some(tx) = self.peer_channels.remove(&peer_info.connection_id) {
                    let _ = tx
                        .send(PeerConnectionEvent::OnDisconnected { reason: reason.clone() })
                        .await;
                }
                let server_event = Http3ServerEvent::OnPeerDisconnected {
                    peer_info: peer_info.clone(),
                    reason: reason.clone(),
                };
                let _ = self.server_event_tx.send(server_event).await;
                if let Some(addr) = local_addr {
                    self.maybe_cleanup_draining_packet_io(addr);
                }
            }
            Http3ConnectionEvent::OnRequestReceived {
                peer_info,
                stream_id,
                method,
                uri,
                headers,
                body_reader,
            } => {
                if let Some(tx) = self.peer_channels.get(&peer_info.connection_id) {
                    let request = crate::api::HttpRequest {
                        method,
                        uri,
                        headers,
                        body: body_reader.map(crate::api::Content::File),
                    };
                    let responder = Box::new(QuicheHttpResponder {
                        peer_info: peer_info.clone(),
                        stream_id,
                        internal_cmd_tx: self.internal_cmd_tx.clone(),
                        completed: false,
                    });
                    let _ = tx.send(PeerConnectionEvent::Request { request, responder }).await;
                }
            }
            Http3ConnectionEvent::OnControlMessageReceived { peer_info, message } => {
                if let Some(tx) = self.peer_channels.get(&peer_info.connection_id) {
                    let _ = tx.send(PeerConnectionEvent::ControlMessageReceived(message)).await;
                }
            }
            _ => {}
        }
    }

    async fn process_and_flush_egress(&mut self, connection_id: &ConnectionID) {
        self.clients.replenish_scids(connection_id);
        let ServerWorker { clients, egress_buffer, packet_ios, .. } = self;
        if let Some(client) = clients.get_mut(connection_id) {
            if let Err(e) = client.process_pending_writes() {
                warn!("Failed to resume writes: {e:?}");
            }
            while let Ok((v, send_info)) = client.flush_egress(egress_buffer) {
                let sender = if let Some(s) = packet_ios.get(&send_info.from) {
                    s.sender.clone()
                } else if let Some(s) = packet_ios.get(&client.local_addr()) {
                    s.sender.clone()
                } else {
                    warn!("No sender available for egress: {send_info:?}");
                    break;
                };

                trace!(
                    "Sending {} bytes to client {} from {}",
                    v.len(),
                    send_info.to,
                    send_info.from
                );
                if let Err(e) = sender.send_to(v, send_info.to).await {
                    warn!("Failed to send packet to {:?}: {:?}", send_info.to, e);
                    break;
                }
            }
        }
    }

    async fn handle_timeout(&mut self) {
        let mut connection_ids = Vec::new();
        let mut closed_connections = Vec::new();
        for (conn_id, client) in self.clients.iter_mut() {
            client.on_timeout().await;
            if client.is_closed() {
                closed_connections.push((conn_id.clone(), client.local_addr()));
            } else {
                connection_ids.push(conn_id.clone());
            }
        }

        for (conn_id, local_addr) in closed_connections {
            debug!("Removing closed connection: {conn_id:?}");
            let _ = self.clients.remove(&conn_id);
            let _ = self.pending_responses.remove(&conn_id);
            self.maybe_cleanup_draining_packet_io(local_addr);
        }
        for connection_id in connection_ids {
            self.process_and_flush_egress(&connection_id).await;
        }
    }

    async fn handle_incoming_packet(
        &mut self,
        pkt_buf: &mut [u8],
        peer: SocketAddr,
        local: SocketAddr,
    ) -> Result<Option<ConnectionID>, Http3Error> {
        trace!("Got {} bytes from {peer} on local {local}", pkt_buf.len());

        let hdr = quiche::Header::from_slice(pkt_buf, CONN_ID_LEN).map_err(|e| {
            debug!("Failed to parse QUIC header: {e:?}");
            Http3Error::from(e)
        })?;

        trace!("Got QUIC packet: {hdr:?}");

        // If the packet I/O is draining, reject new connections and migration attempts.
        if let Some(packet_io) = self.packet_ios.get(&local) {
            if packet_io.state == PacketIoState::Draining {
                if hdr.ty == quiche::Type::Initial && !self.clients.has_connection_for_hdr(&hdr) {
                    debug!("Rejecting new Initial packet on draining packet I/O {local:?}");
                    return Ok(None);
                }
                if let Some(current_local) = self.clients.get_local_addr_for_hdr(&hdr) {
                    if current_local != local {
                        debug!("Rejecting migration attempt to draining packet I/O {local:?}");
                        return Ok(None);
                    }
                }
            }
        } else {
            return Ok(None);
        }

        let event_sender = self.h3_event_sender.clone();

        let client = self.clients.get_or_create(&hdr, peer, local, &event_sender).map_err(|e| {
            debug!("Failed to get client by hdr {hdr:?}: {e}");
            e
        })?;

        let connection_id = client.connection_id().clone();
        let recv_info = quiche::RecvInfo { from: peer, to: local };
        client.process_packet_with_info(pkt_buf, recv_info).await.map_err(|e| {
            debug!("Failed to process QUIC packet: {e}");
            e
        })?;

        let mut retired_scids = Vec::new();
        while let Some(scid) = client.retired_scid_next() {
            retired_scids.push(scid);
        }

        let mut old_paths_to_cleanup = Vec::new();
        while let Some(path_ev) = client.pop_path_event() {
            debug!("ServerWorker: client {connection_id:?} path_ev: {path_ev:?}");
            match path_ev {
                quiche::PathEvent::PeerMigrated(new_local, new_peer) => {
                    info!(
                        "ServerWorker: Client {connection_id:?} peer migrated to local {new_local:?}, peer {new_peer:?}"
                    );
                    let old_local = client.local_addr();
                    client.set_local_addr(new_local);
                    client.set_remote_addr(new_peer);
                    old_paths_to_cleanup.push(old_local);
                    if let Some(tx) = self.peer_channels.get(&connection_id) {
                        let _ = tx
                            .send(PeerConnectionEvent::PathEvent(
                                crate::api::v2::PathEvent::PeerMigrated {
                                    local_addr: new_local,
                                    peer_addr: new_peer,
                                },
                            ))
                            .await;
                    }
                }
                quiche::PathEvent::FailedValidation(new_local, new_peer) => {
                    warn!(
                        "ServerWorker: Client {connection_id:?} path validation failed for local {new_local:?}, peer {new_peer:?}"
                    );
                    old_paths_to_cleanup.push(new_local);
                    if let Some(tx) = self.peer_channels.get(&connection_id) {
                        let _ = tx
                            .send(PeerConnectionEvent::PathEvent(
                                crate::api::v2::PathEvent::FailedValidation {
                                    local_addr: new_local,
                                    peer_addr: new_peer,
                                },
                            ))
                            .await;
                    }
                }
                _ => {}
            }
        }

        for scid in retired_scids {
            self.clients.remove_scid(&scid);
        }

        for old_local in old_paths_to_cleanup {
            self.maybe_cleanup_draining_packet_io(old_local);
        }

        Ok(Some(connection_id))
    }

    /// Attempts to send an HTTP response.
    /// Returns `Err((PendingResponse, Http3Error))` if the response is throttled and needs to be queued.
    async fn try_send_response(
        &mut self,
        pending: PendingResponse,
    ) -> Result<(), (PendingResponse, Http3Error)> {
        let stream_id = pending.stream_id;

        let send_result =
            if let Some(client) = self.clients.get_mut(&pending.peer_info.connection_id) {
                client.send_response_headers(stream_id, &pending.response)
            } else {
                Err(Http3Error::InvalidConnectionID)
            };

        match send_result {
            Ok(_) => {
                if let Some(body) = pending.response.body {
                    match body {
                        crate::api::Content::Bytes(data) => {
                            if let Some(client) =
                                self.clients.get_mut(&pending.peer_info.connection_id)
                            {
                                if let Err(e) = client.send_body(stream_id, data, true, None) {
                                    error!("Failed to send body data: {e:?}");
                                }
                            }
                        }
                        crate::api::Content::File(reader) => {
                            spawn_body_reader_task(
                                reader,
                                pending.peer_info.connection_id,
                                stream_id,
                                self.internal_cmd_tx.clone(),
                            );
                        }
                    }
                }
                Ok(())
            }
            Err(e @ (Http3Error::StreamBlocked | Http3Error::StreamLimit)) => Err((pending, e)),
            Err(e) => {
                warn!("Failed to send HTTP response: {e:?}");
                Ok(())
            }
        }
    }

    /// Attempts to send the pending HTTP responses in the queue for the specified connection.
    async fn retry_pending_responses(&mut self, target_conn_id: &ConnectionID) {
        let Some(mut queue) = self.pending_responses.remove(target_conn_id) else {
            return;
        };

        let mut still_pending = VecDeque::new();

        while let Some(pending) = queue.pop_front() {
            match self.try_send_response(pending).await {
                Ok(()) => {}
                Err((pending, e)) => {
                    warn!("Response is still throttled: {e:?}. Requeuing response.");
                    still_pending.push_back(pending);
                }
            }
        }
        if !still_pending.is_empty() {
            let _ = self.pending_responses.insert(target_conn_id.clone(), still_pending);
        }
    }

    async fn handle_internal_command(&mut self, command: Command) {
        trace!("handle_internal_command");
        match command {
            Command::SendHttpResponse { peer_info, stream_id, response } => {
                info!(
                    "Processing SendHttpResponse: [{stream_id}], status: {}, has_body: {}",
                    response.status,
                    response.body.is_some()
                );
                let connection_id = peer_info.connection_id.clone();
                let response = PendingResponse { peer_info, stream_id, response };
                if let Err((response, e)) = self.try_send_response(response).await {
                    warn!("Response throttled: {e:?}. Queueing response.");
                    self.pending_responses
                        .entry(response.peer_info.connection_id.clone())
                        .or_default()
                        .push_back(response);
                }
                self.process_and_flush_egress(&connection_id).await;
            }
            Command::CancelStream { peer_info, stream_id } => {
                info!("Processing CancelStream: [{stream_id}]");
                if let Some(client) = self.clients.get_mut(&peer_info.connection_id) {
                    client.cancel_stream(stream_id);
                    self.process_and_flush_egress(&peer_info.connection_id).await;
                } else {
                    warn!("No client found for connection_id {:?}", peer_info.connection_id);
                }
            }
            Command::SendStreamData { connection_id, stream_id, data, fin, ack } => {
                trace!(
                    "Processing SendStreamData: [{stream_id}] (len: {}, fin: {fin})",
                    data.len()
                );
                if let Some(client) = self.clients.get_mut(&connection_id) {
                    if let Err(e) = client.send_body(stream_id, data, fin, ack) {
                        error!("Failed to send body data: {e:?}");
                    }
                    self.process_and_flush_egress(&connection_id).await;
                } else {
                    warn!("No client found for connection_id {connection_id:?}");
                }
            }
            Command::SendControlMessage { peer_info, message } => {
                info!("Processing SendControlMessage for connection {:?}", peer_info.connection_id);
                let connection_id = peer_info.connection_id.clone();
                if let Some(client) = self.clients.get_mut(&connection_id) {
                    if let Err(e) = client.send_control_message(&message) {
                        error!("Failed to send control message: {e:?}");
                    }
                    self.process_and_flush_egress(&connection_id).await;
                } else {
                    warn!("No client found for connection_id {connection_id:?}");
                }
            }
            Command::CloseAll { reason } => {
                info!(
                    "Processing CloseAll: reason={:?}",
                    reason.as_deref().map(String::from_utf8_lossy)
                );
                let reason_bytes = reason.as_deref().unwrap_or(b"");
                let mut connection_ids = Vec::new();
                for (conn_id, client) in self.clients.iter_mut() {
                    if let Err(e) = client.close(true, 0, reason_bytes) {
                        warn!("Failed to close connection {conn_id:?}: {e:?}");
                    }
                    connection_ids.push(conn_id.clone());
                }

                for connection_id in connection_ids {
                    self.process_and_flush_egress(&connection_id).await;
                }
            }
            Command::ExportTlsKeyingMaterial { peer_info, out_len, label, result_tx } => {
                info!("Processing ExportTlsKeyingMaterial");
                let res = if let Some(client) = self.clients.get_mut(&peer_info.connection_id) {
                    client.export_tls_keying_material(out_len, &label)
                } else {
                    Err(Http3Error::InvalidConnectionID)
                };
                let _ = result_tx.send(res);
            }
            Command::AddPacketIO { packet_sender, packet_receiver, local_addr, result_tx } => {
                info!("ServerWorker: Adding packet I/O for local_addr {local_addr:?}");
                let handle = spawn_receiver_task(
                    packet_receiver,
                    local_addr,
                    self.incoming_packet_tx.clone(),
                );
                if let Some(old) = self.packet_ios.insert(
                    local_addr,
                    RegisteredPacketIo {
                        sender: Arc::from(packet_sender),
                        abort_handle: handle,
                        state: PacketIoState::Active,
                    },
                ) {
                    old.abort_handle.abort();
                }
                let _ = result_tx.send(Ok(()));
            }
            Command::RemovePacketIO { local_addr, result_tx } => {
                info!("ServerWorker: Removing packet I/O for local_addr {local_addr:?}");
                if let Some(packet_io) = self.packet_ios.get_mut(&local_addr) {
                    packet_io.state = PacketIoState::Draining;
                    self.maybe_cleanup_draining_packet_io(local_addr);
                    let _ = result_tx.send(Ok(()));
                } else {
                    let _ = result_tx.send(Err(Http3Error::InvalidRequest(format!(
                        "Packet I/O {local_addr:?} is not registered"
                    ))));
                }
            }
        }
    }

    fn maybe_cleanup_draining_packet_io(&mut self, local_addr: SocketAddr) {
        let is_draining = self
            .packet_ios
            .get(&local_addr)
            .map(|s| s.state == PacketIoState::Draining)
            .unwrap_or(false);

        if is_draining {
            let active_conns = self
                .clients
                .values()
                .filter(|c| c.local_addr() == local_addr && !c.is_closed())
                .count();

            if active_conns == 0 {
                info!("Draining packet I/O {local_addr:?} has 0 active connections. Cleaning up.");
                if let Some(packet_io) = self.packet_ios.remove(&local_addr) {
                    packet_io.abort_handle.abort();
                }
            }
        }
    }
}

#[async_trait]
impl Http3Server for QuicheHttp3Server {
    async fn add_packet_io(
        &self,
        new_packet_sender: Box<dyn PacketSender>,
        new_packet_receiver: Box<dyn PacketReceiver>,
        local_addr: std::net::SocketAddr,
    ) -> Result<(), Http3Error> {
        let (result_tx, result_rx) = oneshot::channel();
        self.internal_cmd_tx
            .send(Command::AddPacketIO {
                packet_sender: new_packet_sender,
                packet_receiver: new_packet_receiver,
                local_addr,
                result_tx,
            })
            .await
            .map_err(|e| {
                Http3Error::InternalError(format!("Failed to send AddPacketIO command: {e}"))
            })?;
        result_rx
            .await
            .unwrap_or_else(|_| Err(Http3Error::InternalError("Worker closed".to_string())))
    }

    async fn remove_packet_io(&self, local_addr: std::net::SocketAddr) -> Result<(), Http3Error> {
        let (result_tx, result_rx) = oneshot::channel();
        self.internal_cmd_tx
            .send(Command::RemovePacketIO { local_addr, result_tx })
            .await
            .map_err(|e| {
                Http3Error::InternalError(format!("Failed to send RemovePacketIO command: {e}"))
            })?;
        result_rx
            .await
            .unwrap_or_else(|_| Err(Http3Error::InternalError("Worker closed".to_string())))
    }

    async fn send_control_message(
        &self,
        peer_info: PeerInfo,
        message: &[u8],
    ) -> Result<(), Http3Error> {
        if message.len() > crate::implementation::MAX_CONTROL_MESSAGE_SIZE {
            return Err(Http3Error::InvalidRequest(format!(
                "Control message size {} exceeds maximum allowed size {}",
                message.len(),
                crate::implementation::MAX_CONTROL_MESSAGE_SIZE
            )));
        }

        self.internal_cmd_tx
            .send(Command::SendControlMessage { peer_info, message: message.to_vec() })
            .await
            .map_err(|e| {
                Http3Error::InternalError(format!("Failed to send SendControlMessage command: {e}"))
            })?;
        Ok(())
    }

    async fn close(&self, reason: Option<&[u8]>) -> Result<(), Http3Error> {
        self.internal_cmd_tx
            .send(Command::CloseAll { reason: reason.map(|r| r.to_vec()) })
            .await
            .map_err(|e| Http3Error::InternalError(format!("Failed to send CloseAll command: {e}")))
    }

    async fn next_event(&self) -> Option<Http3ServerEvent> {
        let mut rx = self.server_event_rx.lock().await;
        rx.recv().await
    }
}
