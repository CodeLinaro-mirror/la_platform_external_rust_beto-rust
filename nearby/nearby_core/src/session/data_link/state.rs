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

//! This module defines the state management for client-side data links using a synchronous, pure state machine pattern.
//!
//! # Architecture
//! The state machine is driven by the [`ClientSideDataLinkState`] trait. Each implementation
//! represents a distinct phase of the data link lifecycle (e.g., initial connection,
//! high-bandwidth migration, or BLE fallback).
//!
//! Key design principles:
//! 1. **Synchronous Pure Transitions**: State transitions are synchronous and pure. They do not perform
//!    any direct I/O or spawn asynchronous tasks.
//! 2. **Explicit Side Effects**: When a state transition requires I/O or side effects (e.g., establishing sockets
//!    or negotiating Wi-Fi), the state dispatches a [`StateOperation`]. The supervisor loop is responsible for executing
//!    these operations serially, preventing race conditions.
//! 3. **Deterministic State Flow**: Transitions consume the current state (`Box<Self>`)
//!    and return the next state, ensuring a clear and linear lifecycle progression.
//! 4. **Resource Management**: The state machine is responsible for tracking active
//!    sockets and coordinating medium upgrades/downgrades based on connection constraints.

pub(super) mod ble_fallback;
pub(super) mod connected;
pub(super) mod connecting;
pub(super) mod context;
pub(super) mod initial;
pub(super) mod link_established;
pub(super) mod wifi_migrating;

pub(super) use ble_fallback::BleFallbackState;
pub(super) use connected::ConnectedState;
pub(super) use connecting::ConnectingState;
pub(super) use context::StateContext;
pub(super) use initial::InitialState;
pub(super) use link_established::LinkEstablishedState;
use std::sync::Arc;
pub(super) use wifi_migrating::WifiMigratingState;

use crate::medium::ConnectionInfo;
use crate::session::data_link::{
    ClientSocket, ConnectionConstraints, ConnectionId, DataLinkError, MediumMigrationInitiator,
    SessionActivityState,
};
use tokio_util::sync::CancellationToken;

