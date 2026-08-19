#![allow(dead_code)]
// Copyright 2025 Google LLC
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
//
//

//! This module defines the analytics phase builder.

use crate::analytics::{ConnectionDirection, ConnectionKey, PayloadType};
use crate::analytics::{PayloadId, ServiceId};
use crate::discovery::DeviceUniqueId;
use log::{error, warn};
use unified_protocol_common::VisibilityScope;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum TransferDirection {
    Outgoing,
    Incoming,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum PhaseId {
    Discovery {
        service_id: ServiceId,
    },
    Broadcast {
        service_id: ServiceId,
    },
    Connection {
        service_id: ServiceId,
        direction: ConnectionDirection,
        device_unique_id: DeviceUniqueId,
    },
    Transfer {
        payload_id: PayloadId,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(super) enum ConnectionErrorCode {
    UserCancelled,
    ClientServiceCancelled,
    MediumFailure,
    BandWidthUpgradeFailure,
    ProtocolFailure,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct CommonPhaseAttributes {
    pub(super) phase_id: PhaseId,
    pub(super) start_time: chrono::DateTime<chrono::Utc>,
    pub(super) end_time: Option<chrono::DateTime<chrono::Utc>>,
    pub(super) flow_id: i64,
    /// A unique numeric ID representing this phase instance/lifecycle session for logging.
    /// This maps to the `session_id` field in UP log protos (to be renamed to `phase_id` in a separate CL).
    pub(super) phase_id_int: i64,
}

// Define all possible phase builder.
// TODO: add more logic.
#[derive(Clone, Debug)]
pub(super) enum AnalyticsPhaseBuilder {
    Discovery {
        common: CommonPhaseAttributes,
        visibility_scope: VisibilityScope,
        first_device_found_reported: bool,
        discovered_devices: std::collections::HashSet<u64>,
    },
    Broadcast {
        common: CommonPhaseAttributes,
        visibility_scope: VisibilityScope,
    },
    Connection {
        common: CommonPhaseAttributes,
        connected_time: Option<chrono::DateTime<chrono::Utc>>,
        result: Option<bool>,
        error_code: Option<ConnectionErrorCode>,
    },
    Transfer {
        common: CommonPhaseAttributes,
        connection_key: ConnectionKey,
        direction: TransferDirection,
        queue_end_time: Option<chrono::DateTime<chrono::Utc>>,
        payload_type: PayloadType,
        size: Option<usize>,
        result: Option<bool>,
    },
}

impl AnalyticsPhaseBuilder {
    pub(super) fn common(&self) -> &CommonPhaseAttributes {
        match self {
            AnalyticsPhaseBuilder::Discovery { common, .. }
            | AnalyticsPhaseBuilder::Broadcast { common, .. }
            | AnalyticsPhaseBuilder::Connection { common, .. }
            | AnalyticsPhaseBuilder::Transfer { common, .. } => common,
        }
    }

    pub(super) fn common_mut(&mut self) -> &mut CommonPhaseAttributes {
        match self {
            AnalyticsPhaseBuilder::Discovery { common, .. }
            | AnalyticsPhaseBuilder::Broadcast { common, .. }
            | AnalyticsPhaseBuilder::Connection { common, .. }
            | AnalyticsPhaseBuilder::Transfer { common, .. } => common,
        }
    }

    /// Returns the numeric ID representing this phase instance for logging correlation.
    pub(super) fn phase_id_int(&self) -> i64 {
        self.common().phase_id_int
    }

    /// Returns the flow ID representing the flow for this phase.
    pub(super) fn flow_id(&self) -> i64 {
        self.common().flow_id
    }

    pub(super) fn new_discovery_phase(
        phase_id: PhaseId,
        start_time: chrono::DateTime<chrono::Utc>,
        flow_id: i64,
        visibility_scope: VisibilityScope,
        phase_id_int: i64,
    ) -> Self {
        AnalyticsPhaseBuilder::Discovery {
            common: CommonPhaseAttributes {
                phase_id,
                start_time,
                end_time: None,
                flow_id,
                phase_id_int,
            },
            visibility_scope,
            first_device_found_reported: false,
            discovered_devices: std::collections::HashSet::new(),
        }
    }

    pub(super) fn add_discovered_device(&mut self, device_id: u64) {
        match self {
            AnalyticsPhaseBuilder::Discovery { discovered_devices, .. } => {
                let _ = discovered_devices.insert(device_id);
            }
            _ => {
                warn!("add_discovered_device called on a non-discovery phase builder");
            }
        }
    }

    pub(super) fn total_discovered_devices(&self) -> usize {
        match self {
            AnalyticsPhaseBuilder::Discovery { discovered_devices, .. } => discovered_devices.len(),
            _ => 0,
        }
    }

    pub(super) fn report_first_device(&mut self) -> bool {
        match self {
            AnalyticsPhaseBuilder::Discovery { first_device_found_reported, .. } => {
                if !*first_device_found_reported {
                    *first_device_found_reported = true;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    pub(super) fn finish_discovery_phase(&mut self, end_time: chrono::DateTime<chrono::Utc>) {
        match self {
            AnalyticsPhaseBuilder::Discovery { common, .. } => {
                common.end_time = Some(end_time);
            }
            _ => {
                error!("finish_discovery_phase called on a non-discovery phase builder");
            }
        }
    }

    pub(super) fn new_broadcast_phase(
        phase_id: PhaseId,
        start_time: chrono::DateTime<chrono::Utc>,
        flow_id: i64,
        visibility_scope: VisibilityScope,
        phase_id_int: i64,
    ) -> Self {
        AnalyticsPhaseBuilder::Broadcast {
            common: CommonPhaseAttributes {
                phase_id,
                start_time,
                end_time: None,
                flow_id,
                phase_id_int,
            },
            visibility_scope,
        }
    }

    pub(super) fn finish_broadcast_phase(&mut self, end_time: chrono::DateTime<chrono::Utc>) {
        match self {
            AnalyticsPhaseBuilder::Broadcast { common, .. } => {
                common.end_time = Some(end_time);
            }
            _ => {
                error!("finish_broadcast_phase called on a non-broadcast phase builder");
            }
        }
    }

    pub(super) fn new_connection_phase(
        phase_id: PhaseId,
        start_time: chrono::DateTime<chrono::Utc>,
        flow_id: i64,
        phase_id_int: i64,
    ) -> Self {
        AnalyticsPhaseBuilder::Connection {
            common: CommonPhaseAttributes {
                phase_id,
                start_time,
                end_time: None,
                flow_id,
                phase_id_int,
            },
            connected_time: None,
            result: None,
            error_code: None,
        }
    }

    pub(super) fn set_connected_time(&mut self, new_connected_time: chrono::DateTime<chrono::Utc>) {
        match self {
            AnalyticsPhaseBuilder::Connection { ref mut connected_time, .. } => {
                if connected_time.is_none() {
                    *connected_time = Some(new_connected_time);
                } else {
                    warn!("duplicate connected time for connection phase");
                }
            }
            _ => {
                error!("set_connected_time called on a non-connection phase builder");
            }
        }
    }

    pub(super) fn finish_connection_phase_with_error(&mut self, code: ConnectionErrorCode) {
        match self {
            AnalyticsPhaseBuilder::Connection { ref mut error_code, ref mut result, .. } => {
                *result = Some(false);
                *error_code = Some(code);
            }
            _ => {
                error!(
                    "finish_connection_phase_with_error called on a non-connection phase builder"
                );
            }
        }
    }

    pub(super) fn finish_connection_phase(&mut self, end_time: chrono::DateTime<chrono::Utc>) {
        match self {
            AnalyticsPhaseBuilder::Connection { common, ref mut result, .. } => {
                common.end_time = Some(end_time);
                *result = Some(true);
            }
            _ => {
                error!("finish_connection_phase called on a non-connection phase builder");
            }
        }
    }

    pub(super) fn new_transfer_phase(
        phase_id: PhaseId,
        start_time: chrono::DateTime<chrono::Utc>,
        flow_id: i64,
        connection_key: ConnectionKey,
        direction: TransferDirection,
        payload_type: PayloadType,
        phase_id_int: i64,
    ) -> Self {
        AnalyticsPhaseBuilder::Transfer {
            common: CommonPhaseAttributes {
                phase_id,
                start_time,
                end_time: None,
                flow_id,
                phase_id_int,
            },
            connection_key,
            direction,
            payload_type,
            queue_end_time: None,
            result: None,
            size: None,
        }
    }

    pub(super) fn set_queue_end_time(&mut self, new_queue_end_time: chrono::DateTime<chrono::Utc>) {
        match self {
            AnalyticsPhaseBuilder::Transfer { ref mut queue_end_time, direction, .. } => {
                if *direction == TransferDirection::Incoming {
                    warn!("set_queue_end_time called on an incoming transfer phase builder");
                    return;
                }
                if queue_end_time.is_none() {
                    *queue_end_time = Some(new_queue_end_time);
                } else {
                    warn!("duplicate queue end time for transfer phase");
                }
            }
            _ => {
                error!("set_queue_end_time called on a non-transfer phase builder");
            }
        }
    }

    pub(super) fn set_size(&mut self, new_size: usize) {
        match self {
            AnalyticsPhaseBuilder::Transfer { ref mut size, .. } => {
                *size = Some(new_size);
            }
            _ => {
                error!("set_size called on a non-transfer phase builder");
            }
        }
    }

    pub(super) fn finish_transfer_phase_with_error(&mut self) {
        match self {
            AnalyticsPhaseBuilder::Transfer { ref mut result, .. } => {
                *result = Some(false);
            }
            _ => {
                error!("finish_transfer_phase_with_error called on a non-transfer phase builder");
            }
        }
    }

    pub(super) fn finish_transfer_phase(&mut self, end_time: chrono::DateTime<chrono::Utc>) {
        match self {
            AnalyticsPhaseBuilder::Transfer { common, ref mut result, .. } => {
                common.end_time = Some(end_time);
                *result = Some(true);
            }
            _ => {
                error!("finish_transfer_phase called on a non-transfer phase builder");
            }
        }
    }
}

impl From<ConnectionKey> for PhaseId {
    fn from(connection_key: ConnectionKey) -> Self {
        PhaseId::Connection {
            service_id: connection_key.service_id,
            direction: connection_key.direction,
            device_unique_id: connection_key.device_unique_id,
        }
    }
}

impl From<PayloadId> for PhaseId {
    fn from(payload_id: PayloadId) -> Self {
        PhaseId::Transfer { payload_id }
    }
}
