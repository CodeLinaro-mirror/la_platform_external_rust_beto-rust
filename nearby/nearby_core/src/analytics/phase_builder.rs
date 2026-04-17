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
use crate::discovery::DeviceUniqueId;
use crate::{BroadcastProtocol, DeviceInfo, DiscoveryProtocol, PayloadId, ServiceId};
use core_analytics_proto::{
    AnalyticsVisibilityScope, BroadcastSession, DeviceInfo as DeviceInfoProto, DeviceTypeConverter,
    DiscoverySession, PresenceClientLog, PresenceSession, PresenceSessionType, RangingProcess,
};
use log::{error, warn};
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::time::Instant;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum ProtocolKey {
    Presence(ServiceId),
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum TransferDirection {
    Outgoing,
    Incoming,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum PhaseId {
    Discovery {
        key: ProtocolKey,
    },
    Broadcast {
        key: ProtocolKey,
    },
    Connection {
        key: ProtocolKey,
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
    pub(super) start_time: Instant,
    pub(super) end_time: Option<Instant>,
    pub(super) flow_id: i64,
}

// Define all possible phase builder.
// TODO: add more logic.
#[derive(Clone, Debug)]
pub(super) enum AnalyticsPhaseBuilder {
    Discovery {
        common: CommonPhaseAttributes,
        ranging_process: HashMap<u64, RangingProcess>,
        visibility_scope: AnalyticsVisibilityScope,
    },
    Broadcast {
        common: CommonPhaseAttributes,
        visibility_scope: AnalyticsVisibilityScope,
    },
    Connection {
        common: CommonPhaseAttributes,
        connected_time: Option<Instant>,
        result: Option<bool>,
        error_code: Option<ConnectionErrorCode>,
    },
    Transfer {
        common: CommonPhaseAttributes,
        connection_key: ConnectionKey,
        direction: TransferDirection,
        queue_end_time: Option<Instant>,
        payload_type: PayloadType,
        size: Option<usize>,
        result: Option<bool>,
    },
}

impl AnalyticsPhaseBuilder {
    pub(super) fn new_discovery_phase(
        phase_id: PhaseId,
        start_time: Instant,
        flow_id: i64,
        visibility_scope: AnalyticsVisibilityScope,
    ) -> Self {
        AnalyticsPhaseBuilder::Discovery {
            common: CommonPhaseAttributes { phase_id, start_time, end_time: None, flow_id },
            ranging_process: HashMap::new(),
            visibility_scope,
        }
    }

    pub(super) fn finish_discovery_phase(&mut self, end_time: Instant) {
        match self {
            AnalyticsPhaseBuilder::Discovery { common, .. } => {
                common.end_time = Some(end_time);
            }
            _ => {
                error!("finish_discovery_phase called on a non-discovery phase builder");
            }
        }
    }

    pub(crate) fn add_device_info(
        &mut self,
        device_id: u64,
        device_info: DeviceInfo,
        current_time: Instant,
    ) {
        match self {
            AnalyticsPhaseBuilder::Discovery { common, ranging_process, .. } => {
                match ranging_process.entry(device_id) {
                    Entry::Vacant(entry) => {
                        let mut process_proto = RangingProcess::new();
                        match device_info {
                            DeviceInfo::Presence { name, device_type, .. } => {
                                let mut device_info_proto = DeviceInfoProto::new();
                                match name.len().try_into() {
                                    Ok(v) => device_info_proto.set_device_name_length(v),
                                    Err(e) => {
                                        error!(
                                            "device name length can't be converted to i32: {e:?}"
                                        )
                                    }
                                }
                                device_info_proto.set_device_type(device_type.to_device_type());
                                match current_time
                                    .duration_since(common.start_time)
                                    .as_millis()
                                    .try_into()
                                {
                                    Ok(v) => device_info_proto.set_latency_millis(v),
                                    Err(e) => {
                                        error!("latency millis can't be converted to i64: {e:?}")
                                    }
                                };
                                // TODO: fill the medium info.
                                process_proto.set_device_info(device_info_proto);
                                let _ = entry.insert(process_proto);
                            }
                            DeviceInfo::Legacy { .. } => {
                                warn!("Not support legacy device info when adding device info");
                            }
                        }
                    }
                    Entry::Occupied(_) => {
                        warn!("Found duplicate device when adding device info");
                    }
                }
            }
            _ => {
                error!("add_device_info called on a non-discovery phase builder");
            }
        }
    }

    pub(super) fn new_broadcast_phase(
        phase_id: PhaseId,
        start_time: Instant,
        flow_id: i64,
        visibility_scope: AnalyticsVisibilityScope,
    ) -> Self {
        AnalyticsPhaseBuilder::Broadcast {
            common: CommonPhaseAttributes { phase_id, start_time, end_time: None, flow_id },
            visibility_scope,
        }
    }

    pub(super) fn finish_broadcast_phase(&mut self, end_time: Instant) {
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
        start_time: Instant,
        flow_id: i64,
    ) -> Self {
        AnalyticsPhaseBuilder::Connection {
            common: CommonPhaseAttributes { phase_id, start_time, end_time: None, flow_id },
            connected_time: None,
            result: None,
            error_code: None,
        }
    }

    pub(super) fn set_connected_time(&mut self, new_connected_time: Instant) {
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

    pub(super) fn finish_connection_phase(&mut self, end_time: Instant) {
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
        start_time: Instant,
        flow_id: i64,
        connection_key: ConnectionKey,
        direction: TransferDirection,
        payload_type: PayloadType,
    ) -> Self {
        AnalyticsPhaseBuilder::Transfer {
            common: CommonPhaseAttributes { phase_id, start_time, end_time: None, flow_id },
            connection_key,
            direction,
            payload_type,
            queue_end_time: None,
            result: None,
            size: None,
        }
    }

    pub(super) fn set_queue_end_time(&mut self, new_queue_end_time: Instant) {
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

    pub(super) fn finish_transfer_phase(&mut self, end_time: Instant) {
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

impl From<AnalyticsPhaseBuilder> for PresenceClientLog {
    fn from(builder: AnalyticsPhaseBuilder) -> Self {
        let mut log_proto: PresenceClientLog = PresenceClientLog::new();
        match builder {
            AnalyticsPhaseBuilder::Discovery { common, ranging_process, visibility_scope } => {
                log_proto.set_session_type(PresenceSessionType::DiscoverySession);
                let mut discovery_session = DiscoverySession::new();
                if let Some(end_time) = common.end_time {
                    let duration = end_time.duration_since(common.start_time);
                    discovery_session.set_duration_millis(duration.as_millis() as i64);
                } else {
                    error!("Discovery session ended without an end_time.");
                }
                discovery_session.ranging_process_mut().extend(ranging_process.into_values());
                discovery_session.visibility_scope_mut().push(visibility_scope);
                let mut session = PresenceSession::new();
                session.set_discovery_session(discovery_session);
                log_proto.set_session(session);
                // TODO: convert other discovery session info.
            }
            AnalyticsPhaseBuilder::Broadcast { common, visibility_scope } => {
                log_proto.set_session_type(PresenceSessionType::BroadcastSession);
                let mut broadcast_session = BroadcastSession::new();
                if let Some(end_time) = common.end_time {
                    let duration = end_time.duration_since(common.start_time);
                    broadcast_session.set_duration_millis(duration.as_millis() as i64);
                } else {
                    error!("Broadcast session ended without an end_time.");
                }
                broadcast_session.set_visibility_scope(visibility_scope);
                let mut session = PresenceSession::new();
                session.set_broadcast_session(broadcast_session);
                log_proto.set_session(session);
            }
            AnalyticsPhaseBuilder::Connection { .. } => {
                // TODO: convert the connection phase builder to the proto.
            }
            AnalyticsPhaseBuilder::Transfer { .. } => {
                // TODO: convert the transfer phase builder to the proto.
            }
        }

        log_proto
    }
}

impl From<DiscoveryProtocol> for ProtocolKey {
    fn from(protocol: DiscoveryProtocol) -> Self {
        match protocol {
            DiscoveryProtocol::Presence { service_id } => ProtocolKey::Presence(service_id),
        }
    }
}

impl From<ConnectionKey> for PhaseId {
    fn from(connection_key: ConnectionKey) -> Self {
        PhaseId::Connection {
            key: connection_key.protocol.into(),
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

impl From<DiscoveryProtocol> for PhaseId {
    fn from(protocol: DiscoveryProtocol) -> Self {
        match protocol {
            DiscoveryProtocol::Presence { service_id } => {
                PhaseId::Discovery { key: ProtocolKey::Presence(service_id) }
            }
        }
    }
}

impl From<BroadcastProtocol> for PhaseId {
    fn from(protocol: BroadcastProtocol) -> Self {
        match protocol {
            BroadcastProtocol::Presence { service_id, .. } => {
                PhaseId::Broadcast { key: ProtocolKey::Presence(service_id) }
            }
        }
    }
}
