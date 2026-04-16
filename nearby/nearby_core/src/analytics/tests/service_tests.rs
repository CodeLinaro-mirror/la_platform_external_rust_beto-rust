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

use std::{error::Error, time::Duration, time::Instant};

use crate::analytics::flow_manager::AnalyticsFlowManager;
use crate::analytics::logger::AnalyticsLoggerRecord;
use crate::analytics::phase_builder::{AnalyticsPhaseBuilder, PhaseId};
use crate::analytics::service::process_record;
use crate::analytics::tests::mock_telemetry_client::MockTelemetryClient;
use crate::analytics::{service::AnalyticsService, AnalyticsEvent};
use crate::analytics::{ConnectionDirection, ConnectionKey, EndpointSide, PayloadType};
use crate::discovery::DeviceUniqueId;
use crate::{
    BroadcastProtocol, ConnectionFailureCause, DeviceInfo, DiscoveryProtocol, PayloadId, ServiceId,
};
use core_analytics_proto::{
    AnalyticsVisibilityScope, BroadcastSession, DeviceInfo as DeviceInfoProto, DeviceTypeConverter,
    DiscoverySession, PresenceClientLog, PresenceSession, PresenceSessionType, RangingProcess,
    VisibilityScopeConverter,
};
use identity_common::definitions::{FormFactor, VisibilityScope};
use identity_manager::types::StableDeviceId;
use protobuf::Serialize;
use std::collections::{HashMap, HashSet};
use tokio::sync::broadcast;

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
                protocol: DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
                visibility_scope: VisibilityScope::SelfScope { provider: None },
            },
            time: Instant::now(),
        })?;
        let _ = sender.send(AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStopped {
                protocol: DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            },
            time: Instant::now(),
        })?;
    }

    // Allow server to process.
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 4. The mock client should have received 5 requests.
    assert_eq!(*call_count.lock().unwrap(), 5);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_discovery_ession_group() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };

    let start_time = Instant::now();
    let duration_millis: u16 = 300;
    let latency_millis: u16 = 100;
    let device_type = FormFactor::Phone;
    let visibility_scope = VisibilityScope::Public;
    // With the discovery start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStarted {
                protocol: protocol.clone(),
                visibility_scope: visibility_scope.clone(),
            },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With on device discovered, should return none
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OnDeviceDiscovered {
                protocol: protocol.clone(),
                device_id: 12345,
                device_info: DeviceInfo::Presence {
                    name: "test".to_string(),
                    is_name_truncated: false,
                    image_url: None,
                    device_type,
                    data_elements: HashSet::new(),
                    visibility_scope: visibility_scope.clone(),
                },
            },
            time: start_time + Duration::from_millis(latency_millis.into()),
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    // With the discovery stop event, should return log proto
    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::DiscoveryStopped { protocol: protocol.clone() },
            time: start_time + Duration::from_millis(duration_millis.into()),
        },
        &mut phases_map,
        &mut flow_manager,
    );

    let result_log = result3.expect("should return log proto");
    let presence_client_log = build_log_with_discovery_phase(
        4,
        duration_millis,
        latency_millis,
        device_type,
        visibility_scope.to_analytics_visibility_scope(),
    );
    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        presence_client_log.serialize().unwrap_or_default()
    );

    Ok(())
}

fn build_log_with_discovery_phase(
    name_len: u16,
    duration_millis: u16,
    latency_millis: u16,
    device_type: FormFactor,
    visibility_scope: AnalyticsVisibilityScope,
) -> PresenceClientLog {
    let mut device_info_proto = DeviceInfoProto::new();
    device_info_proto.set_device_name_length(name_len.into());
    device_info_proto.set_device_type(device_type.to_device_type());
    device_info_proto.set_latency_millis(latency_millis.into());
    let mut process_proto = RangingProcess::new();
    process_proto.set_device_info(device_info_proto);

    let mut discovery_session = DiscoverySession::new();
    discovery_session.set_duration_millis(duration_millis.into());
    discovery_session.visibility_scope_mut().push(visibility_scope);
    discovery_session.ranging_process_mut().extend(vec![process_proto]);

    let mut session = PresenceSession::new();
    session.set_discovery_session(discovery_session);

    let mut log_proto = PresenceClientLog::new();
    log_proto.set_session_type(PresenceSessionType::DiscoverySession);
    log_proto.set_session(session);
    log_proto
}

#[tokio::test(start_paused = true)]
async fn test_broadcast_phase_group() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let protocol = BroadcastProtocol::Presence {
        service_id: ServiceId::from(1),
        data_elements: Default::default(),
        visibility_scope: VisibilityScope::Public,
        device_capabilities: None,
    };

    let start_time = Instant::now();
    let duration_millis: u16 = 300;
    let visibility_scope = VisibilityScope::Public;
    // With the broadcast start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::BroadcastStarted { protocol: protocol.clone() },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the broadcast stop event, should return log proto
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::BroadcastStopped { protocol: protocol.clone() },
            time: start_time + Duration::from_millis(duration_millis.into()),
        },
        &mut phases_map,
        &mut flow_manager,
    );

    let result_log = result2.expect("should return log proto");
    let presence_client_log = build_log_with_broadcast_phase(
        duration_millis,
        visibility_scope.to_analytics_visibility_scope(),
    );
    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        presence_client_log.serialize().unwrap_or_default()
    );

    Ok(())
}

