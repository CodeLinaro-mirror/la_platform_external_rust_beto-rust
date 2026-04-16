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

use super::connection::{ConnectionState, QuicheHttp3Connection};
#[cfg(any(feature = "blaze", feature = "soong"))]
use super::test_certs::{TEST_SERVER_CERT, TEST_SERVER_KEY};
use super::{
    MAX_CONCURRENT_STREAM_SIZE, QUICHE_IDLE_TIMEOUT_MS, QUICHE_MAX_INCOMING_BUFFER_SIZE,
    QUICHE_UDP_PAYLOAD_SIZE, STREAM_CHUNK_SIZE, UDP_RECV_BUFFER_SIZE,
};
use crate::{
    ConnectionID, Http3ConnectionEvent, Http3Error, Http3Server, HttpResponse, PacketReceiver,
    PacketSender, PeerInfo,
};
#[cfg(feature = "api_v2")]
use crate::{Http3ServerEvent, HttpResponder, PeerConnection, PeerConnectionEvent};
use async_trait::async_trait;
use log::{debug, error, info, trace, warn};
use std::collections::{hash_map, HashMap, VecDeque};
use std::future;
#[cfg(any(feature = "blaze", feature = "soong"))]
use std::io::Write;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::sync::{mpsc, oneshot, watch, Mutex};
use tokio::task::JoinHandle;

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

#[allow(unused_variables)]
fn create_quiche_config(auth_mode: &crate::AuthMode) -> Result<quiche::Config, Http3Error> {
    #[cfg(all(not(feature = "blaze"), not(feature = "soong")))]
    let mut quiche_config = {
        let mut builder = boring::ssl::SslContextBuilder::new(boring::ssl::SslMethod::tls())
            .map_err(|e| Http3Error::InternalError(e.to_string()))?;
        super::auth::configure_ssl_builder_for_auth(&mut builder, auth_mode, true)?;
        quiche::Config::with_boring_ssl_ctx_builder(quiche::PROTOCOL_VERSION, builder)?
    };

    #[cfg(any(feature = "blaze", feature = "soong"))]
    let mut quiche_config =
        {
            // TODO: support quiche + 1p boringssl integration
            let mut quiche_config = quiche::Config::new(quiche::PROTOCOL_VERSION)?;

            // Use tempfile to write the certificate and the private key to files for Quiche to read.
            let mut cert_file = tempfile::Builder::new().suffix(".crt").tempfile()?;
            cert_file.write_all(TEST_SERVER_CERT.as_bytes())?;
            let cert_path = cert_file.path().to_str().ok_or(Http3Error::InternalError(
                "Failed to get certificate file path".to_string(),
            ))?;
            quiche_config.load_cert_chain_from_pem_file(cert_path)?;

            let mut key_file = tempfile::Builder::new().suffix(".key").tempfile()?;
            key_file.write_all(TEST_SERVER_KEY.as_bytes())?;
            let key_path = key_file.path().to_str().ok_or(Http3Error::InternalError(
                "Failed to get private key file path".to_string(),
            ))?;
            quiche_config.load_priv_key_from_pem_file(key_path)?;
            quiche_config
        };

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
    quiche_config.enable_early_data();

    Ok(quiche_config)
}

struct ConnectionManager {
    clients: HashMap<ConnectionID, QuicheHttp3Connection>,
    config: quiche::Config,
}

impl ConnectionManager {
    fn new(config: quiche::Config) -> Result<ConnectionManager, Http3Error> {
        Ok(ConnectionManager { clients: HashMap::new(), config })
    }

    fn get_or_create(
        &mut self,
        hdr: &quiche::Header,
        peer: SocketAddr,
        local: SocketAddr,
        h3_event_sender: &mpsc::Sender<Http3ConnectionEvent>,
    ) -> Result<&mut QuicheHttp3Connection, Http3Error> {
        let conn_id = get_conn_id(hdr)?;
        let client = match self.clients.entry(conn_id.clone()) {
            hash_map::Entry::Occupied(client) => client.into_mut(),
            hash_map::Entry::Vacant(vacant) => {
                if hdr.ty != quiche::Type::Initial {
                    debug!("Packet is not Initial");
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
                );
                info!("New client: {client:?}");
                vacant.insert(client)
            }
        };
        Ok(client)
    }

    fn get_mut(&mut self, id: &[u8]) -> Option<&mut QuicheHttp3Connection> {
        self.clients.get_mut(id)
    }

    fn iter_mut(&mut self) -> hash_map::IterMut<'_, ConnectionID, QuicheHttp3Connection> {
        self.clients.iter_mut()
    }

    fn values(&self) -> hash_map::Values<'_, ConnectionID, QuicheHttp3Connection> {
        self.clients.values()
    }
}

