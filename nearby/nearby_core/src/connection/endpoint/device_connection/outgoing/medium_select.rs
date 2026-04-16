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
//
//

use crate::connection::endpoint::device_connection::outgoing::device_link::MediumMigrationPath;
use crate::medium::{ConnectionInfo, ConnectionMedium};
use crate::{ConnectionConstraints, ConnectionTopologyConstraints};

pub(super) fn pick_best_migration_path(
    connection_info_list: &[ConnectionInfo],
    connection_constraints: ConnectionConstraints,
    current_connection_medium: ConnectionMedium,
) -> MediumMigrationPath {
    // First, always prefer Wi-Fi LAN.
    if let Some(mdns_connection_info) = connection_info_list
        .iter()
        .find(|info| matches!(info, ConnectionInfo::Udp { .. } | ConnectionInfo::Tcp { .. }))
    {
        if mdns_connection_info.medium().meet_constraints(connection_constraints) {
            return if current_connection_medium != ConnectionMedium::WifiLan {
                MediumMigrationPath::ConnectDirectly
            } else {
                MediumMigrationPath::NoAction
            };
        }
    }
    // Check if we need to downgrade to BLE.
    if current_connection_medium.high_bandwidth() {
        if let Some(ble_connection_info) = connection_info_list.iter().find(|info| {
            matches!(info, ConnectionInfo::BleGatt { .. } | ConnectionInfo::BleL2cap { .. })
        }) {
            if ble_connection_info.medium().meet_constraints(connection_constraints) {
                return MediumMigrationPath::ConnectDirectly;
            }
        }
    }
    // If current medium meets the requirement, Nothing needs to be done.
    if current_connection_medium.meet_constraints(connection_constraints) {
        MediumMigrationPath::NoAction
    } else {
        MediumMigrationPath::MigrateToAdhocWifi {
            host_required: matches!(
                connection_constraints,
                ConnectionConstraints::HighBandwidth {
                    topology: ConnectionTopologyConstraints::HostRoleRequired,
                    ..
                }
            ),
        }
    }
}

pub(super) fn pick_best_connection_info(
    connection_info_list: &[ConnectionInfo],
) -> Option<ConnectionInfo> {
    // Simple priority: WiFi LAN > BLE L2CAP > BLE GATT
    connection_info_list
        .iter()
        .find(|info| matches!(info, ConnectionInfo::Tcp { .. } | ConnectionInfo::Udp { .. }))
        .or_else(|| {
            connection_info_list.iter().find(|info| matches!(info, ConnectionInfo::BleL2cap { .. }))
        })
        .or_else(|| {
            connection_info_list.iter().find(|info| matches!(info, ConnectionInfo::BleGatt { .. }))
        })
        .cloned()
}
