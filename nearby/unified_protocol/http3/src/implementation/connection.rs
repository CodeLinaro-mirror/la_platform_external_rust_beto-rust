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

use super::auth;
use super::{STREAM_CHUNK_SIZE, UDP_RECV_BUFFER_SIZE};
use crate::{
    AuthMode, AuthStatus, BodyReader, ConnectionID, Headers, Http3Error, HttpRequest, Method,
    PeerInfo, PskIdentity,
};
use log::{debug, error, info, trace, warn};
use quiche::h3::NameValue;
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
#[cfg(feature = "blaze")]
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot, watch};

/// Events reported from HTTP/3 server and client connection loop.
#[allow(clippy::enum_variant_names)]
#[derive(Debug)]
pub(crate) enum Http3ConnectionEvent {
    /// The QUIC connection is established.
    OnConnected {
        /// Information about the peer.
        peer_info: PeerInfo,
        /// The authentication status of the connection.
        auth_status: AuthStatus,
    },
    /// An HTTP3 request is received.
    OnRequestReceived {
        /// Information about the peer.
        peer_info: PeerInfo,
        /// The QUIC stream of the HTTP request sent from.
        stream_id: u64,
        /// The HTTP method.
        method: Method,
        /// The request URI.
        uri: String,
        /// The request headers.
        headers: Headers,
        /// The request body reader.
        body_reader: Option<BodyReader>,
    },
    /// An HTTP3 response is received.
    OnResponseReceived {
        /// Information about the peer.
        #[allow(dead_code)]
        peer_info: PeerInfo,
        /// The QUIC stream of the HTTP response sent from.
        stream_id: u64,
        /// The HTTP status code.
        status: u16,
        /// The response headers.
        headers: Headers,
        /// The response body reader.
        body_reader: Option<BodyReader>,
    },
    /// A control message is received.
    OnControlMessageReceived {
        /// Information about the peer.
        peer_info: PeerInfo,
        /// The message received.
        message: Vec<u8>,
    },
    /// The QUIC connection is closed.
    OnDisconnected {
        /// Information about the peer.
        peer_info: PeerInfo,
        /// The reason for the disconnection, if available.
        reason: Option<Vec<u8>>,
    },
}

impl From<tokio::sync::mpsc::error::SendError<Http3ConnectionEvent>> for Http3Error {
    fn from(e: tokio::sync::mpsc::error::SendError<Http3ConnectionEvent>) -> Self {
        Http3Error::InternalError(format!("HTTP/3 event send error: {e}"))
    }
}

// Note: QuicheConnection is intentionally !Send and !Sync. It wraps quiche::Connection which
// contains raw pointers to BoringSSL structs (error queues and PRNG state). Accessing or dropping
// these across different OS threads without proper thread affinity can lead to memory corruption
// and hardware MTE crashes.
pub(crate) struct QuicheConnection(pub(crate) quiche::Connection);

impl std::ops::Deref for QuicheConnection {
    type Target = quiche::Connection;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for QuicheConnection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

// Named constants for header names
const HEADER_METHOD: &[u8] = b":method";
const HEADER_PATH: &[u8] = b":path";
const HEADER_SCHEME: &[u8] = b":scheme";
const HEADER_STATUS: &[u8] = b":status";

pub(crate) const CONTROL_STREAM_URI: &str = "/control";

#[derive(Debug)]
struct OutgoingDataChunk {
    data: Vec<u8>,
    offset: usize,
    fin: bool,
    ack: Option<oneshot::Sender<()>>,
}

#[derive(Debug)]
enum OutgoingStreamState {
    SendingBody { chunks: VecDeque<OutgoingDataChunk> },
}

#[derive(Debug)]
enum IncomingStreamState {
    HeaderReceived { headers: Vec<quiche::h3::Header> },
    ReceivingBody { writer: tokio::io::DuplexStream },
}

#[derive(Debug)]
enum ControlIncomingStreamState {
    Connecting,
    ReceivingBody { buffer: Vec<u8> },
}

#[derive(Default)]
struct StreamManager {
    data_incoming: HashMap<u64, IncomingStreamState>,
    ctrl_incoming: HashMap<u64, ControlIncomingStreamState>,
    outgoing: HashMap<u64, OutgoingStreamState>,
}

impl StreamManager {
    fn insert_data_incoming(&mut self, stream_id: u64, state: IncomingStreamState) {
        let _ = self.data_incoming.insert(stream_id, state);
    }

