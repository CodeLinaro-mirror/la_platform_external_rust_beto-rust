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

use crate::{
    AuthStatus, Http3Error, HttpRequest, HttpResponse, PacketReceiver, PacketSender, PeerInfo,
};
use async_trait::async_trait;
use std::net::SocketAddr;

/// A path-migration result event on the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathEvent {
    /// The peer migrated to a new network path.
    PeerMigrated {
        /// The local socket address of the new path.
        local_addr: SocketAddr,
        /// The peer socket address of the new path.
        peer_addr: SocketAddr,
    },
    /// Path validation failed or timed out for a candidate new path.
    FailedValidation {
        /// The local socket address of the candidate new path that failed validation.
        local_addr: SocketAddr,
        /// The peer socket address of the candidate new path that failed validation.
        peer_addr: SocketAddr,
    },
}

/// An event for the HTTP/3 client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Http3ClientEvent {
    /// The client is disconnected.
    OnDisconnected {
        /// Reason for disconnection.
        reason: Option<Vec<u8>>,
    },
    /// A control message was received.
    OnControlMessageReceived(Vec<u8>),
}

/// An event for the HTTP/3 server.
pub enum Http3ServerEvent {
    /// A new QUIC connection is established.
    OnPeerConnected {
        /// Similar to ServerSession, for a connection to a HTTP3 client.
        peer_connection: Box<dyn PeerConnection>,
        /// The authentication status of the connection.
        auth_status: AuthStatus,
    },
    /// The QUIC connection is closed.
    OnPeerDisconnected {
        /// Information about the peer that disconnected.
        peer_info: PeerInfo,
        /// The reason the peer disconnected.
        reason: Option<Vec<u8>>,
    },
    // TODO: WebTransport events
}

/// A trait for a peer connection.
#[async_trait]
pub trait PeerConnection: Send + Sync {
    /// Gets information about the peer.
    fn peer_info(&self) -> &PeerInfo;
    /// Receives an event.
    ///
    /// **Warning**: Like `Http3Client::next_event`, this method must be polled concurrently
    /// with other operations to avoid blocking the connection worker via channel backpressure.
    async fn next_event(&self) -> Option<PeerConnectionEvent>;
    /// Sends a control message.
    async fn send_control_message(&self, message: &[u8]) -> Result<(), Http3Error>;
    /// Exports TLS keying material.
    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, Http3Error>;
}

/// An event for the peer connection.
pub enum PeerConnectionEvent {
    /// An incoming HTTP request.
    Request {
        /// The received HTTP request.
        request: HttpRequest,
        /// The handler to send an HTTP response back to the client.
        responder: Box<dyn HttpResponder>,
    },
    /// A control message was received.
    ControlMessageReceived(Vec<u8>),
    /// A path state change event (e.g. peer migrated, validation failed).
    PathEvent(PathEvent),
    /// The peer connection is disconnected.
    OnDisconnected {
        /// Reason for disconnection.
        reason: Option<Vec<u8>>,
    },
}

/// A handler for sending an HTTP response back to the client.
#[async_trait]
pub trait HttpResponder: Send + Sync {
    /// Sends an HTTP response back to the client.
    async fn respond(self: Box<Self>, response: HttpResponse) -> Result<(), Http3Error>;
}

/// A trait for an HTTP/3 client.
#[async_trait]
pub trait Http3Client: Send + Sync {
    /// Sends a control message to the peer.
    async fn send_control_message(&self, message: &[u8]) -> Result<(), Http3Error>;
    /// Closes the connection.
    ///
    /// # Arguments
    ///
    /// * `reason` - An optional human-readable reason for the closure.
    async fn close(&self, reason: Option<&[u8]>) -> Result<(), Http3Error>;
    /// Connects to the server.
    async fn connect(&self) -> Result<AuthStatus, Http3Error>;
    /// Sends a request.
    ///
    /// If the returned `Future` is dropped before completion, the underlying stream is
    /// canceled (e.g., via `STOP_SENDING` or `RESET_STREAM`).
    async fn send_request(&self, request: HttpRequest) -> Result<HttpResponse, Http3Error>;
    /// Receives an event.
    ///
    /// **Warning**: This method must be polled concurrently with other operations
    /// (e.g., using `tokio::spawn` or `tokio::select!`). The underlying connection worker
    /// has bounded channels for events. Failing to poll this method can result in channel
    /// backpressure, which will deadlock the connection worker and block all other
    /// operations (like processing incoming responses or new requests).
    async fn next_event(&self) -> Option<Http3ClientEvent>;
    /// Exports TLS keying material.
    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, Http3Error>;

    /// Migrates the active QUIC connection path to a new physical link/socket.
    ///
    /// Initiates QUIC path validation (PATH_CHALLENGE / PATH_RESPONSE) on the new path.
    /// Returns `Ok(())` if the new path is validated and promoted to active, or
    /// `Err(Http3Error::PathMigrationFailed)` if path validation fails or times out.
    async fn migrate_path(
        &self,
        new_packet_sender: Box<dyn PacketSender>,
        new_packet_receiver: Box<dyn PacketReceiver>,
        new_local_addr: SocketAddr,
        new_peer_addr: SocketAddr,
    ) -> Result<(), Http3Error>;
}

/// A trait for an HTTP/3 server.
#[async_trait]
pub trait Http3Server: Send + Sync {
    /// Sends a control message to the peer.
    async fn send_control_message(
        &self,
        peer_info: PeerInfo,
        message: &[u8],
    ) -> Result<(), Http3Error>;
    /// Closes all active connections.
    ///
    /// # Arguments
    ///
    /// * `reason` - An optional human-readable reason for the closure.
    async fn close(&self, reason: Option<&[u8]>) -> Result<(), Http3Error>;

    /// Receives an event.
    ///
    /// **Warning**: Similar to `Http3Client::next_event`, this method must be polled
    /// concurrently to avoid deadlocks in the server's connection worker.
    async fn next_event(&self) -> Option<Http3ServerEvent>;

    /// Registers a new packet I/O channel for receiving and sending QUIC datagrams.
    async fn add_packet_io(
        &self,
        new_packet_sender: Box<dyn PacketSender>,
        new_packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
    ) -> Result<(), Http3Error>;

    /// Deregisters a packet I/O channel on the server.
    ///
    /// The specified local address is placed in a draining state where new incoming
    /// connection handshakes are rejected, while existing connections continue uninterrupted.
    /// Once all active connections on this address migrate or close, the packet I/O handles
    /// and background receiver tasks are automatically dropped.
    async fn remove_packet_io(&self, local_addr: SocketAddr) -> Result<(), Http3Error>;
}
