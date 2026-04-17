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

//! This module defines the analytics service.

use crate::analytics::phase_builder::{ConnectionErrorCode, TransferDirection};
use crate::analytics::telemetry_client::TelemetryClient;
use crate::analytics::EndpointSide;
use crate::ConnectionFailureCause;
use crate::{
    analytics::{
        event_builder::AnalyticsEventBuilder,
        flow_manager::AnalyticsFlowManager,
        logger::AnalyticsLoggerRecord,
        phase_builder::{AnalyticsPhaseBuilder, PhaseId},
        AnalyticsEvent,
    },
    BroadcastProtocol,
};
use core_analytics_proto::{PresenceClientLog, VisibilityScopeConverter};
use log::{debug, error, info, warn};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

/// The service that collects and processes analytics events.
pub(crate) struct AnalyticsService {
    task_handle: JoinHandle<()>,
}

const DEFAULT_CLEARCUT_URL: &str = "https://play.googleapis.com/staging/log/batch";
const DEFAULT_FLUSH_INTERVAL: Duration = Duration::from_secs(1800); // 30 min
const DEFAULT_MAX_BUFFER_SIZE_BYTES: usize = 10000_usize;

impl AnalyticsService {
    /// Creates a new analytics service and starts the service task.
    pub(crate) fn new(
        receiver: broadcast::Receiver<AnalyticsLoggerRecord>,
        telemetry_client: Box<dyn TelemetryClient + Send + 'static>,
    ) -> Self {
        // The service subscribes to the logger and starts its processing loop in the background.
        let task_handle = start(receiver, telemetry_client);
        Self { task_handle }
    }
}

impl Drop for AnalyticsService {
    fn drop(&mut self) {
        info!("Aborting analytics service task.");
        self.task_handle.abort();
    }
}

/// Starts the background task and sends any events it receives to the clearcut logger.
fn start(
    mut receiver: broadcast::Receiver<AnalyticsLoggerRecord>,
    mut telemetry_client: Box<dyn TelemetryClient + Send + 'static>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
        let mut flow_manager = AnalyticsFlowManager::new();
        loop {
            match receiver.recv().await {
                Ok(record) => {
                    let log = process_record(record, &mut phases_map, &mut flow_manager);
                    if let Some(log) = log {
                        let log_result = telemetry_client.log(log).await;
                        debug!("Clearcut event logged: {log_result:?}");
                        if let Err(e) = log_result {
                            error!("Failed to write log: {e:?}");
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    warn!("Analytics service lagged, skipped {n} events.");
                }
                Err(broadcast::error::RecvError::Closed) => {
                    info!("Analytics service sender has been closed, stopping service.");
                    break;
                }
            }
        }
    })
}

