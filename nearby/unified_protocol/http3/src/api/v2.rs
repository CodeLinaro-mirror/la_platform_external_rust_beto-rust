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

use crate::{Http3Error, HttpRequest, HttpResponse, PeerInfo};
use async_trait::async_trait;

/// An event for the HTTP/3 client.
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
    async fn connect(&self) -> Result<(), Http3Error>;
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
}
