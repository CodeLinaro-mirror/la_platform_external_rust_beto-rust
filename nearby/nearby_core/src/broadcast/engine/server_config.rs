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

//! This module manages the configuration of connection servers for the broadcast engine.
//!
//! The `ConnectionServerConfig` struct is the primary entry point, responsible for determining
//! which connection servers should be active based on the current broadcast state, client requests,
//! and active environments. It also tracks the state of currently running servers.

use crate::broadcast::engine::state_manager::BroadcastState;
use crate::broadcast::{server_id, BroadcastEngineRequest, BroadcastEngineRequestPerIdentity};
use crate::connection::CommunicationProtocol;
use crate::medium::{ConnectionServerId, ConnectionServerInfo, ConnectionServerType};
use crate::VisibilityScope;
use std::collections::{HashMap, HashSet};

const UP_SCREEN_OFF_SERVER_TYPES: [ConnectionServerType; 1] = [ConnectionServerType::L2cap];
const UP_BACKGROUND_SERVER_TYPES: [ConnectionServerType; 2] =
    [ConnectionServerType::L2cap, ConnectionServerType::Udp];
const UP_FOREGROUND_SERVER_TYPES: [ConnectionServerType; 2] =
    [ConnectionServerType::L2cap, ConnectionServerType::Udp];

/// Manages the configuration of connection servers.
///
/// This struct is responsible for:
/// - Calculating the set of connection servers that should be active.
/// - Tracking the servers that have been requested to start.
/// - Storing information about the currently running servers.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct ConnectionServerConfig {
    /// The set of connection server types that the `StateManager` last requested to be started.
    /// This is used to avoid sending redundant requests to the `MediumManager`.
    requested_server_types:
        HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>,
    /// Information about currently running connection servers, as reported by the `MediumManager`.
    server_info: HashMap<ConnectionServerId, ConnectionServerInfo>,
    supported_server_types: HashSet<ConnectionServerType>,
}

impl ConnectionServerConfig {
    pub(super) fn new(supported_server_types: HashSet<ConnectionServerType>) -> Self {
        Self {
            requested_server_types: Default::default(),
            server_info: Default::default(),
            supported_server_types,
        }
    }

    /// Calculates if the set of active connection servers needs to be updated.
    ///
    /// This method calculates the desired set of servers based on the current state and compares
    /// it to the previously requested set. If they are different, it saves the new set of
    /// server types to be started, and return a clone to the caller.
    pub(super) fn calculate_server_action(
        &mut self,
        broadcast_state: BroadcastState,
        request: &BroadcastEngineRequest,
    ) -> Option<HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>> {
        let calculated_server_types = self.calculate_active_server_types(broadcast_state, request);
        if calculated_server_types == self.requested_server_types {
            // No change and no action needs to be taken.
            None
        } else {
            self.requested_server_types = calculated_server_types.clone();
            Some(calculated_server_types)
        }
    }

    /// Updates the information about the currently running servers.
    ///
    /// Returns `true` if the server info has changed, `false` otherwise.
    pub(super) fn update_server_info(
        &mut self,
        server_info: HashMap<ConnectionServerId, ConnectionServerInfo>,
    ) -> bool {
        if self.server_info != server_info {
            self.server_info = server_info;
            true
        } else {
            false
        }
    }

    /// Determines the set of connection servers that should be active based on the current
    /// engine state (client requests, screen state, and broadcast state).
    fn calculate_active_server_types(
        &mut self,
        broadcast_state: BroadcastState,
        request: &BroadcastEngineRequest,
    ) -> HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)> {
        let mut server_types = HashMap::new();
        if request.is_empty() {
            return server_types;
        }
        if !request.services.is_empty() {
            let up_server_types = Self::calculate_unified_protocol_server_types(
                broadcast_state,
                &request.services,
                &self.supported_server_types,
            );
            server_types.extend(up_server_types);
        }

        server_types
    }

    pub(super) fn lookup_psm_from_server_info(
        &self,
        protocol: CommunicationProtocol,
    ) -> Option<u16> {
        self.server_info.iter().find_map(|(id, info)| {
            if let Some((existing_protocol, _)) = self.requested_server_types.get(id) {
                if protocol == *existing_protocol {
                    match info {
                        ConnectionServerInfo::L2cap { psm } => Some(*psm),

                        _ => None,
                    }
                } else {
                    None
                }
            } else {
                None
            }
        })
    }

    pub(super) fn lookup_server_info(
        &self,
        connection_server_id: ConnectionServerId,
    ) -> Option<ConnectionServerInfo> {
        self.server_info.get(&connection_server_id).cloned()
    }

    fn calculate_unified_protocol_server_types(
        broadcast_state: BroadcastState,
        _services: &HashMap<VisibilityScope, BroadcastEngineRequestPerIdentity>,
        supported_server_types: &HashSet<ConnectionServerType>,
    ) -> HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)> {
        // Unified protocol
        let server_types: &[ConnectionServerType] = match broadcast_state {
            BroadcastState::ScreenLockedOrOff => &UP_SCREEN_OFF_SERVER_TYPES,
            BroadcastState::Background => &UP_BACKGROUND_SERVER_TYPES,
            BroadcastState::Foreground => &UP_FOREGROUND_SERVER_TYPES,
        };

        let supported_server_types: HashSet<_> = supported_server_types
            .iter()
            .filter(|server_type| server_types.contains(server_type))
            .copied()
            .collect();

        supported_server_types
            .into_iter()
            .map(|server_type| {
                (
                    server_id(CommunicationProtocol::Unified, server_type),
                    (CommunicationProtocol::Unified, server_type),
                )
            })
            .collect()
    }
}
