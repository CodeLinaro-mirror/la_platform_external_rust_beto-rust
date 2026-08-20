// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![allow(dead_code, unused)]

use crate::medium::adhoc_network::AdhocWifiCredentials;
use crate::session::v0_3::transport::TransportError;
use crate::session::v0_3::CancellationToken;
use async_trait::async_trait;
use identity_manager::types::BroadcastSessionId;
use std::net::SocketAddr;
use tokio::sync::oneshot;

#[async_trait]
pub trait PathNegotiationInitiator: Send + Sync {
    async fn request_server_path(&self, client_port: u16) -> Result<SocketAddr, TransportError>;
}

#[async_trait]
pub trait PathNegotiationResponder: Send + Sync {
    async fn next_path_request(&self) -> Option<u16>;
    async fn respond_to_path_request(&self, server_addr: SocketAddr) -> Result<(), TransportError>;
}

/// Information about the current Wi-Fi infrastructure station state.
#[allow(unused)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WifiInfraSta {
    /// The frequency of the access point.
    pub ap_frequency: u32,
    /// The BSSID of the access point.
    pub bssid: [u8; 6],
    /// Whether TDLS (Tunneled Direct Link Setup) is supported.
    pub is_tdls_supported: bool,
}

/// Events received from a peer requesting a medium migration.
#[allow(unused)]
pub enum MigrationResponderEvent {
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

/// Capabilities for ad-hoc Wi-Fi mediums.
#[allow(unused)]
pub struct AdhocWifiCapabilities {
    pub wifi_direct_capabilities: Option<WifiDirectCapabilities>,
    pub wifi_aware_capabilities: Option<WifiAwareCapabilities>,
}

/// Capabilities for Wi-Fi Direct.
#[allow(unused)]
pub struct WifiDirectCapabilities {
    pub usable_frequencies: Vec<u32>,
    pub group_owner_preference: GroupOwnerPreference,
}

/// Preferences for who should be the Group Owner in a Wi-Fi Direct group.
#[derive(Debug, PartialEq, Eq, Clone)]
#[allow(unused)]
pub enum GroupOwnerPreference {
    NotPreferred,
    Preferred,
}

/// Capabilities for Wi-Fi Aware.
#[allow(unused)]
pub struct WifiAwareCapabilities {
    pub usable_frequencies: Vec<u32>,
    pub wifi_aware_mode: WiFiAwareMode,
}

/// Operating mode for Wi-Fi Aware.
#[derive(Debug, PartialEq, Eq, Clone)]
#[allow(unused)]
pub enum WiFiAwareMode {
    Unspecified,
    ServerPublishes,
    ClientPublishes,
}

/// Result of an ad-hoc Wi-Fi negotiation.
#[allow(unused)]
pub enum AdhocWifiNegotiationResult {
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
pub enum AdhocWifiInviteResult {
    /// Invitation accepted.
    Join { server_info_receiver: oneshot::Receiver<SocketAddr> },
    /// Invitation rejected.
    Reject,
}

/// Result of a low-power migration request.
#[allow(unused)]
pub enum LowPowerMigrationResult {
    /// Temporary brodcast session ID that the initiator can use to discover.
    TempSessionId(BroadcastSessionId),
    /// Request rejected.
    Reject,
}

/// Interface for initiating medium migration handshakes with a peer device.
#[async_trait]
pub trait MediumMigrationInitiator: Send + Sync {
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

/// Interface for responding to medium migration requests from a peer device.
#[async_trait]
pub trait MediumMigrationResponder: Send + Sync {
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

    async fn next_migration_event(&self) -> Option<MigrationResponderEvent>;
}

#[async_trait]
pub trait CloseInitiator: Send + Sync {
    async fn request_close(&self, connection_id: u64, force: bool) -> Result<bool, TransportError>;
}

#[async_trait]
pub trait CloseResponder: Send + Sync {
    async fn next_close_request(&self) -> Option<(u64, bool)>;
    async fn respond_to_close_request(&self, accept: bool) -> Result<(), TransportError>;
}
