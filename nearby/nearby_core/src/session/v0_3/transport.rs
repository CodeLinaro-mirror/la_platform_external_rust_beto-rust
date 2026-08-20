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

#![allow(dead_code, unused)]

pub(super) mod auth;
pub(super) mod client;
pub(super) mod control;
pub(super) mod factory;
pub(super) mod quic_connection;
pub(super) mod server;
pub(super) mod utils;

use crate::medium::ServerSocket;
use crate::{
    ClientSessionId, DeviceInfo, DeviceToDeviceError, HttpRequest, HttpResponse,
    WebTransportSession,
};
use async_trait::async_trait;
pub(super) use auth::*;
pub(super) use control::*;
use http3::v2::HttpResponder;
use http3::{Http3Error, HttpRequest as Http3Request, HttpResponse as Http3Response};
use identity_codec::types::DeviceUniqueId;
pub(super) use quic_connection::*;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Handles HTTP / WebTransport request execution (used by ClientPeerTransport).
#[async_trait]
pub(super) trait HttpRequestSender: Send + Sync {
    async fn send_request(&self, request: Http3Request) -> Result<Http3Response, Http3Error>;
}

/// Receiver for incoming HTTP/3 requests and responders.
pub(super) type HttpRequestReceiver = mpsc::Receiver<(Http3Request, Box<dyn HttpResponder>)>;

/// Type representing the internal socket identifier.
pub(super) type ServerSocketId = u64;

/// Handles transport listener configuration and incoming peer session notifications.
#[async_trait]
#[cfg_attr(test, mockall::automock)]
pub(super) trait TransportFactory: Send + Sync {
    fn get_client_peer_transport(
        &self,
        request_sender: Arc<dyn HttpRequestSender>,
    ) -> Box<dyn ClientPeerTransport>;
    fn get_server_peer_transport(
        &self,
        request_rx: HttpRequestReceiver,
    ) -> Box<dyn ServerPeerTransport>;

    /// Sets up and binds transport server listeners for incoming connections on the given server sockets.
    async fn setup_transport_server(
        &self,
        socket_id: ServerSocketId,
        server_socket: ServerSocket,
    ) -> Result<(), TransportError>;

    /// Takes the receiver that yields the server-side peer connection across any supported medium or server socket,
    /// along with the pre-negotiated AuthContext from the handshake.
    fn take_incoming_peer_connection_receiver(
        &mut self,
    ) -> Option<mpsc::Receiver<IncomingPeerConnection>>;
}

/// Struct representing an incoming unauthenticated server connection.
pub(super) struct IncomingPeerConnection {
    /// Unique peer ID.
    pub(super) device_unique_id: DeviceUniqueId,
    /// Device information associated with the connected peer.
    pub(super) device_info: DeviceInfo,
    /// The parent server socket ID.
    pub(super) server_socket_id: ServerSocketId,
    /// Underling QUIC connection handle.
    pub(super) quic_connection: Box<dyn IncomingQuicConnection>,
}

/// Handles sending control messages and data payloads from the local client to the remote server.
#[async_trait]
#[allow(dead_code)]
pub(super) trait ClientPeerTransport: Send + Sync {
    /// Sends an HTTP request message to the peer.
    async fn send_http_request(
        &self,
        client_session_id: u64,
        request: HttpRequest,
    ) -> Result<HttpResponse, TransportError>;

    /// Creates a WebTransport session over this transport.
    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError>;
}

use crate::api::HttpRequestHandler;

/// Handles receiving control signals and incoming HTTP requests on the server side from a client.
#[async_trait]
#[allow(dead_code)]
pub(super) trait ServerPeerTransport: Send + Sync {
    /// Takes the receiver stream yielding incoming HTTP requests from the peer.
    fn take_http_request_receiver(
        &mut self,
    ) -> Option<mpsc::Receiver<(ClientSessionId, Box<dyn HttpRequestHandler>)>>;
}

/// Error returned by transport operations.
#[derive(thiserror::Error, Debug, Clone)]
#[allow(dead_code)]
pub(crate) enum TransportError {
    /// No active transport is available.
    #[error("No active transport is available: {0}")]
    TransportUnavailable(String),
    /// Control message was not recognized.
    #[error("unknown control message: {0}")]
    UnknownControlMessage(String),
    /// Internal error.
    #[error("internal error: {0}")]
    InternalError(String),
    /// HTTP/3 protocol or transfer error.
    #[error("HTTP/3 error: {0}")]
    Http3(Arc<http3::Http3Error>),
    /// The connection was broken.
    #[error("connection broken: {0}")]
    ConnectionBroken(String),
}

#[cfg(test)]
mod tests;