pub(crate) struct QuicheHttp3Server {
    task_handle: JoinHandle<()>,
    #[cfg(feature = "api_v1")]
    h3_event_receiver: Arc<Mutex<mpsc::Receiver<Http3ConnectionEvent>>>,
    internal_cmd_tx: mpsc::Sender<Command>,
    #[cfg(feature = "api_v2")]
    server_event_rx: Arc<Mutex<mpsc::Receiver<Http3ServerEvent>>>,
}

#[cfg(feature = "api_v2")]
struct QuichePeerConnection {
    peer_info: PeerInfo,
    rx: tokio::sync::Mutex<mpsc::Receiver<PeerConnectionEvent>>,
    internal_cmd_tx: mpsc::Sender<Command>,
}

#[cfg(feature = "api_v2")]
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

#[cfg(feature = "api_v2")]
struct QuicheHttpResponder {
    peer_info: PeerInfo,
    stream_id: u64,
    internal_cmd_tx: mpsc::Sender<Command>,
    completed: bool,
}

#[cfg(feature = "api_v2")]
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

#[cfg(feature = "api_v2")]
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

struct ServerWorker {
    packet_sender: Box<dyn PacketSender>,
    packet_receiver: Box<dyn PacketReceiver>,
    local_addr: SocketAddr,
    clients: ConnectionManager,
    internal_cmd_rx: mpsc::Receiver<Command>,
    internal_cmd_tx: mpsc::Sender<Command>,
    buffer: Vec<u8>,
    h3_event_sender: mpsc::Sender<Http3ConnectionEvent>,
    pending_responses: HashMap<ConnectionID, VecDeque<PendingResponse>>,
    #[cfg(feature = "api_v2")]
    server_event_tx: mpsc::Sender<Http3ServerEvent>,
    #[cfg(feature = "api_v2")]
    h3_event_receiver: mpsc::Receiver<Http3ConnectionEvent>,
    #[cfg(feature = "api_v2")]
    peer_channels: HashMap<ConnectionID, mpsc::Sender<PeerConnectionEvent>>,
}

impl QuicheHttp3Server {
    pub(crate) fn new(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        auth_mode: crate::AuthMode,
    ) -> Result<Self, Http3Error> {
        let (h3_event_sender, h3_event_receiver) = mpsc::channel(CHANNEL_SIZE);
        let (internal_cmd_tx, internal_cmd_rx) = mpsc::channel(CHANNEL_SIZE);

        #[cfg(feature = "api_v2")]
        let (server_event_tx, server_event_rx) = mpsc::channel(CHANNEL_SIZE);

        let mut worker = ServerWorker::new(
            packet_sender,
            packet_receiver,
            local_addr,
            h3_event_sender,
            internal_cmd_rx,
            internal_cmd_tx.clone(),
            auth_mode,
            #[cfg(feature = "api_v2")]
            h3_event_receiver,
            #[cfg(feature = "api_v2")]
            server_event_tx,
        )?;

        let task_handle = tokio::spawn(async move {
            worker.run().await;
        });

        Ok(Self {
            task_handle,
            #[cfg(feature = "api_v1")]
            h3_event_receiver: Arc::new(Mutex::new(h3_event_receiver)),
            internal_cmd_tx,
            #[cfg(feature = "api_v2")]
            server_event_rx: Arc::new(Mutex::new(server_event_rx)),
        })
    }
}
/// Internal commands used by the HTTP/3 server worker.
#[derive(Debug)]
enum Command {
    /// Send an HTTP response.
    SendHttpResponse { peer_info: PeerInfo, stream_id: u64, response: HttpResponse },
    /// Cancel a stream when the responder is dropped.
    #[cfg(feature = "api_v2")]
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
}