fn build_log_with_broadcast_phase(
    duration_millis: u16,
    visibility_scope: AnalyticsVisibilityScope,
) -> PresenceClientLog {
    let mut broadcast_session = BroadcastSession::new();
    broadcast_session.set_duration_millis(duration_millis.into());
    broadcast_session.set_visibility_scope(visibility_scope);

    let mut session = PresenceSession::new();
    session.set_broadcast_session(broadcast_session);

    let mut log_proto = PresenceClientLog::new();
    log_proto.set_session_type(PresenceSessionType::BroadcastSession);
    log_proto.set_session(session);
    log_proto
}

#[tokio::test(start_paused = true)]
async fn test_connection_phase_group_for_rejected_connection() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };

    let start_time = Instant::now();
    // With the connection start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionStarted { connection_key: connection_key.clone() },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the connection rejected event, should return log proto
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionRejected {
                connection_key: connection_key.clone(),
                endpoint: EndpointSide::Local,
                reason: None,
            },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );

    let result_log = result2.expect("should return log proto");
    let presence_client_log = PresenceClientLog::new();
    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        presence_client_log.serialize().unwrap_or_default()
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_connection_phase_group_for_failed_connection() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };

    let start_time = Instant::now();
    // With the connection start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionStarted { connection_key: connection_key.clone() },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the connection failed event, should return log proto
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionFailed {
                connection_key: connection_key.clone(),
                cause: ConnectionFailureCause::MediumFailure,
            },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );

    let result_log = result2.expect("should return log proto");
    let presence_client_log = PresenceClientLog::new();
    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        presence_client_log.serialize().unwrap_or_default()
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_connection_phase_group_for_success_connection() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };

    let start_time = Instant::now();
    // With the connection start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionStarted { connection_key: connection_key.clone() },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the connection init event, should return none
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionInit { connection_key: connection_key.clone() },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    // With the connection disconnected event, should return log proto
    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::ConnectionDisconnected {
                connection_key: connection_key.clone(),
                endpoint: EndpointSide::Local,
                reason: None,
            },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );

    let result_log = result3.expect("should return log proto");
    let presence_client_log = PresenceClientLog::new();
    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        presence_client_log.serialize().unwrap_or_default()
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_incoming_transfer_phase_group_for_failed_transfer() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let payload_id = PayloadId(123);

    let start_time = Instant::now();
    // With the incoming transfer start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::IncomingTransferStart {
                connection_key,
                payload_id,
                payload_type: PayloadType::Bytes,
            },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the incoming transfer failed event, should return log proto
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::IncomingTransferFailed { payload_id },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );

    let result_log = result2.expect("should return log proto");
    let presence_client_log = PresenceClientLog::new();
    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        presence_client_log.serialize().unwrap_or_default()
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_incoming_transfer_phase_group_for_success_transfer() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let payload_id = PayloadId(123);

    let start_time = Instant::now();
    // With the incoming transfer start event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::IncomingTransferStart {
                connection_key,
                payload_id,
                payload_type: PayloadType::Bytes,
            },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the incoming transfer complete event, should return the log
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::IncomingTransferComplete { payload_id, size: 5678 },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_some());

    let result_log = result2.expect("should return log proto");
    let presence_client_log = PresenceClientLog::new();
    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        presence_client_log.serialize().unwrap_or_default()
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_transfer_phase_group_for_failed_transfer() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let payload_id = PayloadId(123);

    let start_time = Instant::now();
    // With the outgoing transfer init event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferInit {
                connection_key,
                payload_id,
                size: 5678,
                payload_type: PayloadType::Bytes,
            },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the outgoing transfer start event, should return none
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferStart { payload_id },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    // With the outgoing transfer failed event, should return the log
    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferFailed { payload_id },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result3.is_some());

    let result_log = result3.expect("should return log proto");
    let presence_client_log = PresenceClientLog::new();
    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        presence_client_log.serialize().unwrap_or_default()
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_transfer_phase_group_for_success_transfer() -> Result<(), Box<dyn Error>> {
    let mut phases_map: HashMap<PhaseId, AnalyticsPhaseBuilder> = HashMap::new();
    let mut flow_manager = AnalyticsFlowManager::new();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let payload_id = PayloadId(123);

    let start_time = Instant::now();
    // With the outgoing transfer init event, should return none
    let result1 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferInit {
                connection_key,
                payload_id,
                size: 5678,
                payload_type: PayloadType::Bytes,
            },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result1.is_none());

    // With the outgoing transfer start event, should return none
    let result2 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferStart { payload_id },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result2.is_none());

    // With the outgoing transfer complete event, should return the log
    let result3 = process_record(
        AnalyticsLoggerRecord {
            event: AnalyticsEvent::OutgoingTransferComplete { payload_id },
            time: start_time,
        },
        &mut phases_map,
        &mut flow_manager,
    );
    assert!(result3.is_some());

    let result_log = result3.expect("should return log proto");
    let presence_client_log = PresenceClientLog::new();
    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        presence_client_log.serialize().unwrap_or_default()
    );

    Ok(())
}
