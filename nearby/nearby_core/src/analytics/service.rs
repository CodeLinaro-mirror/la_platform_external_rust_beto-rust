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

use crate::analytics::flow_manager::AnalyticsFlowManager;
use crate::analytics::logger::AnalyticsLoggerRecord;
use crate::analytics::phase_builder::{AnalyticsPhaseBuilder, PhaseId};
use crate::analytics::telemetry_client::TelemetryClient;
use crate::analytics::AnalyticsEvent;
use core_analytics_proto::{
    BetoCoreLog, Medium, NearbyUnifiedProtocolDiscoveryFirstDeviceFound,
    NearbyUnifiedProtocolDiscoveryStarted, NearbyUnifiedProtocolDiscoveryStopped,
    Result as DiscoveryResult, VisibilityScopeConverter,
};
use log::{debug, error, info, warn};
use rand::Rng;
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

fn generate_phase_id_int() -> i64 {
    let mut rng = rand::thread_rng();
    rng.gen_range(1..i64::MAX)
}

impl From<crate::medium::ConnectionMedium> for Medium {
    fn from(medium: crate::medium::ConnectionMedium) -> Self {
        match medium {
            crate::medium::ConnectionMedium::BleGatt
            | crate::medium::ConnectionMedium::BleL2cap => Medium::Ble,
            crate::medium::ConnectionMedium::WifiDirect { .. } => Medium::WifiDirect,
            crate::medium::ConnectionMedium::WifiAware => Medium::WifiAware,
            crate::medium::ConnectionMedium::WifiLan => Medium::WifiLan,
            _ => Medium::Unspecified,
        }
    }
}

impl From<crate::medium::ScanMedium> for Medium {
    fn from(medium: crate::medium::ScanMedium) -> Self {
        match medium {
            crate::medium::ScanMedium::Ble => Medium::Ble,
            crate::medium::ScanMedium::Mdns => Medium::Mdns,
            crate::medium::ScanMedium::WifiAware => Medium::WifiAware,
        }
    }
}

/// Converts a 128-bit ServiceId to a pair of 64-bit integers (low, high) for telemetry logging.
fn service_id_to_int64_pair(service_id: crate::analytics::ServiceId) -> (i64, i64) {
    let id_u128 = u128::from(service_id);
    let low = (id_u128 as u64) as i64;
    let high = ((id_u128 >> 64) as u64) as i64;
    (low, high)
}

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
) -> Option<BetoCoreLog> {
    match record.event {
        AnalyticsEvent::DiscoveryStarted { service_id, visibility_scope } => {
            let phase_id = PhaseId::Discovery { service_id };
            let flow_id = flow_manager.get_flow_id(phase_id.clone());
            let phase_id_int = generate_phase_id_int();
            let builder = AnalyticsPhaseBuilder::new_discovery_phase(
                phase_id.clone(),
                record.time,
                flow_id,
                visibility_scope,
                phase_id_int,
            );
            let old_builder = phases_map.insert(phase_id, builder);
            if old_builder.is_some() {
                warn!(
                    "Received duplicated discovery start event, the old start event is not stopped."
                );
            }
            let mut msg = NearbyUnifiedProtocolDiscoveryStarted::new();
            msg.set_phase_id(phase_id_int);
            let (service_id_low, service_id_high) = service_id_to_int64_pair(service_id);
            msg.set_service_id_low(service_id_low);
            msg.set_service_id_high(service_id_high);
            msg.set_visibility_scope(visibility_scope.to_proto_visibility_scope());
            msg.set_start_timestamp_millis(record.time.timestamp_millis());
            msg.set_flow_id(flow_id);

            let mut log = BetoCoreLog::new();
            log.set_discovery_started(msg);
            Some(log)
        }
        AnalyticsEvent::OnDeviceDiscovered { service_id, device_id, medium } => {
            let phase_id = PhaseId::Discovery { service_id };
            if let Some(builder) = phases_map.get_mut(&phase_id) {
                builder.add_discovered_device(device_id);
                let phase_id_int = builder.phase_id_int();
                if builder.report_first_device() {
                    let flow_id = builder.flow_id();
                    let mut msg = NearbyUnifiedProtocolDiscoveryFirstDeviceFound::new();
                    msg.set_phase_id(phase_id_int);
                    msg.set_device_found_timestamp_millis(record.time.timestamp_millis());
                    msg.set_medium(medium.into());
                    msg.set_flow_id(flow_id);

                    let mut log = BetoCoreLog::new();
                    log.set_discovery_first_device_found(msg);
                    return Some(log);
                }
            } else {
                warn!("Received on device discovered event for unknown phase ID: {phase_id:?}");
            }
            None
        }
        AnalyticsEvent::DiscoveryStopped { service_id, error } => {
            let phase_id = PhaseId::Discovery { service_id };
            if let Some(mut builder) = phases_map.remove(&phase_id) {
                let phase_id_int = builder.phase_id_int();
                let flow_id = builder.flow_id();
                let total_discovered_devices = builder.total_discovered_devices() as i32;
                builder.finish_discovery_phase(record.time);

                let result = match error {
                    Some(_) => DiscoveryResult::Failed,
                    None if total_discovered_devices == 0 => DiscoveryResult::Cancelled,
                    None => DiscoveryResult::Success,
                };

                let mut msg = NearbyUnifiedProtocolDiscoveryStopped::new();
                msg.set_phase_id(phase_id_int);
                msg.set_total_discovered_devices(total_discovered_devices);
                msg.set_stop_timestamp_millis(record.time.timestamp_millis());
                msg.set_result(result);
                msg.set_flow_id(flow_id);

                let mut log = BetoCoreLog::new();
                log.set_discovery_stopped(msg);
                Some(log)
            } else {
                warn!("Received discovery stop event for unknown phase ID: {phase_id:?}");
                None
            }
        }
        _ => {
            // TODO: process other records (broadcast, connection, transfer) and return BetoCoreLog.
            None
        }
    }
}

#[cfg(test)]
#[path = "tests/service_tests.rs"]
mod service_test;
