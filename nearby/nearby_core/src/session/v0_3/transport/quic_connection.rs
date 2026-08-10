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

use crate::api::{AuthenticationPolicy, ServerSideClientSessionEvent};
use crate::medium::{ConnectionMedium, Network, ServerSocket};
use crate::session::v0_3::transport::{
    AuthContext, AuthLevel, AuthState, AuthenticationController, DeviceAttestationState, PinCode,
    PinCompareData, PskAuthState, PublicKeyAuthState,
};
use crate::session::v0_3::transport::{ClientPeerTransport, ServerPeerTransport, TransportError};
use crate::session::SessionError;
use crate::{ClientSessionId, OptimizationProfile};
use async_trait::async_trait;
use identity_manager::types::IdentityHandle;
use std::fmt::Debug;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use unified_protocol_common::ServiceId;

pub(super) type TlsAuthStatus = unified_protocol_common::AuthStatus;

pub(crate) mod incoming;
pub(crate) mod outgoing;

pub(crate) use incoming::IncomingQuicConnectionImpl;
pub(crate) use outgoing::OutgoingQuicConnectionImpl;
/// A factory for creating and managing secure QUIC connections.
#[async_trait]
#[cfg_attr(test, mockall::automock)]
pub(crate) trait QuicConnectionFactory: Send + Sync {
    /// Establishes an outgoing secure QUIC connection to the specified server address.
    async fn try_connect(
        &self,
        server_addr: SocketAddr,
        network: Option<Arc<dyn Network>>,
        identity_handle: Option<IdentityHandle>,
    ) -> Result<Box<dyn OutgoingQuicConnection>, TransportError>;

    /// Listens to an incoming server socket, converting it into server-side incoming HTTP connections.
    fn listen_to_server_socket(
        &self,
        server_socket: ServerSocket,
    ) -> mpsc::Receiver<Box<dyn IncomingQuicConnection>>;
}

/// Events surfaced from an incoming QUIC connection to the supervising DeviceSession.
pub(crate) enum IncomingSessionEvent {
    /// A pre-session PIN comparison challenge arrived over the Control Channel.
    PinCodeCompareRequired { service_id: ServiceId, unsecured_metadata: Option<Vec<u8>> },
    /// An HTTP/3 session open request arrived with raw session stream receiver.
    SessionOpened {
        service_id: ServiceId,
        client_session_id: ClientSessionId,
        event_rx: mpsc::Receiver<ServerSideClientSessionEvent>,
        unsecured_metadata: Option<Vec<u8>>,
    },
    /// An incoming session was closed by the remote peer.
    SessionClosed { session_id: u64 },
}

/// Base trait representing common capabilities of an individual QUIC connection endpoint.
#[async_trait]
pub(crate) trait QuicConnection: Send + Sync {
    /// The medium that this connection is using.
    fn connection_medium(&self) -> ConnectionMedium;

    /// Retrieves the TLS authentication status associated with this connection.
    fn tls_auth_status(&self) -> TlsAuthStatus;

    /// Returns a watch receiver of the active/inactive state of this connection.
    fn active_state(&self) -> watch::Receiver<bool>;

    /// Takes the receiver that yields incoming control frames.
    fn take_control_frame_rx(
        &self,
    ) -> Option<tokio::sync::mpsc::Receiver<up_wire_proto::proto::v0_3::ControlFrame>> {
        None
    }

    /// Returns the receiver that yields incoming control frames.
    fn return_control_frame_rx(
        &self,
        _rx: tokio::sync::mpsc::Receiver<up_wire_proto::proto::v0_3::ControlFrame>,
    ) {
    }

    /// Sends a control frame over this connection.
    async fn send_control_frame(
        &self,
        _frame: up_wire_proto::proto::v0_3::ControlFrame,
    ) -> Result<(), TransportError> {
        Err(TransportError::InternalError("Not implemented".into()))
    }

    /// Exports keying material derived from the TLS handshake secrets.
    async fn export_keying_material(
        &self,
        label: &str,
        context: &[u8],
        length: usize,
    ) -> Result<Vec<u8>, TransportError>;
}