    fn remove_data_incoming(&mut self, stream_id: u64) -> Option<IncomingStreamState> {
        self.data_incoming.remove(&stream_id)
    }

    fn get_data_incoming_mut(&mut self, stream_id: u64) -> Option<&mut IncomingStreamState> {
        self.data_incoming.get_mut(&stream_id)
    }

    fn insert_ctrl_incoming(&mut self, stream_id: u64, state: ControlIncomingStreamState) {
        let _ = self.ctrl_incoming.insert(stream_id, state);
    }

    fn remove_ctrl_incoming(&mut self, stream_id: u64) -> Option<ControlIncomingStreamState> {
        self.ctrl_incoming.remove(&stream_id)
    }

    fn get_ctrl_incoming_mut(&mut self, stream_id: u64) -> Option<&mut ControlIncomingStreamState> {
        self.ctrl_incoming.get_mut(&stream_id)
    }

    fn insert_outgoing(&mut self, stream_id: u64, state: OutgoingStreamState) {
        let _ = self.outgoing.insert(stream_id, state);
    }

    fn remove_outgoing(&mut self, stream_id: u64) -> Option<OutgoingStreamState> {
        self.outgoing.remove(&stream_id)
    }

    fn get_outgoing_mut(&mut self, stream_id: u64) -> Option<&mut OutgoingStreamState> {
        self.outgoing.get_mut(&stream_id)
    }

    fn outgoing_stream_ids(&self) -> Vec<u64> {
        self.outgoing.keys().copied().collect()
    }
}

struct ConnectionInner {
    remote_addr: SocketAddr,
    local_addr: SocketAddr,
    id: ConnectionID,
    h3_event_sender: mpsc::Sender<Http3ConnectionEvent>,
    stream_manager: StreamManager,
    is_server: bool,
    control_stream_id: Option<u64>,
    recv_buffer: Vec<u8>,
}

impl ConnectionInner {
    fn new(
        local_addr: SocketAddr,
        remote_addr: SocketAddr,
        id: ConnectionID,
        h3_event_sender: mpsc::Sender<Http3ConnectionEvent>,
        is_server: bool,
    ) -> Self {
        Self {
            local_addr,
            remote_addr,
            id,
            h3_event_sender,
            stream_manager: StreamManager::default(),
            is_server,
            control_stream_id: None,
            recv_buffer: vec![0; UDP_RECV_BUFFER_SIZE],
        }
    }

    fn role(&self) -> &'static str {
        if self.is_server {
            "server"
        } else {
            "client"
        }
    }

    async fn handle_request_headers(
        &mut self,
        stream_id: u64,
        list: Vec<quiche::h3::Header>,
        has_body: bool,
        h3_conn: &mut quiche::h3::Connection,
        quiche_conn: &mut QuicheConnection,
    ) -> Result<(), Http3Error> {
        let (method, uri, headers) = Self::parse_request_headers(&list);

        if method == Method::Connect {
            return self.handle_request_headers_for_connect(stream_id, &uri, h3_conn, quiche_conn);
        }

        self.stream_manager
            .insert_data_incoming(stream_id, IncomingStreamState::HeaderReceived { headers: list });

        let (reader, writer) = if has_body {
            let (r, w) = tokio::io::duplex(STREAM_CHUNK_SIZE);
            (Some(BodyReader(Box::pin(r))), Some(w))
        } else {
            (None, None)
        };

        if let Some(w) = writer {
            self.stream_manager
                .insert_data_incoming(stream_id, IncomingStreamState::ReceivingBody { writer: w });
        }

        let peer_info = crate::PeerInfo { connection_id: self.id.clone(), addr: self.remote_addr };

        let event = Http3ConnectionEvent::OnRequestReceived {
            peer_info,
            stream_id,
            method,
            uri,
            headers,
            body_reader: reader,
        };

        self.h3_event_sender.send(event).await?;
        Ok(())
    }

    fn handle_request_headers_for_connect(
        &mut self,
        stream_id: u64,
        uri: &str,
        h3_conn: &mut quiche::h3::Connection,
        quiche_conn: &mut QuicheConnection,
    ) -> Result<(), Http3Error> {
        match uri {
            CONTROL_STREAM_URI => {
                self.control_stream_id = Some(stream_id);
                self.stream_manager.insert_ctrl_incoming(
                    stream_id,
                    ControlIncomingStreamState::ReceivingBody { buffer: Vec::new() },
                );
                let response_headers = vec![quiche::h3::Header::new(b":status", b"200")];
                h3_conn.send_response(quiche_conn, stream_id, &response_headers, false)?;
                Ok(())
            }
            _ => Err(Http3Error::InvalidRequest(format!("Invalid CONNECT URI: {uri}"))),
        }
    }

