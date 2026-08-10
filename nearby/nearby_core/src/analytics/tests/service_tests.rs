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

#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use std::{error::Error, time::Duration};

use crate::analytics::flow_manager::AnalyticsFlowManager;
use crate::analytics::logger::AnalyticsLoggerRecord;
use crate::analytics::phase_builder::{AnalyticsPhaseBuilder, PhaseId};
use crate::analytics::service::process_record;
use crate::analytics::tests::mock_telemetry_client::MockTelemetryClient;
use crate::analytics::{service::AnalyticsService, AnalyticsEvent};
use crate::analytics::{ConnectionDirection, ConnectionKey, EndpointSide, PayloadType};
use crate::analytics::{ConnectionFailureCause, PayloadId, ServiceId};
use crate::discovery::DeviceUniqueId;
use core_analytics_proto::{Medium, Result as DiscoveryResult, VisibilityScopeConverter};
use identity_manager::types::StableDeviceId;
use std::collections::HashMap;
use tokio::sync::broadcast;
use unified_protocol_common::VisibilityScope;

#[tokio::test(start_paused = true)]
async fn test_event_logged_via_telemetryclient() -> Result<(), Box<dyn Error>> {
    let _ = env_logger::builder().is_test(true).try_init();

    // 1. Create a `broadcast::channel`.
    let (sender, receiver) = broadcast::channel(100);

    // 2. Create an `AnalyticsService` with the mock uploader and a small buffer size.
    let mock_telemetry_client = MockTelemetryClient::new();
    let call_count = mock_telemetry_client.call_count.clone();
    let _service = AnalyticsService::new(receiver, Box::new(mock_telemetry_client));

    // 3. Send 5 phase.
    for _ in 0..5 {
        let _ = sender.send(AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStarted {
                service_id: ServiceId::from(1),
                visibility_scope: VisibilityScope::SelfScope,
            },
            time: chrono::Utc::now(),
        })?;
        let _ = sender.send(AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStopped { service_id: ServiceId::from(1), error: None },
            time: chrono::Utc::now(),
        })?;
    }

    // Allow server to process.
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 4. The mock client should have received 10 requests (5 DiscoveryStarted + 5 DiscoveryStopped).
    assert_eq!(*call_count.lock().unwrap(), 10);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_discovery_session_group() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);

    let date_time = chrono::Utc::now();
    let visibility_scope = VisibilityScope::Everyone;
    // With the discovery start event, should return discovery started log
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStarted { service_id, visibility_scope },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_some());
    let log1 = result1.unwrap();
    assert!(log1.has_discovery_started());
    let discovery_started = log1.discovery_started();
    let session_id = discovery_started.phase_id();
    let flow_id = discovery_started.flow_id();
    assert_ne!(session_id, 0);
    assert_ne!(flow_id, 0);
    assert_eq!(discovery_started.service_id_low(), 1);
    assert_eq!(discovery_started.service_id_high(), 0);
    assert_eq!(discovery_started.visibility_scope(), visibility_scope.to_proto_visibility_scope());
    assert_eq!(discovery_started.start_timestamp_millis(), date_time.timestamp_millis());

    // With on device discovered, should return discovery_first_device_found log
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OnDeviceDiscovered {
                service_id,
                device_id: 12345,
                medium: crate::medium::ScanMedium::Ble,
            },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_some());
    let log2 = result2.unwrap();
    assert!(log2.has_discovery_first_device_found());
    let first_device_found = log2.discovery_first_device_found();
    assert_eq!(first_device_found.phase_id(), session_id);
    assert_eq!(first_device_found.flow_id(), flow_id);
    assert_eq!(first_device_found.medium(), Medium::Ble);
    assert_eq!(first_device_found.device_found_timestamp_millis(), date_time.timestamp_millis());

    // With the discovery stop event, should return discovery stopped log
    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStopped { service_id, error: None },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );

    assert!(result3.is_some());
    let log3 = result3.unwrap();
    assert!(log3.has_discovery_stopped());
    let discovery_stopped = log3.discovery_stopped();
    assert_eq!(discovery_stopped.phase_id(), session_id);
    assert_eq!(discovery_stopped.flow_id(), flow_id);
    assert_eq!(discovery_stopped.total_discovered_devices(), 1);
    assert_eq!(discovery_stopped.result(), DiscoveryResult::Success);
    assert_eq!(discovery_stopped.stop_timestamp_millis(), date_time.timestamp_millis());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_discovery_session_group_multiple_devices() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);

    let date_time = chrono::Utc::now();
    let visibility_scope = VisibilityScope::Everyone;
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStarted { service_id, visibility_scope },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_some());
    let log1 = result1.unwrap();
    let session_id = log1.discovery_started().phase_id();
    let flow_id = log1.discovery_started().flow_id();

    // First device discovered should return FirstDeviceFound log
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OnDeviceDiscovered {
                service_id,
                device_id: 12345,
                medium: crate::medium::ScanMedium::Ble,
            },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_some());

    // Second device discovered should return None (only first device reported immediately)
    let result2_second = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OnDeviceDiscovered {
                service_id,
                device_id: 12346,
                medium: crate::medium::ScanMedium::Ble,
            },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2_second.is_none());

    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStopped { service_id, error: None },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );

    assert!(result3.is_some());
    let log3 = result3.unwrap();
    assert!(log3.has_discovery_stopped());
    let discovery_stopped = log3.discovery_stopped();
    assert_eq!(discovery_stopped.phase_id(), session_id);
    assert_eq!(discovery_stopped.flow_id(), flow_id);
    assert_eq!(discovery_stopped.total_discovered_devices(), 2);
    assert_eq!(discovery_stopped.result(), DiscoveryResult::Success);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_discovery_session_group_duplicate_devices() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);

    let date_time = chrono::Utc::now();
    let visibility_scope = VisibilityScope::Everyone;
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStarted { service_id, visibility_scope },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_some());
    let log1 = result1.unwrap();
    let session_id = log1.discovery_started().phase_id();
    let flow_id = log1.discovery_started().flow_id();

    // First device discovered should return FirstDeviceFound log
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OnDeviceDiscovered {
                service_id,
                device_id: 12345,
                medium: crate::medium::ScanMedium::Ble,
            },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_some());

    // Duplicate device ID discovered should return None and not increment count
    let result2_dup = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OnDeviceDiscovered {
                service_id,
                device_id: 12345,
                medium: crate::medium::ScanMedium::Ble,
            },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2_dup.is_none());

    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStopped { service_id, error: None },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );

    assert!(result3.is_some());
    let log3 = result3.unwrap();
    assert!(log3.has_discovery_stopped());
    let discovery_stopped = log3.discovery_stopped();
    assert_eq!(discovery_stopped.phase_id(), session_id);
    assert_eq!(discovery_stopped.flow_id(), flow_id);
    assert_eq!(discovery_stopped.total_discovered_devices(), 1);
    assert_eq!(discovery_stopped.result(), DiscoveryResult::Success);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_discovery_session_group_zero_devices_cancelled() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);

    let date_time = chrono::Utc::now();
    let visibility_scope = VisibilityScope::Everyone;
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStarted { service_id, visibility_scope },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_some());
    let log1 = result1.unwrap();
    let session_id = log1.discovery_started().phase_id();
    let flow_id = log1.discovery_started().flow_id();

    // Stop discovery without discovering any devices
    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStopped { service_id, error: None },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );

    assert!(result3.is_some());
    let log3 = result3.unwrap();
    assert!(log3.has_discovery_stopped());
    let discovery_stopped = log3.discovery_stopped();
    assert_eq!(discovery_stopped.phase_id(), session_id);
    assert_eq!(discovery_stopped.flow_id(), flow_id);
    assert_eq!(discovery_stopped.total_discovered_devices(), 0);
    assert_eq!(discovery_stopped.result(), DiscoveryResult::Cancelled);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_discovery_session_group_failed() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);

    let date_time = chrono::Utc::now();
    let visibility_scope = VisibilityScope::Everyone;
    let _ = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStarted { service_id, visibility_scope },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );

    // Stop discovery with an error
    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStopped {
                service_id,
                error: Some(crate::analytics::DiscoveryErrorCode::CodecError),
            },
            time: date_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );

    assert!(result3.is_some());
    let log3 = result3.unwrap();
    assert!(log3.has_discovery_stopped());
    let discovery_stopped = log3.discovery_stopped();
    assert_eq!(discovery_stopped.result(), DiscoveryResult::Failed);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_broadcast_phase_group() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);

    let _duration_millis: u16 = 300;
    // With the broadcast start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::BroadcastStarted { service_id },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the broadcast stop event, returns none for now during transition
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::BroadcastStopped { service_id },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );

    assert!(result2.is_none());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_connection_phase_group_for_rejected_connection() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };

    // With the connection start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionStarted { connection_key: connection_key.clone() },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the connection rejected event, returns none for now during transition
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionRejected {
                connection_key: connection_key.clone(),
                endpoint: EndpointSide::Local,
                reason: None,
            },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_connection_phase_group_for_failed_connection() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };

    // With the connection start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionStarted { connection_key: connection_key.clone() },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the connection failed event, returns none for now during transition
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionFailed {
                connection_key: connection_key.clone(),
                cause: ConnectionFailureCause::MediumFailure,
            },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_connection_phase_group_for_success_connection() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };

    // With the connection start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionStarted { connection_key: connection_key.clone() },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the connection init event, should return none
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionInit { connection_key: connection_key.clone() },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    // With the connection disconnected event, returns none for now during transition
    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionDisconnected {
                connection_key: connection_key.clone(),
                endpoint: EndpointSide::Local,
                reason: None,
            },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result3.is_none());

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_incoming_transfer_phase_group_for_failed_transfer() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let payload_id = PayloadId(123);

    // With the incoming transfer start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::IncomingTransferStart {
                connection_key,
                payload_id,
                payload_type: PayloadType::Bytes,
            },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the incoming transfer failed event, returns none for now during transition
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::IncomingTransferFailed { payload_id },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_incoming_transfer_phase_group_for_success_transfer() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let payload_id = PayloadId(123);

    // With the incoming transfer start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::IncomingTransferStart {
                connection_key,
                payload_id,
                payload_type: PayloadType::Bytes,
            },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the incoming transfer complete event, returns none for now during transition
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::IncomingTransferComplete { payload_id, size: 5678 },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_transfer_phase_group_for_failed_transfer() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let payload_id = PayloadId(123);

    // With the outgoing transfer init event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferInit {
                connection_key,
                payload_id,
                size: 5678,
                payload_type: PayloadType::Bytes,
            },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the outgoing transfer start event, should return none
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferStart { payload_id },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    // With the outgoing transfer failed event, returns none for now during transition
    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferFailed { payload_id },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result3.is_none());

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_transfer_phase_group_for_success_transfer() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let payload_id = PayloadId(123);

    // With the outgoing transfer init event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferInit {
                connection_key,
                payload_id,
                size: 5678,
                payload_type: PayloadType::Bytes,
            },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the outgoing transfer start event, should return none
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferStart { payload_id },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    // With the outgoing transfer complete event, returns none for now during transition
    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferComplete { payload_id },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result3.is_none());

    Ok(())
}

#[test]
fn test_service_id_to_int64_clamping() -> Result<(), Box<dyn std::error::Error>> {
    let mut phases_map = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let large_service_id = ServiceId::from(u128::MAX);

    let result = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStarted {
                service_id: large_service_id,
                visibility_scope: VisibilityScope::Everyone,
            },
            time: chrono::Utc::now(),
        },
        &mut phases_map,
        &mut flow_manager,
    );

    assert!(result.is_some());
    let log = result.unwrap();
    assert_eq!(log.discovery_started().service_id_low(), -1);
    assert_eq!(log.discovery_started().service_id_high(), -1);

    Ok(())
}