/// Represents the current state of a physical socket in the data link.
#[derive(Debug, Clone)]
pub(super) enum SocketState {
    /// The link is in a transition phase (e.g., connecting or migrating),
    /// and a stable socket is not yet available.
    #[allow(dead_code)]
    Transient,
    /// The link has reached a steady state.
    #[allow(dead_code)]
    Steady {
        /// The established socket and its identifier, if successful.
        socket: Option<(ConnectionId, ClientSocket)>,
        /// Currently open/active socket IDs managed by the state machine.
        open_sockets: Vec<ConnectionId>,
        /// The error encountered if the link failed to reach a functional state.
        error: Option<DataLinkError>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StateType {
    Initial,
    Connecting,
    LinkEstablished,
    Connected,
    WifiMigrating,
    BleFallback,
}

pub(super) use context::ActiveLinkContext;
pub(super) use context::ActiveSockets;
pub(super) use context::MigrationPath;

/// Trait representing a phase in the client-side data link state machine.
///
/// # Architectural Contract
/// Implementations of this trait MUST operate as pure state machines. They MUST NOT spawn
/// asynchronous tasks or execute I/O directly.
///
/// When a state transition requires an I/O operation (e.g., connecting to a physical medium
/// or negotiating Wi-Fi), the state MUST dispatch a [`StateOperation`] via `operation_tx`.
/// The supervisor loop is responsible for executing these operations serially to prevent
/// race conditions and ensure consistent medium management.
///
/// Each transition method takes ownership of `self: Box<Self>` and returns the new state,
/// ensuring deterministic ownership transfer throughout the data link lifecycle.
pub(super) trait ClientSideDataLinkState: Send + Sync {
    /// Returns the type indicator for this state phase (used for debugging and unit testing).
    fn state_type(&self) -> StateType;
    /// Updates the bandwidth and mobility constraints for the connection.
    ///
    /// Triggers a re-evaluation of the active medium and potentially initiates a migration.
    fn update_connection_constraints(
        self: Box<Self>,
        constraints: ConnectionConstraints,
    ) -> Box<dyn ClientSideDataLinkState>;

    /// Processes updates to the list of available connection information for the peer.
    ///
    /// Allows the state machine to upgrade to better mediums as they are discovered.
    fn connection_info_list_update(
        self: Box<Self>,
        info_list: Vec<ConnectionInfo>,
    ) -> Box<dyn ClientSideDataLinkState>;

    /// Notifies the state about changes in the activity or lifecycle of a specific socket.
    ///
    /// Handles unexpected disconnections or errors reported by the transport layer.
    fn notify_client_side_socket_state_change(
        self: Box<Self>,
        connection_id: ConnectionId,
        state: SessionActivityState,
    ) -> Box<dyn ClientSideDataLinkState>;

    /// Assigns the initiator used to request medium migrations from the peer.
    ///
    /// Required for initiating high-bandwidth upgrades once a control link is established.
    fn set_migration_initiator(
        self: Box<Self>,
        initiator: Arc<dyn MediumMigrationInitiator>,
    ) -> Box<dyn ClientSideDataLinkState>;

    /// Terminates the active connection and resets the state machine.
    fn disconnect(self: Box<Self>) -> Box<dyn ClientSideDataLinkState>;

    /// Invoked by the supervisor when an asynchronous socket connection succeeds.
    fn on_socket_created(
        self: Box<Self>,
        connection_id: ConnectionId,
        socket: ClientSocket,
    ) -> Box<dyn ClientSideDataLinkState>;

    /// Invoked by the supervisor when an asynchronous socket connection fails.
    fn on_socket_creation_failed(
        self: Box<Self>,
        connection_id: ConnectionId,
        e: DataLinkError,
    ) -> Box<dyn ClientSideDataLinkState>;

    /// Returns the state of active socket with the matched request ID.
    fn active_socket_state(&self) -> SocketState;

    fn take_pending_operation(&mut self) -> Option<StateOperation>;

    /// Returns true if the current state requires an ad-hoc Wi-Fi network.
    fn needs_adhoc_wifi(&self) -> bool;

    /// Returns the current active initiator setup nonce, if any.
    fn adhoc_wifi_setup_nonce(&self) -> Option<i64> {
        None
    }
}

/// Operations dispatched by states to be executed by the supervisor loop.
///
/// This mechanism decouples the state logic from side-effectful I/O.
#[allow(dead_code)]
#[derive(Clone)]
pub(super) enum StateOperation {
    /// Notifies the server side to start BLE/mDNS broadcast with a temporary session ID.
    NotifyBroadcast {
        initiator: Arc<dyn MediumMigrationInitiator>,
        cancellation_token: CancellationToken,
    },
    /// Attempt a direct connection to the peer using the provided info.
    ConnectDirectly {
        connection_id: ConnectionId,
        connection_info: ConnectionInfo,
        cancellation_token: CancellationToken,
    },
    /// Negotiate an Adhoc WiFi connection.
    NegotiateAdhocWifi {
        initiator: Arc<dyn MediumMigrationInitiator>,
        connection_id: ConnectionId,
        nonce: i64,
        prefers_group_owner: bool,
        cancellation_token: CancellationToken,
    },
}

impl std::fmt::Debug for StateOperation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotifyBroadcast { .. } => write!(f, "NotifyBroadcast"),
            Self::ConnectDirectly { connection_id, connection_info, .. } => f
                .debug_struct("ConnectDirectly")
                .field("connection_id", connection_id)
                .field("connection_info", connection_info)
                .finish(),
            Self::NegotiateAdhocWifi { connection_id, nonce, prefers_group_owner, .. } => f
                .debug_struct("NegotiateAdhocWifi")
                .field("connection_id", connection_id)
                .field("nonce", nonce)
                .field("prefers_group_owner", prefers_group_owner)
                .finish(),
        }
    }
}

impl StateOperation {
    pub(super) fn connection_id(&self) -> Option<ConnectionId> {
        match self {
            Self::NotifyBroadcast { .. } => None,
            Self::ConnectDirectly { connection_id, .. } => Some(*connection_id),
            Self::NegotiateAdhocWifi { connection_id, .. } => Some(*connection_id),
        }
    }

    pub(super) fn cancellation_token(&self) -> CancellationToken {
        match self {
            Self::NotifyBroadcast { cancellation_token, .. } => cancellation_token.clone(),
            Self::ConnectDirectly { cancellation_token, .. } => cancellation_token.clone(),
            Self::NegotiateAdhocWifi { cancellation_token, .. } => cancellation_token.clone(),
        }
    }
}

pub(super) trait DataLinkStateFactory: Send + Sync + 'static {
    fn create_initial_state(context: Arc<StateContext>) -> Box<dyn ClientSideDataLinkState>;
    fn create_placeholder_state(context: Arc<StateContext>) -> Box<dyn ClientSideDataLinkState>;
}

pub(super) struct DefaultStateFactory;

impl DataLinkStateFactory for DefaultStateFactory {
    fn create_initial_state(context: Arc<StateContext>) -> Box<dyn ClientSideDataLinkState> {
        Box::new(InitialState::new(context))
    }
    fn create_placeholder_state(context: Arc<StateContext>) -> Box<dyn ClientSideDataLinkState> {
        Box::new(InitialState::new(context))
    }
}