    async fn handle_response_headers(
        &mut self,
        stream_id: u64,
        list: Vec<quiche::h3::Header>,
        has_body: bool,
    ) -> Result<(), Http3Error> {
        if let Some(ctrl_id) = self.control_stream_id {
            if ctrl_id == stream_id {
                // TODO: Check the status code. If the server rejected the control
                // stream, the client should handle it.
                self.stream_manager.insert_ctrl_incoming(
                    stream_id,
                    ControlIncomingStreamState::ReceivingBody { buffer: Vec::new() },
                );
                return Ok(());
            }
        }

        let (status, headers) = Self::parse_response_headers(&list);

        self.stream_manager.insert_data_incoming(
            stream_id,
            IncomingStreamState::HeaderReceived { headers: list.clone() },
        );

        let (reader, writer) = if has_body {
            let (r, w) = tokio::io::duplex(STREAM_CHUNK_SIZE);
            (Some(BodyReader(Box::pin(r))), Some(w))
        } else {
            (None, None)
        };

        if let Some(w) = writer {
            self.stream_manager
                .insert_data_incoming(stream_id, IncomingStreamState::ReceivingBody { writer: w });
        }

        let peer_info = crate::PeerInfo { connection_id: self.id.clone(), addr: self.remote_addr };

        let event = Http3ConnectionEvent::OnResponseReceived {
            peer_info,
            stream_id,
            status,
            headers,
            body_reader: reader,
        };

        self.h3_event_sender.send(event).await?;
        Ok(())
    }

    async fn handle_body(
        &mut self,
        stream_id: u64,
        h3_conn: &mut quiche::h3::Connection,
        quiche_conn: &mut QuicheConnection,
    ) -> Result<(), Http3Error> {
        let role = self.role();
        if self.control_stream_id == Some(stream_id) {
            let state = self.stream_manager.get_ctrl_incoming_mut(stream_id);
            match state {
                Some(ControlIncomingStreamState::ReceivingBody { buffer }) => loop {
                    match h3_conn.recv_body(quiche_conn, stream_id, &mut self.recv_buffer) {
                        Ok(read) => {
                            trace!("[{role}] [{stream_id}] Received DATA {read} bytes");
                            if read == 0 {
                                break;
                            }
                            if let Some(data) = self.recv_buffer.get(..read) {
                                buffer.extend_from_slice(data);
                            }

                            loop {
                                if buffer.len() < 4 {
                                    break;
                                }

                                let len_bytes: [u8; 4] =
                                    match buffer.get(0..4).and_then(|s| s.try_into().ok()) {
                                        Some(b) => b,
                                        None => break,
                                    };
                                let len = u32::from_be_bytes(len_bytes) as usize;

                                if buffer.len() < 4 + len {
                                    break;
                                }

                                let message = match buffer.get(4..4 + len) {
                                    Some(m) => m.to_vec(),
                                    None => break,
                                };
                                drop(buffer.drain(0..4 + len));

                                let peer_info = crate::PeerInfo {
                                    connection_id: self.id.clone(),
                                    addr: self.remote_addr,
                                };
                                self.h3_event_sender
                                    .send(Http3ConnectionEvent::OnControlMessageReceived {
                                        peer_info,
                                        message,
                                    })
                                    .await?;
                            }
                        }
                        Err(quiche::h3::Error::Done) => break,
                        Err(e) => return Err(e.into()),
                    }
                },
                Some(ControlIncomingStreamState::Connecting) => {
                    warn!("[{role}] [{stream_id}] Received data in ControlStreamConnecting state");
                }
                None => {
                    debug!("[{role}] [{stream_id}] Received data for unknown control stream");
                }
            }
        } else {
            let state = self.stream_manager.get_data_incoming_mut(stream_id);
            match state {
                Some(IncomingStreamState::ReceivingBody { writer }) => {
                    loop {
                        match h3_conn.recv_body(quiche_conn, stream_id, &mut self.recv_buffer) {
                            Ok(read) => {
                                trace!("[{role}] [{stream_id}] Received DATA {read} bytes");
                                if read == 0 {
                                    break;
                                }
                                if let Some(data) = self.recv_buffer.get(..read) {
                                    // TODO: This blocks the event loop if the consumer is
                                    // slow. Consider stopping reading from quiche for this stream until
                                    // the writer is ready.
                                    if let Err(e) = writer.write_all(data).await {
                                        warn!(
                                            "[{role}] [{stream_id}] Failed to write to stream body pipe: {e}"
                                        );
                                        // Continue consuming data to drain quiche buffer
                                    }
                                }
                            }
                            Err(quiche::h3::Error::Done) => break,
                            Err(e) => return Err(e.into()),
                        }
                    }
                }
                Some(IncomingStreamState::HeaderReceived { headers }) => {
                    error!(
                        "[{role}] [{stream_id}] Received data in HeaderReceived state: {headers:?}"
                    );
                }
                None => {
                    debug!("[{role}] [{stream_id}] Received data for unknown stream");
                }
            }
        }
        Ok(())
    }

