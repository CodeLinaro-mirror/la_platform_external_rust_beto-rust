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

use crate::medium::{ConnectionInfo, ConnectionMedium, PhysicalSocket, ServerSocket};
use crate::{AlreadySubscribed, DeviceToDeviceError, OptimizationProfile};
use async_trait::async_trait;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};

/// A factory for creating and establishing data links.
///
/// It handles both initiating outgoing connections and managing incoming connections
/// that have already been established at a lower level.
#[async_trait]
pub(super) trait DataLinkFactory: Send + Sync {
    /// Creates a new data link for an outgoing connection.
    ///
    /// This is called when the upper layer requests an outgoing connection first.
    /// The `connection_info_list_observer` provides a stream of available connection information
    /// (e.g., medium-specific addresses and credentials) used to initialize the link.
    #[allow(unused)]
    fn new_outgoing(
        &self,
        connection_info_list_observer: watch::Receiver<Vec<ConnectionInfo>>,
    ) -> Box<dyn DeviceDataLink>;

    /// Creates a new data link for an incoming connection.
    ///
    /// This is called when a server managed by the upper layer receives an incoming connection.
    /// The link is initialized with the `incoming_link_status` (the already established socket)
    /// and a responder for handling migration requests from the peer.
    #[allow(unused)]
    fn new_incoming(
        &self,
        connection_info_list_observer: watch::Receiver<Vec<ConnectionInfo>>,
        incoming_link_status: ClientSocket,
        migration_responder: Box<dyn MediumMigrationResponder>,
    ) -> Box<dyn DeviceDataLink>;
}

/// Represents a data link between the local device and a remote device.
///
/// It manages the lifecycle of the underlying physical connection and handles
/// requests to change or upgrade the connection medium based on bandwidth constraints.
/// A single `DeviceDataLink` may manage both a client-side (outgoing) and a server-side (incoming)
/// physical link, attempting to reuse or migrate between them.
#[async_trait]
#[allow(unused)]
pub(super) trait DeviceDataLink: Send + Sync + 'static {
    /// Updates the connection constraints, potentially triggering a medium upgrade or downgrade.
    fn update_connection_constraints(&self, connection_constraints: ConnectionConstraints);

    /// Adds an established incoming socket to the data link.
    fn set_incoming_connection(&self, incoming_link_status: ClientSocket);

    /// Sets the initiator for migration requests to the peer device.
    fn set_migration_initiator(&self, migration_initiator: Box<dyn MediumMigrationInitiator>);

    /// Sets the responder for migration requests initiated by the peer device.
    fn set_migration_responder(&self, migration_responder: Box<dyn MediumMigrationResponder>);

    /// Disconnects the data link and closes all associated physical sockets.
    async fn disconnect(&self);

    /// Returns a watcher to observe the current status of the underlying client-side physical link.
    fn client_side_link_status(
        &self,
    ) -> watch::Receiver<(Option<ClientSocket>, Option<DeviceToDeviceError>)>;

    /// Returns a watcher to observe the current status of the underlying server-side physical link.
    fn server_side_link_status(
        &self,
    ) -> watch::Receiver<(Option<ServerSocket>, Option<DeviceToDeviceError>)>;

    /// Returns a watcher that is `true` if a connection or migration is currently in progress.
    fn is_connecting_or_migrating(&self) -> watch::Receiver<bool>;
}

/// Constraints provided by the client to guide bandwidth management decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(unused)]
pub(super) enum ConnectionConstraints {
    /// Request a low-bandwidth, power-efficient medium (e.g., BLE).
    LowBandwidth,
    /// Request a high-bandwidth medium (e.g., Wi-Fi Direct or LAN).
    HighBandwidth {
        /// The profile to use for optimizing the connection.
        optimization_profile: OptimizationProfile,
        /// Whether the client expects multiple concurrent sessions.
        expect_concurrent_sessions: bool,
    },
}

/// Information about the current Wi-Fi infrastructure station state.
#[allow(unused)]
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
#[allow(unused)]
pub(super) trait MediumMigrationInitiator {
    /// Requests the peer to negotiate an ad-hoc Wi-Fi connection (Wi-Fi Direct or Aware).
    async fn request_adhoc_wifi(
        &self,
        adhoc_wifi_capabilities: AdhocWifiCapabilities,
    ) -> Result<AdhocWifiNegotiationResult, std::io::Error>;

    /// Invites the peer to join an already existing ad-hoc network.
    async fn invite_join_existing_network(
        &self,
        credentials: AdhocWifiCredentials,
    ) -> Result<AdhocWifiInviteResult, std::io::Error>;

    /// Requests the peer to set up a server (e.g., for TCP/HTTP transfer).
    async fn request_server_setup(&self) -> Result<SocketAddr, std::io::Error>;

    /// Requests the peer to switch to lower power mediums (e.g., BLE or LAN).
    async fn request_low_power_mediums(
        &self,
        wifi_infra_sta: Option<WifiInfraSta>,
    ) -> Result<LowPowerMigrationResult, std::io::Error>;

    /// Aborts any ongoing migration attempt.
    async fn abort(&self);
}

/// Events received from a peer requesting a medium migration.
#[allow(unused)]
pub(super) enum MigrationResponderEvent {
    /// Peer requested an ad-hoc Wi-Fi negotiation.
    AdhocWifiRequested { adhoc_wifi_capabilities: AdhocWifiCapabilities },
    /// Peer invited us to an existing ad-hoc network.
    AdhocWifiInvited { credentials: AdhocWifiCredentials },
    /// Peer requested HTTP server setup.
    HttpServerSetup,
    /// Peer requested a switch to low power mediums.
    LowPowerMediumsRequested { wifi_infra_sta: Option<WifiInfraSta> },
}

/// Interface for responding to medium migration requests from a peer device.
#[async_trait]
#[allow(unused)]
pub(super) trait MediumMigrationResponder {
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
}

/// Preferences for who should be the Group Owner in a Wi-Fi Direct group.
#[derive(Debug, PartialEq, Eq, Clone)]
#[allow(unused)]
pub(super) enum GroupOwnerPreference {
    Preferred,
    Required,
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
    Accept { credentials: AdhocWifiCredentials, initiator_as_host: bool },
    /// The negotiation was rejected.
    Reject,
}

/// Result of an invitation to join an ad-hoc network.
#[allow(unused)]
pub(super) enum AdhocWifiInviteResult {
    /// Invitation accepted.
    Join,
    /// Invitation rejected.
    Reject,
}

/// Result of a low-power migration request.
#[allow(unused)]
pub(super) enum LowPowerMigrationResult {
    /// Switch to BLE with an optional PSM.
    Ble { psm: Option<u16> },
    /// Switch to a LAN address.
    Lan { socket_addr: SocketAddr },
    /// Request rejected.
    Reject,
}

/// Credentials for connecting to an ad-hoc Wi-Fi network.
#[allow(unused)]
pub(super) enum AdhocWifiCredentials {
    WifiDirect { ssid: String, password: String, frequency: u32 },
    WifiAware, // Placeholder
}

/// The connected socket exposed by the DataLink.
#[allow(unused)]
pub(super) enum ClientSocket {
    /// A point-to-point stream-based socket is established.
    /// Use a Box here so the lifecycle of the L2CAP/GATT link is managed by data link.
    Socket(Box<dyn PhysicalSocket>),
    /// A connectionless UDP socket is being used.
    /// For client-side connection, it's a one-to-one connected UDP socket.
    /// For server-side connection, it's a socket bound to a port and receives
    /// incoming packets from any peers.
    Udp { socket: Arc<UdpSocket>, medium: ConnectionMedium },
}
