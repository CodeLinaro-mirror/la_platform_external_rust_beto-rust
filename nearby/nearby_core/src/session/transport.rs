// Copyright 2026 Google LLC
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

#![allow(dead_code, unused_imports)]
pub(super) mod auth;
pub(super) mod client_transport;
use client_transport::TransportClientWrapper;
pub(super) use factory::TransportFactoryImpl;
pub(super) mod control;
pub(super) mod factory;
pub(super) mod multiplexing_packet_io;
pub(super) mod server_transport;
pub(super) mod state;
pub(super) mod stream_packet_io;
pub(super) mod utils;

pub(super) use auth::{SecurityContext, TlsSecurityContext};
pub(super) use client_transport::{ActiveClient, ClientTransportState, PeerTransportClientImpl};
pub(super) use server_transport::{
    PeerConnectionBundle, PeerConnectionWrapper, PeerTransportServerImpl, ServerTransportState,
};
pub(super) use state::{
    modify_transport_state, wait_for_pairing_complete, wait_for_pin, SupplementaryPairingState,
    TransportState, TransportStateContext,
};

use crate::api::DeviceInfo;
use crate::api::DeviceToDeviceError;
use crate::api::{ClientSessionId, ServiceId as ServiceIdV2, SessionConfig};
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::medium::{IncomingConnectionListener, ServerSocket};

use async_trait::async_trait;
#[cfg(test)]
use mockall::automock;
use std::sync::Arc;

/// A bundle representing a new incoming peer connection from a transport server.
pub(super) struct IncomingPeerConnection {
    /// The unique ID of the connecting peer.
    pub device_unique_id: DeviceUniqueId,
    /// The active HTTP/3 peer connection wrapper.
    pub connection: PeerConnectionWrapper,
    /// The TLS security context, if the connection is authenticated via TLS. None means unauthenticated during tls handshake.
    pub tls_security_context: Option<TlsSecurityContext>,
}

/// Factory for establishing client and server peer transport layers over physical or logical mediums.
#[async_trait]
#[cfg_attr(test, automock)]
pub(super) trait TransportFactory: Send + Sync {
    /// Creates a client peer transport for the given device unique ID.
    fn create_peer_transport_client(
        &self,
        device_unique_id: DeviceUniqueId,
        // Used for trigger upper layer cleanup when transport is disconnected.
        cleanup_tx: tokio::sync::mpsc::Sender<()>,
    ) -> Box<dyn ClientPeerTransport>;

    /// Creates a server peer transport for the given device unique ID.
    fn create_peer_transport_server(
        &self,
        device_unique_id: DeviceUniqueId,
        // Used for trigger upper layer cleanup when transport is disconnected.
        cleanup_tx: tokio::sync::mpsc::Sender<()>,
    ) -> Box<dyn ServerPeerTransport>;

    /// Sets up and binds transport server listeners for incoming connections on the given server sockets.
    async fn setup_transport_server(
        &self,
        listener: Box<dyn IncomingConnectionListener>,
    ) -> Result<(), TransportError>;

    /// Takes the receiver that yields the server-side peer connection across any supported medium or server socket.
    fn take_incoming_peer_connection_receiver(
        &mut self,
    ) -> Option<tokio::sync::mpsc::Receiver<IncomingPeerConnection>>;

    /// Takes a receiver that emits an event when all http servers shut down.
    fn take_server_shutdown_receiver(&mut self) -> Option<tokio::sync::mpsc::Receiver<()>>;

    /// Returns true if there are any active transport servers (e.g., listening HTTP/3 servers).
    fn has_active_servers(&self) -> bool;
}

/// Readiness state of the underlying transport connection for L2 signaling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TransportReadiness {
    /// Transport is established and ready to transmit data.
    Ready,
    /// Transport is unavailable.
    NotReady,
}

/// Interface representing a connected client peer transport session supporting request transmission and socket upgrades.
#[async_trait]
#[cfg_attr(test, automock)]
pub(super) trait ClientPeerTransport: Send + Sync {
    /// Returns the unique ID of the connected peer.
    fn device_unique_id(&self) -> DeviceUniqueId;

    /// Notifies the server side of the creation of the client session and perform post-handshake
    /// authentication steps per requirements on both sides.
    async fn create_and_authenticate_client_session(
        &self,
        client_session_id: ClientSessionId,
        service_id: ServiceIdV2,
        connection_constraints: crate::session::data_link::ConnectionConstraints,
        session_config: SessionConfig,
    ) -> Result<SessionAuthenticationResult, TransportError>;