    fn handle_finished(&mut self, stream_id: u64) {
        if self.control_stream_id == Some(stream_id) {
            let _ = self.stream_manager.remove_ctrl_incoming(stream_id);
        } else {
            let _ = self.stream_manager.remove_data_incoming(stream_id);
        }
    }

    fn parse_request_headers(headers: &[quiche::h3::Header]) -> (Method, String, Headers) {
        let mut method = Method::Get;
        let mut path = String::new();
        let mut http_headers = Headers::new();

        for header in headers {
            let name = String::from_utf8_lossy(header.name());
            let value = String::from_utf8_lossy(header.value());

            http_headers.append(&name, &value);

            match name.as_ref() {
                ":method" => {
                    method = match value.as_ref() {
                        "POST" => Method::Post,
                        "CONNECT" => Method::Connect,
                        _ => Method::Get,
                    }
                }
                ":path" => {
                    path = value.to_string();
                }
                _ => {}
            }
        }
        (method, path, http_headers)
    }

    fn parse_response_headers(headers: &[quiche::h3::Header]) -> (u16, Headers) {
        let mut status = 0u16;
        let mut http_headers = Headers::new();

        for header in headers {
            let name = String::from_utf8_lossy(header.name());
            let value = String::from_utf8_lossy(header.value());
            match name.as_ref() {
                ":status" => status = value.parse().unwrap_or(0),
                _ => http_headers.append(&name, &value),
            }
        }
        (status, http_headers)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionState {
    Connecting,
    Connected,
}

pub(crate) struct QuicheHttp3Connection {
    quiche_conn: QuicheConnection,
    h3_conn: Option<quiche::h3::Connection>,
    inner: ConnectionInner,
    state_notifier: watch::Sender<ConnectionState>,
    auth_mode: AuthMode,
    /// Used in the handshake complete callback to determine the selected PSK.
    #[cfg(feature = "blaze")]
    auth_status_for_psk: Arc<Mutex<Option<AuthStatus>>>,
}

impl QuicheHttp3Connection {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        quiche_conn: quiche::Connection,
        local_addr: SocketAddr,
        remote_addr: SocketAddr,
        id: ConnectionID,
        h3_event_sender: mpsc::Sender<Http3ConnectionEvent>,
        is_server: bool,
        state_notifier: watch::Sender<ConnectionState>,
        auth_mode: AuthMode,
    ) -> QuicheHttp3Connection {
        #[cfg(feature = "blaze")]
        let auth_status_for_psk = Arc::new(Mutex::new(None));

        #[allow(unused_mut)]
        let mut conn = QuicheHttp3Connection {
            quiche_conn: QuicheConnection(quiche_conn),
            h3_conn: None,
            inner: ConnectionInner::new(local_addr, remote_addr, id, h3_event_sender, is_server),
            state_notifier,
            auth_mode,
            #[cfg(feature = "blaze")]
            auth_status_for_psk,
        };

        #[cfg(feature = "blaze")]
        conn.configure_handshake_complete_callback();

        conn
    }

    #[cfg(feature = "blaze")]
    fn configure_handshake_complete_callback(&mut self) {
        let status_share = self.auth_status_for_psk.clone();
        if !self.quiche_conn.is_server() {
            let conn_ref = self
                .quiche_conn
                .bssl_tls_conn_ref::<bssl_tls::connection::Client, bssl_tls::context::TlsMode>();
            if let Some(mut handshake_conn) = conn_ref.in_handshake() {
                handshake_conn.set_handshake_complete_callback(auth::ClientHandshakeComplete {
                    status_share,
                });
            }
        } else {
            let conn_ref = self
                .quiche_conn
                .bssl_tls_conn_ref::<bssl_tls::connection::Server, bssl_tls::context::TlsMode>();
            if let Some(mut handshake_conn) = conn_ref.in_handshake() {
                handshake_conn.set_handshake_complete_callback(auth::ServerHandshakeComplete {
                    status_share,
                });
            }
        }
    }

    fn role(&self) -> &'static str {
        self.inner.role()
    }