/// Returns the centralized priority score for a connection medium.
/// Higher values indicate more preferred/higher bandwidth mediums.
pub(super) fn medium_priority(medium: crate::medium::ConnectionMedium) -> u8 {
    match medium {
        crate::medium::ConnectionMedium::WifiLan => 4,
        crate::medium::ConnectionMedium::WifiDirect { .. }
        | crate::medium::ConnectionMedium::WifiAware
        | crate::medium::ConnectionMedium::WifiHotspot => 3,
        crate::medium::ConnectionMedium::BleL2cap => 2,
        crate::medium::ConnectionMedium::BleGatt => 1,
        crate::medium::ConnectionMedium::Nfc => 5, // Or some priority
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum MigrationDecision {
    Stay,
    SwitchActiveSocket(ConnectionId, crate::medium::ConnectionMedium),
    MigrateToAdhocWifi,
    FallbackToBle,
}

#[allow(dead_code)]
pub(super) fn check_migration(
    connection_constraints: ConnectionConstraints,
    active_medium: crate::medium::ConnectionMedium,
    sockets: &std::collections::HashMap<ConnectionId, ClientSocket>,
) -> MigrationDecision {
    match connection_constraints {
        ConnectionConstraints::LowBandwidth => {
            if matches!(
                active_medium,
                crate::medium::ConnectionMedium::WifiDirect { .. }
                    | crate::medium::ConnectionMedium::WifiAware
            ) {
                return if let Some((&connection_id, _)) =
                    sockets.iter().find(|(_, s)| matches!(s, ClientSocket::Udp(..)))
                {
                    MigrationDecision::SwitchActiveSocket(
                        connection_id,
                        crate::medium::ConnectionMedium::WifiLan,
                    )
                } else {
                    MigrationDecision::FallbackToBle
                };
            }
            if matches!(active_medium, crate::medium::ConnectionMedium::BleGatt) {
                if let Some((&connection_id, _)) =
                    sockets.iter().find(|(_, s)| matches!(s, ClientSocket::Udp(..)))
                {
                    return MigrationDecision::SwitchActiveSocket(
                        connection_id,
                        crate::medium::ConnectionMedium::WifiLan,
                    );
                }
                if let Some((&connection_id, _)) = sockets
                    .iter()
                    .find(|(_, s)| matches!(s.medium(), crate::medium::ConnectionMedium::BleL2cap))
                {
                    return MigrationDecision::SwitchActiveSocket(
                        connection_id,
                        crate::medium::ConnectionMedium::BleL2cap,
                    );
                }
            }
            if matches!(active_medium, crate::medium::ConnectionMedium::BleL2cap) {
                if let Some((&connection_id, _)) =
                    sockets.iter().find(|(_, s)| matches!(s, ClientSocket::Udp(..)))
                {
                    return MigrationDecision::SwitchActiveSocket(
                        connection_id,
                        crate::medium::ConnectionMedium::WifiLan,
                    );
                }
            }
            MigrationDecision::Stay
        }
        ConnectionConstraints::HighBandwidth { optimization_profile, .. } => {
            match optimization_profile {
                crate::api::OptimizationProfile::AudioVideoStreaming => {
                    if matches!(active_medium, crate::medium::ConnectionMedium::WifiLan) {
                        return MigrationDecision::Stay;
                    }
                    if let Some((&connection_id, _)) =
                        sockets.iter().find(|(_, s)| matches!(s, ClientSocket::Udp(..)))
                    {
                        return MigrationDecision::SwitchActiveSocket(
                            connection_id,
                            crate::medium::ConnectionMedium::WifiLan,
                        );
                    }
                    if matches!(
                        active_medium,
                        crate::medium::ConnectionMedium::WifiDirect { .. }
                            | crate::medium::ConnectionMedium::WifiAware
                    ) {
                        return MigrationDecision::Stay;
                    }
                    MigrationDecision::MigrateToAdhocWifi
                }
                crate::api::OptimizationProfile::BulkTransfer => {
                    if matches!(
                        active_medium,
                        crate::medium::ConnectionMedium::WifiDirect { .. }
                            | crate::medium::ConnectionMedium::WifiAware
                    ) {
                        return MigrationDecision::Stay;
                    }
                    MigrationDecision::MigrateToAdhocWifi
                }
                crate::api::OptimizationProfile::SmallMessage => {
                    unreachable!("SmallMessage optimization profile should not be in HighBandwidth connection constraints")
                }
            }
        }
    }
}