    /// Notifies the server side of the closing of the client session.
    ///
    /// The `active_client` parameter accepts an optional retained reference to the
    /// [`TransportClientWrapper`] taken via [`Self::take_active_client_and_disconnect`].
    /// When `Some(wrapper)` is provided, the `CloseSession` control frame is transmitted
    /// via that wrapper even though the transport state has already transitioned synchronously
    /// to `Disconnected` under the session manager map locks.
    /// When `None` is provided, the method attempts to use whatever active client is currently
    /// in `self.inner.state`.
    async fn close_client_session(
        &self,
        client_session_id: ClientSessionId,
        active_client: Option<std::sync::Arc<TransportClientWrapper>>,
    ) -> Result<(), TransportError>;

    /// Takes the migration initiator for managing medium migrations.
    fn take_migration_initiator(
        &self,
    ) -> Option<Box<dyn crate::session::data_link::MediumMigrationInitiator>>;

    /// Checks if the active client is available.
    async fn active_client_available(&self) -> bool;

    /// Updates the transport with a new underlying socket or None to reset.
    async fn update_with_new_socket(
        &self,
        client_link: Option<crate::session::data_link::ConnectionPath>,
    ) -> Result<(), TransportError>;

    /// Disconnects and resets the transport while taking and returning the active client (if any).
    fn take_active_client_and_disconnect(&self) -> Option<std::sync::Arc<TransportClientWrapper>>;

    /// Notifies the transport that the user has accepted the PIN code comparison.
    async fn on_pin_compare_accepted(&self) -> Result<(), TransportError>;

    /// Notifies the transport that the user has rejected the PIN code comparison.
    async fn on_pin_compare_rejected(&self);

    /// Sends an HTTP request message to the peer.
    async fn send_http_request(
        &self,
        client_session_id: ClientSessionId,
        request: crate::api::HttpRequest,
    ) -> Result<crate::api::HttpResponse, TransportError>;

    /// Sets the expected identity handle for peer authentication.
    async fn set_identity_handle(&self, handle: Option<IdentityHandle>);
}

/// Information about an incoming server session established by a peer.
pub(super) struct IncomingServerSession {
    /// The service ID that the session is for.
    pub(super) service_id: crate::api::ServiceId,
    /// The established client session (from the server's perspective).
    pub(super) session: Box<dyn crate::api::ServerSideClientSession>,
    /// Unsecured metadata provided by the peer during session establishment.
    pub(super) unsecured_metadata: Option<Vec<u8>>,
    /// The authentication result of the session establishment process.
    pub(super) auth_result: SessionAuthenticationResult,
    /// The unique identifier of the peer device initiating the session.
    pub(super) device_unique_id: DeviceUniqueId,
}

/// Interface representing a connected server peer transport session supporting response transmission.
#[async_trait]
#[cfg_attr(test, automock)]
pub(super) trait ServerPeerTransport: Send + Sync {
    /// Returns the unique ID of the connected peer.
    fn device_unique_id(&self) -> DeviceUniqueId;

    /// Returns device information associated with the connected peer.
    fn device_info(&self) -> &DeviceInfo;

    /// Takes the migration responder for managing medium migrations.
    fn take_migration_responder(
        &self,
    ) -> Option<Box<dyn crate::session::data_link::MediumMigrationResponder>>;

    /// Notifies the transport that the user has accepted the PIN code comparison.
    async fn on_pin_compare_accepted(&self) -> Result<(), TransportError>;

    /// Notifies the transport that the user has rejected the PIN code comparison.
    async fn on_pin_compare_rejected(&self);

    /// Updates the server transport with a new peer connection wrapper.
    async fn update_with_new_peer_connection(
        &self,
        peer_connection: PeerConnectionWrapper,
        tls_security_context: Option<TlsSecurityContext>,
    ) -> Result<(), TransportError>;

    /// Takes a receiver that yields incoming server sessions established by the peer.
    fn take_incoming_server_session_rx(
        &self,
    ) -> Option<tokio::sync::mpsc::Receiver<IncomingServerSession>>;

    /// Returns true if there is an active peer connection.
    fn has_active_peer_connection(&self) -> bool;
}

/// Represents the result of a successful session-level authentication attempt.
/// Unauthenticated is not in this enum, since it will be reported as an AuthenticationFailed error.
pub(super) enum SessionAuthenticationResult {
    /// The session has been successfully authenticated.
    Authenticated,
    /// PIN code comparison is required to establish trust.
    PinCodeCompareRequired {
        /// A trait object for validating the PIN code.
        pin_code: String,
        peer_unsecured_metadata: String,
        pin_code_comparer: Box<dyn std::any::Any + Send + Sync>,
    },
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
    /// Authentication failed.
    #[error("authentication failure: {0}")]
    AuthenticationFailed(String),
    /// HTTP/3 protocol or transfer error.
    #[error("HTTP/3 error: {0}")]
    Http3(std::sync::Arc<http3::Http3Error>),
    /// The connection was broken.
    #[error("connection broken: {0}")]
    ConnectionBroken(String),
}

#[cfg(test)]
mod tests;