    fn create_http3_connection(&mut self) -> Result<(), Http3Error> {
        let config = quiche::h3::Config::new()?;
        let conn = quiche::h3::Connection::with_transport(&mut self.quiche_conn, &config)?;
        self.h3_conn = Some(conn);
        Ok(())
    }

    pub(crate) fn send_request_headers(
        &mut self,
        request: &HttpRequest,
    ) -> Result<u64, Http3Error> {
        let h3_conn = match self.h3_conn.as_mut() {
            Some(conn) => conn,
            None => {
                warn!("[{}] HTTP/3 connection not created", self.role());
                return Err(Http3Error::InvalidConnectionID);
            }
        };

        let mut headers = vec![
            quiche::h3::Header::new(HEADER_METHOD, request.method.to_string().as_bytes()),
            quiche::h3::Header::new(HEADER_PATH, request.uri.as_bytes()),
            quiche::h3::Header::new(HEADER_SCHEME, b"http"),
        ];

        for (name, values) in &request.headers.inner {
            for value in values {
                headers.push(quiche::h3::Header::new(name.as_bytes(), value.as_bytes()));
            }
        }

        let has_body = request.body.is_some();
        let fin = !has_body && request.method != Method::Connect;
        let stream_id = h3_conn.send_request(&mut self.quiche_conn, &headers, fin)?;

        Ok(stream_id)
    }

    pub(crate) fn send_ping(&mut self) -> Result<(), Http3Error> {
        self.quiche_conn
            .send_ack_eliciting()
            .map_err(|e| Http3Error::InternalError(format!("Failed to send ping: {e:?}")))
    }

    pub(crate) fn retired_scid_next(&mut self) -> Option<Vec<u8>> {
        self.quiche_conn.retired_scid_next().map(|id| id.to_vec())
    }

    pub(crate) fn send_body(
        &mut self,
        stream_id: u64,
        body: Vec<u8>,
        fin: bool,
        ack: Option<oneshot::Sender<()>>,
    ) -> Result<(), Http3Error> {
        let h3_conn = self.h3_conn.as_mut().ok_or(Http3Error::InvalidConnectionID)?;

        // If there are already queued chunks for this stream, append the new data
        // to the queue to maintain order.
        if let Some(state) = self.inner.stream_manager.get_outgoing_mut(stream_id) {
            match state {
                OutgoingStreamState::SendingBody { chunks } => {
                    chunks.push_back(OutgoingDataChunk { data: body, offset: 0, fin, ack });
                }
            }
            return Ok(());
        }

        // Try to send the body directly.
        // If a partial write happens, quiche will set the fin flag to false internally.
        let mut blocked = false;
        let sent = match h3_conn.send_body(&mut self.quiche_conn, stream_id, &body, fin) {
            Ok(n) => n,
            Err(quiche::h3::Error::Done) => {
                blocked = true;
                0
            } // Stream is blocked, queue the data.
            Err(e) => return Err(e.into()),
        };

        // If the entire body wasn't sent (partial write or blocked), queue the remaining data.
        // The sending operation will be resumed when the stream becomes writable.
        if sent < body.len() || blocked {
            trace!("[{}] [{}] Partial write: {}/{}", self.role(), stream_id, sent, body.len());
            let mut chunks = VecDeque::new();
            chunks.push_back(OutgoingDataChunk { data: body, offset: sent, fin, ack });
            self.inner
                .stream_manager
                .insert_outgoing(stream_id, OutgoingStreamState::SendingBody { chunks });
        } else if let Some(ack_tx) = ack {
            // Data was fully sent immediately; trigger the ack
            let _ = ack_tx.send(());
        }
        Ok(())
    }

