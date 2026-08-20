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

//! This module defines the traits and data structures for managing data links between devices,
//! roughly corresponding to OSI Layer 2.
//!
//! The [`DeviceDataLink`] is responsible for establishing and maintaining the physical connection
//! between devices, as well as handling medium migrations (e.g., upgrading from BLE to Wi-Fi Direct).
//!
//! [`DataLinkFactory`] is used to create these links, handling both incoming and outgoing
//! connection scenarios and attempting to reuse established links where possible.
mod factory;
mod link_impl;
#[allow(dead_code)]
mod state;

pub(crate) use factory::DataLinkFactoryImpl;

use crate::medium::{ConnectionInfo, ConnectionMedium, IncomingConnectionListener, PhysicalSocket};
use crate::AlreadySubscribed;
use async_trait::async_trait;
mod connection_constraints;
use crate::session::transport::TransportReadiness;
pub(super) use connection_constraints::ConnectionConstraints;
use identity_manager::types::BroadcastSessionId;
#[cfg(test)]
use mockall::automock;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;
use unified_protocol_common::UdpSocket;

/// A factory for creating and establishing data links.
///
/// It handles both initiating outgoing connections and managing incoming connections
/// that have already been established at a lower level.
#[async_trait]
#[cfg_attr(test, automock)]
pub(super) trait DataLinkFactory: Send + Sync {
    /// Creates a new data link for an incoming or outgoing connection.
    ///
    /// The `incoming_link_status` (the already established socket) is provided for incoming connections,
    /// or `None` when initiating with an outgoing connection. `migration_initiator` and `migration_responder`
    /// are passed in to handle medium migration signaling with the peer device.
    #[allow(unused)]
    fn create(
        &self,
        connection_info_list_observer: watch::Receiver<Vec<ConnectionInfo>>,
        migration_initiator: Box<dyn MediumMigrationInitiator>,
        migration_responder: Box<dyn MediumMigrationResponder>,
    ) -> Box<dyn DeviceDataLink>;

    /// Returns a receiver for incoming connection listeners emitted by the factory.
    ///
    /// These listeners typically represent server-side sockets or ad-hoc networks (like Wi-Fi Direct)
    /// that are ready to accept incoming peer connections. The upper layer (e.g., SessionManager)
    /// should consume these listeners and register them with the transport layer.
    ///
    /// This method returns `Some` only once; subsequent calls will return `None`.
    #[allow(dead_code)]
    fn take_incoming_connection_receiver(
        &mut self,
    ) -> Option<mpsc::Receiver<Box<dyn IncomingConnectionListener>>>;

    #[allow(dead_code)]
    fn take_temp_session_id_receiver(&mut self) -> Option<mpsc::Receiver<BroadcastSessionId>>;
}

/// Represents a data link between the local device and a remote device.
///
/// It manages the lifecycle of the underlying physical connection and handles
/// requests to change or upgrade the connection medium based on bandwidth constraints.
/// A single `DeviceDataLink` may manage both a client-side (outgoing) and a server-side (incoming)
/// physical link, attempting to reuse or migrate between them.
#[async_trait]
#[allow(unused)]
#[cfg_attr(test, automock)]
pub(super) trait DeviceDataLink: Send + Sync + 'static {
    /// Updates the connection constraints, potentially triggering a medium upgrade or downgrade.
    ///
    /// Changing the constraints (e.g., from `LowBandwidth` to `HighBandwidth`) will re-evaluate
    /// available mediums and initiate a migration handshake if the current medium does not
    /// meet the new requirements.
    ///
    /// # Concurrency
    /// If this method is called again before a previous call has completed, the subsequent call
    /// will "join" the ongoing operation. The system will wait for the transition targeting the
    /// latest constraints to reach a steady state.
    /// The client-side link update receiver returns `ClientSideLinkResult`. If the request ID in
    /// the result is larger or equal to the requested, it's a result that applies to the constraint update request.
    async fn update_connection_constraints(
        &self,
        request_id: RequestId,
        connection_constraints: ConnectionConstraints,
    );

    /// Returns a receiver for client-side link updates triggered by the peer (responder side).
    ///
    /// This receiver is used to notify the session layer when the remote peer initiates a medium
    /// migration (e.g., requesting a transition to an ad-hoc Wi-Fi network). When the migration
    /// is accepted and a new physical connection is established, the data link layer emits an
    /// update via this receiver to ask the session manager to migrate active sessions to the
    /// new socket.
    ///
    /// # Note
    /// This receiver only handles updates for migrations where the local device is the **responder**.
    /// Migrations initiated locally are controlled and reported directly by the
    /// [`Self::update_connection_constraints`] method.
    fn take_client_side_link_update_receiver(
        &mut self,
    ) -> Option<mpsc::Receiver<ClientSideLinkResult>>;

    /// Terminates all outgoing links and cancels any ongoing connection or migration attempts.
    async fn disconnect(&self);
}