fn process_record(
    record: AnalyticsLoggerRecord,
    phases_map: &mut HashMap<PhaseId, AnalyticsPhaseBuilder>,
    flow_manager: &mut AnalyticsFlowManager,
) -> Option<PresenceClientLog> {
    match record.event {
        AnalyticsEvent::DiscoveryStarted { protocol, visibility_scope } => {
            let phase_id: PhaseId = protocol.into();
            let flow_id = flow_manager.get_flow_id(phase_id.clone());
            let builder = AnalyticsPhaseBuilder::new_discovery_phase(
                phase_id.clone(),
                record.time,
                flow_id,
                visibility_scope.to_analytics_visibility_scope(),
            );
            let old_builder = phases_map.insert(phase_id, builder);
            if old_builder.is_some() {
                warn!(
                    "Received duplicated discovery start event, the old start event is not stopped."
                );
            }
            None
        }
        AnalyticsEvent::OnDeviceDiscovered { protocol, device_id, device_info } => {
            let phase_id: PhaseId = protocol.into();
            if let Some(builder) = phases_map.get_mut(&phase_id) {
                builder.add_device_info(device_id, device_info, record.time);
            } else {
                warn!("Received on device discovered event for unknown phase ID: {phase_id:?}");
            }
            None
        }
        AnalyticsEvent::DiscoveryStopped { protocol } => {
            let phase_id: PhaseId = protocol.into();
            if let Some(mut builder) = phases_map.remove(&phase_id) {
                builder.finish_discovery_phase(record.time);
                Some(builder.into())
            } else {
                warn!("Received discovery stop event for unknown phase ID: {phase_id:?}");
                None
            }
        }
        AnalyticsEvent::BroadcastStarted { protocol } => {
            let phase_id: PhaseId = protocol.clone().into();
            let visibility_scope = match protocol {
                BroadcastProtocol::Presence { visibility_scope, .. } => visibility_scope,
            };
            let flow_id = flow_manager.get_flow_id(phase_id.clone());
            let builder = AnalyticsPhaseBuilder::new_broadcast_phase(
                phase_id.clone(),
                record.time,
                flow_id,
                visibility_scope.to_analytics_visibility_scope(),
            );
            let old_builder = phases_map.insert(phase_id, builder);
            if old_builder.is_some() {
                warn!(
                    "Received duplicated broadcast start event, the old start event is not stopped."
                );
            }
            None
        }
        AnalyticsEvent::BroadcastStopped { protocol } => {
            let phase_id: PhaseId = protocol.into();
            if let Some(mut builder) = phases_map.remove(&phase_id) {
                builder.finish_broadcast_phase(record.time);
                Some(builder.into())
            } else {
                warn!("Received broadcast stop event for unknown phase ID: {phase_id:?}");
                None
            }
        }
        AnalyticsEvent::ConnectionStarted { connection_key } => {
            let phase_id: PhaseId = connection_key.into();
            let flow_id = flow_manager.get_flow_id(phase_id.clone());
            let builder =
                AnalyticsPhaseBuilder::new_connection_phase(phase_id.clone(), record.time, flow_id);
            let old_builder = phases_map.insert(phase_id, builder);
            if old_builder.is_some() {
                warn!(
                    "Received duplicated connection start event, the old start event is not stopped."
                );
            }
            None
        }
        AnalyticsEvent::ConnectionInit { connection_key } => {
            let phase_id: PhaseId = connection_key.into();
            if let Some(builder) = phases_map.get_mut(&phase_id) {
                builder.set_connected_time(record.time);
            } else {
                warn!("Received connection init event for unknown phase ID: {phase_id:?}");
            }
            None
        }
        AnalyticsEvent::ConnectionRejected { connection_key, endpoint, .. } => {
            let phase_id: PhaseId = connection_key.into();
            if let Some(mut builder) = phases_map.remove(&phase_id) {
                builder.finish_connection_phase_with_error(if endpoint == EndpointSide::Local {
                    ConnectionErrorCode::UserCancelled
                } else {
                    ConnectionErrorCode::ClientServiceCancelled
                });
                Some(builder.into())
            } else {
                warn!("Received connection rejected event for unknown phase ID: {phase_id:?}");
                None
            }
        }
        AnalyticsEvent::ConnectionDisconnected { connection_key, .. } => {
            let phase_id: PhaseId = connection_key.into();
            if let Some(mut builder) = phases_map.remove(&phase_id) {
                builder.finish_connection_phase(record.time);
                Some(builder.into())
            } else {
                warn!("Received connection disconnected event for unknown phase ID: {phase_id:?}");
                None
            }
        }
        AnalyticsEvent::ConnectionFailed { connection_key, cause } => {
            let phase_id: PhaseId = connection_key.into();
            if let Some(mut builder) = phases_map.remove(&phase_id) {
                let error = match cause {
                    ConnectionFailureCause::MediumFailure => ConnectionErrorCode::MediumFailure,
                    ConnectionFailureCause::BandWidthUpgradeFailure => {
                        ConnectionErrorCode::BandWidthUpgradeFailure
                    }
                    ConnectionFailureCause::ProtocolFailure => ConnectionErrorCode::ProtocolFailure,
                };
                builder.finish_connection_phase_with_error(error);
                Some(builder.into())
            } else {
                warn!("Received connection rejected event for unknown phase ID: {phase_id:?}");
                None
            }
        }
        AnalyticsEvent::IncomingTransferStart { connection_key, payload_id, payload_type } => {
            let flow_id = flow_manager.get_flow_id(connection_key.clone().into());
            let phase_id: PhaseId = payload_id.into();
            let builder = AnalyticsPhaseBuilder::new_transfer_phase(
                phase_id.clone(),
                record.time,
                flow_id,
                connection_key,
                TransferDirection::Incoming,
                payload_type,
            );
            let old_builder = phases_map.insert(phase_id, builder);
            if old_builder.is_some() {
                warn!(
                    "Received duplicated incoming transfer start event, the old start event is not stopped."
                );
            }
            None
        }
        AnalyticsEvent::IncomingTransferComplete { payload_id, size } => {
            let phase_id: PhaseId = payload_id.into();
            if let Some(mut builder) = phases_map.remove(&phase_id) {
                builder.set_size(size);
                builder.finish_transfer_phase(record.time);
                Some(builder.into())
            } else {
                warn!(
                    "Received incoming transfer complete event for unknown phase ID: {phase_id:?}"
                );
                None
            }
        }
        AnalyticsEvent::IncomingTransferFailed { payload_id } => {
            let phase_id: PhaseId = payload_id.into();
            if let Some(mut builder) = phases_map.remove(&phase_id) {
                builder.finish_transfer_phase_with_error();
                Some(builder.into())
            } else {
                warn!("Received incoming transfer failed event for unknown phase ID: {phase_id:?}");
                None
            }
        }
        AnalyticsEvent::OutgoingTransferInit { payload_id, connection_key, size, payload_type } => {
            let flow_id = flow_manager.get_flow_id(connection_key.clone().into());
            let phase_id: PhaseId = payload_id.into();
            let mut builder = AnalyticsPhaseBuilder::new_transfer_phase(
                phase_id.clone(),
                record.time,
                flow_id,
                connection_key,
                TransferDirection::Outgoing,
                payload_type,
            );
            builder.set_size(size);
            let old_builder = phases_map.insert(phase_id, builder);
            if old_builder.is_some() {
                warn!(
                    "Received duplicated outgoing transfer init event, the old start event is not stopped."
                );
            }
            None
        }
        AnalyticsEvent::OutgoingTransferStart { payload_id } => {
            let phase_id: PhaseId = payload_id.into();
            if let Some(builder) = phases_map.get_mut(&phase_id) {
                builder.set_queue_end_time(record.time);
            } else {
                warn!("Received outgoing transfer start event for unknown phase ID: {phase_id:?}");
            }
            None
        }
        AnalyticsEvent::OutgoingTransferComplete { payload_id } => {
            let phase_id: PhaseId = payload_id.into();
            if let Some(mut builder) = phases_map.remove(&phase_id) {
                builder.finish_transfer_phase(record.time);
                Some(builder.into())
            } else {
                warn!(
                    "Received outgoing transfer complete event for unknown phase ID: {phase_id:?}"
                );
                None
            }
        }
        AnalyticsEvent::OutgoingTransferFailed { payload_id } => {
            let phase_id: PhaseId = payload_id.into();
            if let Some(mut builder) = phases_map.remove(&phase_id) {
                builder.finish_transfer_phase_with_error();
                Some(builder.into())
            } else {
                warn!("Received outgoing transfer failed event for unknown phase ID: {phase_id:?}");
                None
            }
        }
        // TODO: implement the logic.
        AnalyticsEvent::BandwidthUpgradeFailed { .. } => None,
        AnalyticsEvent::BandwidthUpgraded { .. } => None,

        AnalyticsEvent::CredentialUpdateEvent { identify_type } => {
            let builder = AnalyticsEventBuilder::new_credential_update_event(identify_type);
            Some(builder.into())
        } // TODO: add more non-phase events.
    }
}

#[cfg(test)]
#[path = "tests/service_tests.rs"]
mod service_test;