    async fn poll_h3_connection(&mut self) -> Result<(), Http3Error> {
        let role = self.role();
        let h3_conn = match self.h3_conn.as_mut() {
            Some(conn) => conn,
            None => {
                return Err(Http3Error::InternalError(
                    "HTTP/3 connection not established".to_string(),
                ))
            }
        };
        let inner = &mut self.inner;
        let quiche_conn = &mut self.quiche_conn;

        loop {
            match h3_conn.poll(quiche_conn) {
                Ok((stream_id, event)) => match event {
                    quiche::h3::Event::Headers { list, more_frames } => {
                        info!("[{role}] [{stream_id}] Processing h3::Event::Headers: more_frames: {more_frames}");
                        if inner.is_server {
                            inner
                                .handle_request_headers(
                                    stream_id,
                                    list,
                                    more_frames,
                                    h3_conn,
                                    quiche_conn,
                                )
                                .await?;
                        } else {
                            inner.handle_response_headers(stream_id, list, more_frames).await?;
                        }
                    }
                    quiche::h3::Event::Data => {
                        trace!("[{role}] [{stream_id}] Processing h3::Event::Data");
                        inner.handle_body(stream_id, h3_conn, quiche_conn).await?;
                    }
                    quiche::h3::Event::Finished => {
                        info!("[{role}] [{stream_id}] Processing h3::Event::Finished");
                        inner.handle_finished(stream_id);
                    }
                    quiche::h3::Event::GoAway => {
                        info!("[{role}] [{stream_id}] Processing h3::Event::GoAway");
                    }
                    _ => {
                        trace!("[{role}] Got event {event:?}");
                    }
                },
                Err(quiche::h3::Error::Done) => break,
                Err(e) => {
                    warn!("[{role}] HTTP/3 processing failed: {e:?}");
                    return Err(e.into());
                }
            }
        }
        Ok(())
    }