/// Constraint update is cancellable and sequential, use an ID so that the provided socket can be matched to the constraint-update request.
///
/// The number keeps increasing when update_connection_constraints is called.
pub(super) type RequestId = u64;

/// Information about the current Wi-Fi infrastructure station state.
#[allow(unused)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct WifiInfraSta {
    /// The frequency of the access point.
    pub(super) ap_frequency: u32,
    /// The BSSID of the access point.
    pub(super) bssid: [u8; 6],
    /// Whether TDLS (Tunneled Direct Link Setup) is supported.
    pub(super) is_tdls_supported: bool,
}

/// Interface for initiating medium migration handshakes with a peer device.
#[async_trait]
#[cfg_attr(test, automock)]
#[allow(unused)]
pub(super) trait MediumMigrationInitiator: Send + Sync {
    /// Returns a receiver for monitoring the underlying transport connection readiness.
    fn status(&self) -> watch::Receiver<TransportReadiness>;

    /// Requests the peer to negotiate an ad-hoc Wi-Fi connection (Wi-Fi Direct or Aware).
    async fn request_adhoc_wifi(
        &self,
        adhoc_wifi_capabilities: AdhocWifiCapabilities,
        nonce: i64,
        prefers_group_owner: bool,
        cancellation_token: CancellationToken,
    ) -> Result<AdhocWifiNegotiationResult, std::io::Error>;

    /// Invites the peer to join an already existing ad-hoc network.
    async fn invite_join_existing_network(
        &self,
        credentials: AdhocWifiCredentials,
        nonce: i64,
        cancellation_token: CancellationToken,
    ) -> Result<AdhocWifiInviteResult, std::io::Error>;

    /// Requests the peer to switch to lower power mediums (e.g., BLE or LAN).
    async fn request_low_power_mediums(
        &self,
        wifi_infra_sta: Option<WifiInfraSta>,
    ) -> Result<LowPowerMigrationResult, std::io::Error>;

    /// Aborts any ongoing migration attempt.
    async fn abort(&self, nonce: i64);
}

/// Events received from a peer requesting a medium migration.
#[allow(unused)]
pub(super) enum MigrationResponderEvent {
    /// Peer requested an ad-hoc Wi-Fi negotiation.
    AdhocWifiRequested {
        adhoc_wifi_capabilities: AdhocWifiCapabilities,
        nonce: i64,
        prefers_group_owner: bool,
    },
    /// Peer invited us to an existing ad-hoc network.
    AdhocWifiInvited { credentials: AdhocWifiCredentials, nonce: i64 },
    /// Peer requested a switch to low power mediums.
    LowPowerMediumsRequested { wifi_infra_sta: Option<WifiInfraSta> },
    /// Peer aborted the active migration setup transaction.
    Abort { nonce: i64 },
}

/// Interface for responding to medium migration requests from a peer device.
#[async_trait]
#[cfg_attr(test, automock)]
#[allow(unused)]
pub(super) trait MediumMigrationResponder: Send + Sync {
    /// Returns a receiver for monitoring the underlying transport connection readiness.
    fn status(&self) -> watch::Receiver<TransportReadiness>;