/// Represents the outgoing QUIC connection (initiator role).
#[async_trait]
#[cfg_attr(test, mockall::automock)]
pub(crate) trait OutgoingQuicConnection: QuicConnection {
    /// Creates or retrieves a client peer transport context bound to this connection.
    async fn get_client_transport(&self) -> Result<Box<dyn ClientPeerTransport>, SessionError>;
}

/// Represents the incoming capability of a QUIC connection (responder role).
#[async_trait]
#[cfg_attr(test, mockall::automock)]
pub(crate) trait IncomingQuicConnection: QuicConnection {
    /// Retrieves the server peer transport if it exists.
    async fn get_server_transport(
        &self,
    ) -> Result<Option<Box<dyn ServerPeerTransport>>, SessionError>;
}

/// Abstract representation of a secure QUIC connection between two devices.
#[async_trait]
#[cfg_attr(test, mockall::automock)]
pub(crate) trait ComposedQuicConnection: Send + Sync {
    /// Access the outgoing connection handle, if present.
    fn outgoing(&self) -> Option<Arc<dyn OutgoingQuicConnection>> {
        None
    }

    /// Access the incoming connection handle, if present.
    fn incoming(&self) -> Option<Arc<dyn IncomingQuicConnection>> {
        None
    }

    /// Shared authentication context across all capabilities.
    fn auth_context(&self) -> Arc<dyn AuthContext>;

    /// Authentication controller for driving authentication handshakes.
    fn auth_controller(&self) -> Option<Arc<dyn AuthenticationController>> {
        None
    }

    /// Closes a specific logical client session over the connection.
    async fn close_client_session(&self, session_id: u64);

    /// Awaits notification of a client session closed by the remote peer.
    async fn on_session_closed(&self) -> Option<u64>;

    /// Retrieves the control channel handle for signaling.
    fn control_channel(&self) -> Arc<ControlChannel>;

    /// Composite active state watcher (OR logic for Bidirectional).
    fn active_state(&self) -> watch::Receiver<bool>;

    /// The medium that this connection is using.
    fn connection_medium(&self) -> ConnectionMedium {
        ConnectionMedium::BleL2cap
    }
    /// Creates or retrieves a client peer transport context bound to this connection.
    async fn get_client_transport(&self) -> Result<Box<dyn ClientPeerTransport>, SessionError> {
        Err(SessionError::Transport(TransportError::TransportUnavailable(
            "Client transport not available".into(),
        )))
    }

    /// Injects an incoming QUIC connection into this composed connection.
    fn inject_incoming(
        &self,
        _incoming: Box<dyn IncomingQuicConnection>,
    ) -> Result<(), TransportError> {
        Err(TransportError::InternalError("Not supported on this connection type".into()))
    }

    /// Injects an outgoing QUIC connection into this composed connection.
    fn inject_outgoing(
        &self,
        _outgoing: Box<dyn OutgoingQuicConnection>,
    ) -> Result<(), TransportError> {
        Err(TransportError::InternalError("Not supported on this connection type".into()))
    }

    /// Creates or retrieves a server peer transport context bound to this connection.
    async fn get_server_transport(
        &self,
    ) -> Result<Option<Box<dyn ServerPeerTransport>>, SessionError> {
        Err(SessionError::Transport(TransportError::TransportUnavailable(
            "no incoming connection".into(),
        )))
    }

    /// Requests establishment of a logical client session on the remote peer, incorporating
    /// any post-handshake authentication steps configured for the session.
    async fn open_client_session(
        &self,
        _service_id: ServiceId,
        _client_session_id: u64,
        _optimization_profile: OptimizationProfile,
        _auth_policy: AuthenticationPolicy,
        _session_metadata: Option<Vec<u8>>,
    ) -> Result<Option<Vec<u8>>, SessionError> {
        Err(SessionError::Transport(TransportError::TransportUnavailable(
            "no outgoing connection".into(),
        )))
    }

    /// Takes the receiver that yields incoming session events.
    fn take_incoming_session_receiver(&self) -> Option<mpsc::Receiver<IncomingSessionEvent>> {
        None
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use self::tests::mock::FakeQuicConnection;
pub(crate) use super::control::*;