    pub(crate) fn flush_egress<'a>(
        &mut self,
        buf: &'a mut [u8],
    ) -> Result<(&'a [u8], quiche::SendInfo), Http3Error> {
        let (write, send_info) = match self.quiche_conn.send(buf) {
            Ok(v) => v,
            Err(quiche::Error::Done) => return Err(quiche::Error::Done.into()),
            Err(e) => return Err(e.into()),
        };

        if let Some(data) = buf.get(..write) {
            Ok((data, send_info))
        } else {
            error!("[{}] Buffer size less than data size {write}", self.role());
            Err(Http3Error::InternalError(format!("Buffer size less than data size {write}")))
        }
    }

    pub(crate) fn is_established(&self) -> bool {
        self.quiche_conn.is_established()
    }

    pub(crate) async fn process_packet_with_info(
        &mut self,
        data: &mut [u8],
        recv_info: quiche::RecvInfo,
    ) -> Result<(), Http3Error> {
        match self.quiche_conn.recv(data, recv_info) {
            Ok(_) | Err(quiche::Error::Done) => {}
            Err(e) => return Err(e.into()),
        }

        if (self.quiche_conn.is_in_early_data() || self.quiche_conn.is_established())
            && self.h3_conn.is_none()
        {
            self.create_http3_connection()?;
            info!("[{}] HTTP/3 connection created", self.role());

            let auth_status = self.auth_status()?;

            self.inner
                .h3_event_sender
                .send(Http3ConnectionEvent::OnConnected {
                    peer_info: crate::PeerInfo {
                        connection_id: self.inner.id.clone(),
                        addr: self.inner.remote_addr,
                    },
                    auth_status,
                })
                .await?;
            let _ = self.state_notifier.send(ConnectionState::Connected);
        }

        if self.h3_conn.is_some() {
            self.poll_h3_connection().await?;
        }

        Ok(())
    }

    pub(crate) fn local_addr(&self) -> SocketAddr {
        self.inner.local_addr
    }

    pub(crate) fn remote_addr(&self) -> SocketAddr {
        self.inner.remote_addr
    }

    pub(crate) fn set_local_addr(&mut self, addr: SocketAddr) {
        self.inner.local_addr = addr;
    }

    pub(crate) fn set_remote_addr(&mut self, addr: SocketAddr) {
        self.inner.remote_addr = addr;
    }

    pub(crate) fn probe_path(
        &mut self,
        local: SocketAddr,
        peer: SocketAddr,
    ) -> Result<u64, Http3Error> {
        self.quiche_conn.probe_path(local, peer).map_err(Http3Error::from)
    }

    pub(crate) fn migrate(
        &mut self,
        local: SocketAddr,
        peer: SocketAddr,
    ) -> Result<u64, Http3Error> {
        self.quiche_conn.migrate(local, peer).map_err(Http3Error::from)
    }

    pub(crate) fn pop_path_event(&mut self) -> Option<quiche::PathEvent> {
        self.quiche_conn.path_event_next()
    }

    pub(crate) fn scids_left(&self) -> usize {
        self.quiche_conn.scids_left()
    }

    pub(crate) fn new_scid(
        &mut self,
        scid: &quiche::ConnectionId,
        reset_token: u128,
        retire_if_needed: bool,
    ) -> Result<u64, Http3Error> {
        self.quiche_conn.new_scid(scid, reset_token, retire_if_needed).map_err(Http3Error::from)
    }

    pub(crate) fn connection_id(&self) -> &ConnectionID {
        self.inner.id.as_ref()
    }

    pub(crate) fn timeout(&self) -> Option<Duration> {
        self.quiche_conn.timeout()
    }

    pub(crate) async fn on_timeout(&mut self) {
        self.quiche_conn.on_timeout();
        if self.quiche_conn.is_closed() {
            let is_timed_out = self.quiche_conn.is_timed_out();
            info!(
                "[{}] Sending OnDisconnected to {:?}. is_timed_out: {}",
                self.role(),
                self.inner.remote_addr,
                is_timed_out
            );
            let reason = if is_timed_out {
                Some(b"timeout".to_vec())
            } else {
                self.quiche_conn.peer_error().map(|e| e.reason.to_vec())
            };
            let _ = self
                .inner
                .h3_event_sender
                .send(Http3ConnectionEvent::OnDisconnected {
                    peer_info: crate::PeerInfo {
                        connection_id: self.inner.id.clone(),
                        addr: self.inner.remote_addr,
                    },
                    reason,
                })
                .await;
        }
    }

    #[allow(dead_code)]
    fn dump_connection_state(&self) {
        trace!(
            "[{}] is_closed {}, is_draining {}, is_established {}",
            self.role(),
            self.quiche_conn.is_closed(),
            self.quiche_conn.is_draining(),
            self.quiche_conn.is_established()
        );
    }

    pub(crate) fn send_response_headers(
        &mut self,
        stream_id: u64,
        response: &crate::HttpResponse,
    ) -> Result<(), Http3Error> {
        let h3_conn = match self.h3_conn.as_mut() {
            Some(conn) => conn,
            None => return Err(Http3Error::InvalidConnectionID),
        };

        let mut headers =
            vec![quiche::h3::Header::new(HEADER_STATUS, response.status.to_string().as_bytes())];
        for (name, values) in &response.headers.inner {
            for value in values {
                headers.push(quiche::h3::Header::new(name.as_bytes(), value.as_bytes()));
            }
        }

        let has_body = response.body.is_some();
        h3_conn.send_response(&mut self.quiche_conn, stream_id, &headers, !has_body)?;
        Ok(())
    }

    pub(crate) fn set_control_stream_id(&mut self, stream_id: u64) {
        self.inner.control_stream_id = Some(stream_id);
        self.inner
            .stream_manager
            .insert_ctrl_incoming(stream_id, ControlIncomingStreamState::Connecting);
    }

    pub(crate) fn send_control_message(&mut self, message: &[u8]) -> Result<(), Http3Error> {
        // TODO: Consider implementing a control message queue to buffer messages when the
        // stream is unready or flow-controlled.
        let stream_id = self.inner.control_stream_id.ok_or_else(|| {
            Http3Error::InternalError("Control stream not established".to_string())
        })?;

        let mut payload = Vec::with_capacity(4 + message.len());
        payload.extend_from_slice(&(message.len() as u32).to_be_bytes());
        payload.extend_from_slice(message);

        self.send_body(stream_id, payload, false, None)?;
        Ok(())
    }

    pub(crate) fn close(
        &mut self,
        app: bool,
        err: u64,
        reason: &[u8],
    ) -> Result<(), quiche::Error> {
        info!("[{}] close", self.role());
        self.quiche_conn.close(app, err, reason)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.quiche_conn.is_closed()
    }

    pub(crate) fn peer_error(&self) -> Option<&quiche::ConnectionError> {
        self.quiche_conn.peer_error()
    }

    pub(crate) fn export_tls_keying_material(
        &mut self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, Http3Error> {
        auth::export_tls_keying_material(
            &mut self.quiche_conn.0,
            self.inner.is_server,
            out_len,
            label,
        )
    }

    pub(crate) fn cancel_stream(&mut self, stream_id: u64) {
        let error_code = quiche::h3::WireErrorCode::RequestCancelled as u64;
        let _ = self.quiche_conn.stream_shutdown(stream_id, quiche::Shutdown::Read, error_code);
        let _ = self.quiche_conn.stream_shutdown(stream_id, quiche::Shutdown::Write, error_code);
    }

    pub(crate) fn process_pending_writes(&mut self) -> Result<(), Http3Error> {
        let role = self.role();
        let outgoing_ids = self.inner.stream_manager.outgoing_stream_ids();
        for stream_id in outgoing_ids {
            if let Some(state) = self.inner.stream_manager.get_outgoing_mut(stream_id) {
                let h3_conn = self.h3_conn.as_mut().ok_or(Http3Error::InvalidConnectionID)?;
                let chunks = match state {
                    OutgoingStreamState::SendingBody { chunks } => chunks,
                };

                let mut remove_stream = false;
                while let Some(chunk) = chunks.front_mut() {
                    let body_chunk = chunk.data.get(chunk.offset..).ok_or_else(|| {
                        Http3Error::InternalError("Offset out of bounds".to_string())
                    })?;

                    let mut blocked = false;
                    let sent = match h3_conn.send_body(
                        &mut self.quiche_conn,
                        stream_id,
                        body_chunk,
                        chunk.fin,
                    ) {
                        Ok(n) => n,
                        Err(quiche::h3::Error::Done) => {
                            blocked = true;
                            0
                        }
                        Err(e) => {
                            error!("[{role}] Failed to resume write for stream {stream_id}: {e:?}");
                            remove_stream = true;
                            break;
                        }
                    };

                    chunk.offset += sent;
                    if sent > 0 {
                        trace!(
                            "[{role}] [{stream_id}] Resumed write: +{}/{}",
                            sent,
                            chunk.data.len()
                        );
                    }

                    if chunk.offset >= chunk.data.len() && !blocked {
                        if let Some(mut c) = chunks.pop_front() {
                            if let Some(ack_tx) = c.ack.take() {
                                let _ = ack_tx.send(());
                            }
                        }
                    } else {
                        // Partial write or completely blocked
                        break;
                    }
                }

                if remove_stream || chunks.is_empty() {
                    let _ = self.inner.stream_manager.remove_outgoing(stream_id);
                }
            }
        }
        Ok(())
    }

    #[cfg(not(feature = "blaze"))]
    pub(crate) fn auth_status(&mut self) -> Result<AuthStatus, Http3Error> {
        match &self.auth_mode {
            AuthMode::Unauthenticated => {
                Ok(AuthStatus::PskAuthenticated { selected_identity: PskIdentity([0u8; 8]) })
            }
            AuthMode::PreSharedKey { .. } => {
                Ok(AuthStatus::PskAuthenticated { selected_identity: PskIdentity([0u8; 8]) })
            }
            AuthMode::Client(_) | AuthMode::Server(_) => Err(Http3Error::InternalError(
                "Client/Server auth modes are not supported in stub".to_string(),
            )),
        }
    }

    #[cfg(feature = "blaze")]
    pub(crate) fn auth_status(&mut self) -> Result<AuthStatus, Http3Error> {
        let auth_mode = self.auth_mode.clone();
        match &auth_mode {
            AuthMode::PreSharedKey { key_seed } => {
                let label = auth::DerivedPsk::derive(key_seed)?.identity;
                Ok(AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label) })
            }
            AuthMode::Unauthenticated => {
                let label = auth::DerivedPsk::derive(unified_protocol_common::WELL_KNOWN_PSK_SEED)?
                    .identity;
                Ok(AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label) })
            }
            AuthMode::Server(_) | AuthMode::Client(_) => {
                if self.is_rpk_connection() {
                    return Ok(AuthStatus::MutualRpkAuthenticated);
                }
                let status = self.auth_status_for_psk.lock().unwrap().clone().ok_or_else(|| {
                    Http3Error::InternalError("Authentication status not established".to_string())
                })?;
                Ok(status)
            }
        }
    }

    #[cfg(feature = "blaze")]
    fn is_rpk_connection(&mut self) -> bool {
        if self.quiche_conn.is_server() {
            self.quiche_conn
                .bssl_tls_conn_ref::<bssl_tls::connection::Server, bssl_tls::context::TlsMode>()
                .get_peer_raw_public_key()
                .is_some()
        } else {
            self.quiche_conn
                .bssl_tls_conn_ref::<bssl_tls::connection::Client, bssl_tls::context::TlsMode>()
                .get_peer_raw_public_key()
                .is_some()
        }
    }
}

impl std::fmt::Debug for QuicheHttp3Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("QuicheHttp3Connection")
            .field("local_addr", &self.local_addr())
            .field("remote_addr", &self.remote_addr())
            .field("conn_id", &self.quiche_conn.trace_id())
            .finish()
    }
}