    /// Responds to an ad-hoc Wi-Fi negotiation request.
    async fn respond_to_adhoc_wifi(
        &self,
        result: AdhocWifiNegotiationResult,
    ) -> Result<(), std::io::Error>;

    /// Responds to an invitation to join an existing ad-hoc network.
    async fn respond_to_adhoc_wifi_invite(
        &self,
        result: AdhocWifiInviteResult,
    ) -> Result<(), std::io::Error>;

    /// Responds to a request to switch to low power mediums.
    async fn respond_to_low_power_mediums(
        &self,
        result: LowPowerMigrationResult,
    ) -> Result<(), std::io::Error>;

    fn migration_event_receiver(
        &mut self,
    ) -> Result<mpsc::Receiver<MigrationResponderEvent>, AlreadySubscribed>;
}

/// Capabilities for ad-hoc Wi-Fi mediums.
#[allow(unused)]
pub(super) struct AdhocWifiCapabilities {
    pub(super) wifi_direct_capabilities: Option<WifiDirectCapabilities>,
    pub(super) wifi_aware_capabilities: Option<WifiAwareCapabilities>,
}

/// Capabilities for Wi-Fi Direct.
#[allow(unused)]
pub(super) struct WifiDirectCapabilities {
    pub(super) usable_frequencies: Vec<u32>,
    pub(super) group_owner_preference: GroupOwnerPreference,
    pub(super) connected_ap_frequency: Option<u32>,
}

/// Preferences for who should be the Group Owner in a Wi-Fi Direct group.
#[derive(Debug, PartialEq, Eq, Clone)]
#[allow(unused)]
pub(super) enum GroupOwnerPreference {
    NotPreferred,
    Preferred,
}

/// Capabilities for Wi-Fi Aware.
#[allow(unused)]
pub(super) struct WifiAwareCapabilities {
    pub(super) usable_frequencies: Vec<u32>,
    pub(super) wifi_aware_mode: WiFiAwareMode,
}

/// Operating mode for Wi-Fi Aware.
#[derive(Debug, PartialEq, Eq, Clone)]
#[allow(unused)]
pub(super) enum WiFiAwareMode {
    Unspecified,
    ServerPublishes,
    ClientPublishes,
}

/// Result of an ad-hoc Wi-Fi negotiation.
#[allow(unused)]
pub(super) enum AdhocWifiNegotiationResult {
    /// The negotiation was accepted with specific credentials.
    Accept {
        credentials: AdhocWifiCredentials,
        initiator_as_host: bool,
        server_info_receiver: oneshot::Receiver<SocketAddr>,
    },
    /// The negotiation was rejected.
    Reject,
}

impl std::fmt::Debug for AdhocWifiNegotiationResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Accept { credentials, initiator_as_host, .. } => f
                .debug_struct("Accept")
                .field("credentials", credentials)
                .field("initiator_as_host", initiator_as_host)
                .finish(),
            Self::Reject => write!(f, "Reject"),
        }
    }
}

/// Result of an invitation to join an ad-hoc network.
#[allow(unused)]
pub(super) enum AdhocWifiInviteResult {
    /// Invitation accepted.
    Join { server_info_receiver: oneshot::Receiver<SocketAddr> },
    /// Invitation rejected.
    Reject,
}

/// Result of a low-power migration request.
#[allow(unused)]
pub(super) enum LowPowerMigrationResult {
    /// Temporary brodcast session ID that the initiator can use to discover.
    TempSessionId(BroadcastSessionId),
    /// Request rejected.
    Reject,
}

pub(crate) use crate::medium::adhoc_network::AdhocWifiCredentials;

/// A connectionless or connected UDP socket, bundled with its underlying medium and an optional network lifetime handle.
#[derive(Clone)]
pub(super) struct UdpClientSocket {
    pub(super) socket: Arc<dyn UdpSocket>,
    pub(super) medium: ConnectionMedium,
    _handle: Option<crate::medium::adhoc_network::AdhocNetworkHandle>,
}