fn spawn_body_reader_task(
    mut reader: crate::BodyReader,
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

impl ServerWorker {
    fn new(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        h3_event_sender: mpsc::Sender<Http3ConnectionEvent>,
        internal_cmd_rx: mpsc::Receiver<Command>,
        internal_cmd_tx: mpsc::Sender<Command>,
        auth_mode: crate::AuthMode,
        #[cfg(feature = "api_v2")] h3_event_receiver: mpsc::Receiver<Http3ConnectionEvent>,
        #[cfg(feature = "api_v2")] server_event_tx: mpsc::Sender<Http3ServerEvent>,
    ) -> Result<Self, Http3Error> {
        let clients = ConnectionManager::new(create_quiche_config(&auth_mode)?)?;

        Ok(Self {
            packet_sender,
            packet_receiver,
            local_addr,
            clients,
            internal_cmd_rx,
            internal_cmd_tx,
            buffer: vec![0; UDP_RECV_BUFFER_SIZE],
            h3_event_sender,
            pending_responses: HashMap::new(),
            #[cfg(feature = "api_v2")]
            server_event_tx,
            #[cfg(feature = "api_v2")]
            h3_event_receiver,
            #[cfg(feature = "api_v2")]
            peer_channels: HashMap::new(),
        })
    }

    async fn run(&mut self) {
        loop {
            tokio::select! {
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
                res = self.packet_receiver.recv_from(&mut self.buffer) => {
                    match res {
                        Ok((len, peer)) => {
                            self.handle_socket_input(len, peer).await;
                        }
                        Err(e) => {
                            error!("Packet receiver error: {e:?}");
                            // Avoid busy loop on error
                            tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
                        }
                    }
                }
                Some(command) = self.internal_cmd_rx.recv() => {
                    self.handle_internal_command(command).await;
                }
                Some(_event) = async {
                    #[cfg(feature = "api_v2")]
                    return self.h3_event_receiver.recv().await;
                    #[cfg(not(feature = "api_v2"))]
                    return std::future::pending::<Option<Http3ConnectionEvent>>().await;
                } => {
                    #[cfg(feature = "api_v2")]
                    self.handle_connection_event(_event).await;
                }
            }
        }
    }

    #[cfg(feature = "api_v2")]
    async fn handle_connection_event(&mut self, event: Http3ConnectionEvent) {
        match event {
            Http3ConnectionEvent::OnConnected { peer_info } => {
                let (tx, rx) = mpsc::channel(CHANNEL_SIZE);
                let _ = self.peer_channels.insert(peer_info.connection_id.clone(), tx);

                let peer_connection = QuichePeerConnection {
                    peer_info: peer_info.clone(),
                    rx: tokio::sync::Mutex::new(rx),
                    internal_cmd_tx: self.internal_cmd_tx.clone(),
                };

                let server_event = Http3ServerEvent::OnPeerConnected {
                    peer_connection: Box::new(peer_connection),
                };
                let _ = self.server_event_tx.send(server_event).await;
            }
            Http3ConnectionEvent::OnDisconnected { peer_info, reason } => {
                let _ = self.peer_channels.remove(&peer_info.connection_id);
                let server_event = Http3ServerEvent::OnPeerDisconnected {
                    peer_info: peer_info.clone(),
                    reason: reason.clone(),
                };
                let _ = self.server_event_tx.send(server_event).await;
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

    async fn flush_peer_egress(&mut self, connection_id: &ConnectionID) {
        if let Some(client) = self.clients.get_mut(connection_id) {
            while let Ok(v) = client.flush_egress() {
                let addr = client.remote_addr();
                trace!("Sending {} bytes to client {}", v.len(), addr);
                if let Err(e) = self.packet_sender.send_to(&v, addr).await {
                    error!("Failed to send packet to {client:?}: {e:?}");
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
                closed_connections.push(conn_id.clone());
            } else {
                connection_ids.push(conn_id.clone());
            }
        }

        for conn_id in closed_connections {
            debug!("Removing closed connection: {conn_id:?}");
            let _ = self.clients.clients.remove(&conn_id);
            let _ = self.pending_responses.remove(&conn_id);
        }
        for connection_id in connection_ids {
            self.flush_peer_egress(&connection_id).await;
        }
    }

    async fn handle_socket_input(&mut self, len: usize, peer: SocketAddr) {
        trace!("Got {len} bytes from {peer}");
        let local = self.local_addr;

        let Some(pkt_buf) = self.buffer.get_mut(..len) else {
            error!("Buffer size less than data size {len}");
            return;
        };
        let hdr = match quiche::Header::from_slice(pkt_buf, CONN_ID_LEN) {
            Ok(v) => v,
            Err(e) => {
                debug!("Failed to parse QUIC header: {e:?}");
                return;
            }
        };

        trace!("Got QUIC packet: {hdr:?}");

        let event_sender = self.h3_event_sender.clone();

        let client = match self.clients.get_or_create(&hdr, peer, local, &event_sender) {
            Ok(v) => v,
            Err(e) => {
                debug!("Failed to get client by hdr {hdr:?}: {e}");
                return;
            }
        };

        match client.process_packet(pkt_buf).await {
            Ok(_) => {
                // handle_http3_request now sends events internally
            }
            Err(e) => {
                debug!("Failed to process QUIC packet: {e}");
                return;
            }
        }

        let connection_id = client.connection_id().clone();

        // Prioritize pending responses by attempting to establish their streams first.
        // Afterwards, always process pending writes for existing streams to ensure
        // full utilization of the connection's remaining flow-control window.
        self.retry_pending_responses(&connection_id).await;

        if let Some(client_mut) = self.clients.get_mut(&connection_id) {
            if let Err(e) = client_mut.process_pending_writes() {
                warn!("Failed to resume writes: {e:?}");
            }
        }

        self.flush_peer_egress(&connection_id).await;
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
                self.flush_peer_egress(&pending.peer_info.connection_id).await;

                if let Some(body) = pending.response.body {
                    match body {
                        crate::Content::Bytes(data) => {
                            if let Some(client) =
                                self.clients.get_mut(&pending.peer_info.connection_id)
                            {
                                if let Err(e) = client.send_body(stream_id, data, true, None) {
                                    error!("Failed to send body data: {e:?}");
                                }
                            }
                            self.flush_peer_egress(&pending.peer_info.connection_id).await;
                        }
                        crate::Content::File(reader) => {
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
        trace!("handle_internal_command: {command:?}");
        match command {
            #[cfg(feature = "api_v2")]
            Command::CancelStream { peer_info, stream_id } => {
                debug!("Canceling stream {stream_id}");
                if let Some(client) = self.clients.get_mut(&peer_info.connection_id) {
                    client.cancel_stream(stream_id);
                }
            }
            Command::SendHttpResponse { peer_info, stream_id, response } => {
                debug!("Got SendHttpResponse for stream {stream_id}: {response:?}");
                let response = PendingResponse { peer_info, stream_id, response };
                if let Err((response, e)) = self.try_send_response(response).await {
                    warn!("Response throttled: {e:?}. Queueing response.");
                    self.pending_responses
                        .entry(response.peer_info.connection_id.clone())
                        .or_default()
                        .push_back(response);
                }
            }
            Command::SendStreamData { connection_id, stream_id, data, fin, ack } => {
                if let Some(client) = self.clients.get_mut(&connection_id) {
                    if let Err(e) = client.send_body(stream_id, data, fin, ack) {
                        error!("Failed to send body data: {e:?}");
                    }
                    self.flush_peer_egress(&connection_id).await;
                } else {
                    warn!("No client found for connection_id {connection_id:?}");
                }
            }
            Command::SendControlMessage { peer_info, message } => {
                let connection_id = peer_info.connection_id.clone();
                if let Some(client) = self.clients.get_mut(&connection_id) {
                    if let Err(e) = client.send_control_message(&message) {
                        error!("Failed to send control message: {e:?}");
                    }
                    self.flush_peer_egress(&connection_id).await;
                } else {
                    warn!("No client found for connection_id {connection_id:?}");
                }
            }
            Command::CloseAll { reason } => {
                info!(
                    "Closing all connections: reason={:?}",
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
                    self.flush_peer_egress(&connection_id).await;
                }
            }
            Command::ExportTlsKeyingMaterial { peer_info, out_len, label, result_tx } => {
                let res = if let Some(client) = self.clients.get_mut(&peer_info.connection_id) {
                    client.export_tls_keying_material(out_len, &label)
                } else {
                    Err(Http3Error::InvalidConnectionID)
                };
                let _ = result_tx.send(res);
            }
        }
    }
}

impl Drop for QuicheHttp3Server {
    fn drop(&mut self) {
        self.task_handle.abort();
    }
}

#[async_trait]
impl Http3Server for QuicheHttp3Server {
    #[cfg(feature = "api_v1")]
    async fn event(&self) -> Option<Http3ConnectionEvent> {
        let mut receiver = self.h3_event_receiver.lock().await;
        receiver.recv().await
    }
    #[cfg(feature = "api_v1")]
    async fn send_response(
        &self,
        peer_info: PeerInfo,
        stream_id: u64,
        response: HttpResponse,
    ) -> Result<(), Http3Error> {
        self.internal_cmd_tx
            .send(Command::SendHttpResponse { peer_info, stream_id, response })
            .await
            .map_err(|e| {
                Http3Error::InternalError(format!("Failed to send response command: {e}"))
            })?;
        Ok(())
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

    #[cfg(feature = "api_v1")]
    async fn export_tls_keying_material(
        &self,
        peer_info: PeerInfo,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, Http3Error> {
        let (result_tx, result_rx) = oneshot::channel();
        self.internal_cmd_tx
            .send(Command::ExportTlsKeyingMaterial {
                peer_info,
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

    #[cfg(feature = "api_v2")]
    async fn next_event(&self) -> Option<Http3ServerEvent> {
        let mut rx = self.server_event_rx.lock().await;
        rx.recv().await
    }
}