impl UdpClientSocket {
    pub(super) fn new(
        socket: Arc<dyn UdpSocket>,
        medium: ConnectionMedium,
        handle: Option<crate::medium::adhoc_network::AdhocNetworkHandle>,
    ) -> Self {
        Self { socket, medium, _handle: handle }
    }
}

/// The connected socket exposed by the DataLink.
#[allow(unused)]
#[derive(Clone)]
pub(super) enum ClientSocket {
    /// A point-to-point stream-based socket (e.g., BLE L2CAP or Bluetooth RFCOMM).
    Custom(Arc<dyn PhysicalSocket>),
    /// A connectionless or connected UDP socket, bundled with its underlying medium.
    Udp(UdpClientSocket),
}

impl ClientSocket {
    /// Returns the underlying connection medium for this socket.
    #[allow(dead_code)]
    pub(super) fn medium(&self) -> ConnectionMedium {
        match self {
            Self::Custom(s) => s.medium(),
            Self::Udp(udp_socket) => udp_socket.medium,
        }
    }
}

impl std::fmt::Debug for ClientSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Custom(s) => f.debug_tuple("Custom").field(&s.medium()).finish(),
            Self::Udp(udp_socket) => f
                .debug_struct("Udp")
                .field("socket", &udp_socket.socket)
                .field("medium", &udp_socket.medium)
                .finish(),
        }
    }
}

/// The outcome of updating connection constraints or background link state.
#[derive(Debug)]
#[allow(dead_code)]
pub(super) struct ClientSideLinkResult {
    pub(super) request_id: RequestId,
    /// The available client-side link, if a physical connection is active.
    pub(super) client_side_link: Option<ConnectionPath>,
    /// The error encountered during connection or migration, if the requested constraints could not be fully met.
    pub(super) error: Option<DataLinkError>,
}

/// Unique identifier for a socket within the data link.
pub(super) type ConnectionId = u64;

/// Represents physical link path.
///
/// This is used to notify the session layer that a new socket is available for communication,
/// often as a result of a medium migration.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(super) struct ConnectionPath {
    /// Open sockets can be reused. The same socket is always associated with the same `ConnectionId`.
    pub(super) connection_id: ConnectionId,
    /// The new socket to be used for future session communication.
    pub(super) socket: ClientSocket,
    /// A sender to report the activity state of sessions using this specific socket.
    /// The data link layer uses the corresponding receiver to decide when it's safe to close the socket.
    session_activity_sender: watch::Sender<SessionActivityState>,
}

#[allow(dead_code)]
impl ConnectionPath {
    /// Creates a new `ClientSideLink` with the given socket.
    /// Returns the update and a receiver to monitor session activity on this link.
    pub(super) fn new(
        connection_id: ConnectionId,
        socket: ClientSocket,
    ) -> (Self, watch::Receiver<SessionActivityState>) {
        let (tx, rx) = watch::channel(SessionActivityState::Active);
        (Self { connection_id, socket, session_activity_sender: tx }, rx)
    }

    /// Updates the session activity state for this link.
    pub(super) fn update_session_state(&self, state: SessionActivityState) {
        self.session_activity_sender.send_modify(|m| *m = state);
    }
}

/// The activity state of sessions associated with a specific data link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(super) enum SessionActivityState {
    /// There are active sessions currently using this socket.
    Active,
    /// No more sessions are using this socket; it is safe for the data link layer to close it.
    Inactive,
    /// The transport layer reported a fatal error (e.g., a broken pipe). The socket should be dropped.
    Broken,
}

/// Error returned by data-link operations.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum DataLinkError {
    /// Failed to establish or update the physical link.
    #[error("connection failure: {0}")]
    ConnectionFailure(String),
    /// No available connection info could be chosen.
    #[error("not connectable")]
    NotConnectable,
    /// The requested medium or network resource is currently busy.
    #[error("resource busy")]
    ResourceBusy,
    /// The connection attempt was aborted or cancelled.
    #[error("connection aborted")]
    ConnectionAborted,
}

#[allow(clippy::expect_used, clippy::panic)]
#[cfg(test)]
mod tests;
