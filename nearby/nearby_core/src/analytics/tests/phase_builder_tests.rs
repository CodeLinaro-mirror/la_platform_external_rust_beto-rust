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

use crate::analytics::phase_builder::{
    AnalyticsPhaseBuilder, CommonPhaseAttributes, ConnectionErrorCode, PhaseId, ProtocolKey,
    TransferDirection,
};
use crate::analytics::{ConnectionDirection, ConnectionKey, PayloadType};
use crate::discovery::DeviceUniqueId;
use crate::{DeviceInfo, DiscoveryProtocol, PayloadId, ServiceId};
use core_analytics_proto::{
    AnalyticsVisibilityScope, BroadcastSession, DeviceInfo as DeviceInfoProto,
    DeviceType as DeviceTypeProto, DiscoverySession, PresenceClientLog, PresenceSession,
    PresenceSessionType, RangingProcess,
};
use identity_manager::types::StableDeviceId;
use log::error;
use protobuf::Serialize;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use unified_protocol_common::{FormFactor, VisibilityScope};

#[test]
fn test_connection_key_to_phase_id() -> Result<(), Box<dyn std::error::Error>> {
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let service_id = ServiceId::from(123);
    let connection_key = ConnectionKey {
        protocol: DiscoveryProtocol::Presence { service_id },
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id.clone(),
    };

    let phase_id: PhaseId = connection_key.into();

    assert_eq!(
        phase_id,
        PhaseId::Connection {
            key: ProtocolKey::Presence(service_id),
            direction: ConnectionDirection::Incoming,
            device_unique_id: device_id
        }
    );
    Ok(())
}

#[test]
fn test_new_discovery_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let phase_id = PhaseId::Discovery { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let expected_visibility_scope = AnalyticsVisibilityScope::VisibilityScopeEveryone;

    let result = AnalyticsPhaseBuilder::new_discovery_phase(
        phase_id,
        start_time,
        flow_id,
        expected_visibility_scope,
    );

    match result {
        AnalyticsPhaseBuilder::Discovery { common, ranging_process, visibility_scope } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(ranging_process.len(), 0, "RangingProcess mismatch");
            assert_eq!(visibility_scope, expected_visibility_scope, "visibility_scope mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Discovery phase builder but got non discovery phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_add_device_info() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let phase_id = PhaseId::Discovery { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let mut builder = AnalyticsPhaseBuilder::Discovery {
        common: expect_common.clone(),
        ranging_process: HashMap::new(),
        visibility_scope: AnalyticsVisibilityScope::VisibilityScopeEveryone,
    };

    builder.add_device_info(
        123,
        DeviceInfo::Presence {
            name: "test".to_string(),
            is_name_truncated: false,
            image_url: None,
            device_type: FormFactor::Phone,
            data_elements: HashSet::new(),
            visibility_scope: VisibilityScope::Everyone,
        },
        #[allow(clippy::expect_used)]
        start_time
            .checked_add(Duration::from_millis(5678))
            .expect("time exceeded the Instant bound"),
    );

    match builder {
        AnalyticsPhaseBuilder::Discovery { common, ranging_process, visibility_scope } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(ranging_process.len(), 1, "RangingProcess mismatch");
            let process_proto = ranging_process.get(&123);
            assert!(process_proto.is_some(), "Not found the device id in the map");
            let process_proto = process_proto.ok_or("device id doesn't match")?;
            assert_eq!(
                process_proto.device_info().device_name_length(),
                4,
                "device name length mismatch"
            );
            assert_eq!(
                process_proto.device_info().device_type(),
                DeviceTypeProto::Phone,
                "device type mismatch"
            );
            assert_eq!(
                process_proto.device_info().latency_millis(),
                5678,
                "latency millis mismatch"
            );
            assert_eq!(
                visibility_scope,
                AnalyticsVisibilityScope::VisibilityScopeEveryone,
                "visibility_scope mismatch"
            );
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Discovery phase builder but got non discovery phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_finish_discovery_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let end_time = Instant::now();
    let phase_id = PhaseId::Discovery { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let flow_id = 12345;
    let mut ranging_process_proto = RangingProcess::new();
    let mut device_info_proto = DeviceInfoProto::new();
    device_info_proto.set_device_name_length(345);
    ranging_process_proto.set_device_info(device_info_proto);
    let mut builder = AnalyticsPhaseBuilder::Discovery {
        common: CommonPhaseAttributes {
            phase_id: phase_id.clone(),
            start_time,
            end_time: None,
            flow_id,
        },
        ranging_process: HashMap::from([(123, ranging_process_proto)]),
        visibility_scope: AnalyticsVisibilityScope::VisibilityScopeEveryone,
    };
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: Some(end_time),
        flow_id,
    };

    builder.finish_discovery_phase(end_time);
    match builder {
        AnalyticsPhaseBuilder::Discovery { common, ranging_process, visibility_scope } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(ranging_process.len(), 1, "RangingProcess mismatch");
            let process_proto = ranging_process.get(&123);
            assert!(process_proto.is_some(), "Not found the device id in the map");
            let process_proto = process_proto.ok_or("device id doesn't match")?;
            assert_eq!(
                process_proto.device_info().device_name_length(),
                345,
                "device name length mismatch"
            );
            assert_eq!(
                visibility_scope,
                AnalyticsVisibilityScope::VisibilityScopeEveryone,
                "visibility_scope mismatch"
            );
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Discovery phase builder but got non discovery phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_new_broadcast_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let phase_id = PhaseId::Broadcast { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let expected_visibility_scope = AnalyticsVisibilityScope::VisibilityScopeEveryone;

    let result = AnalyticsPhaseBuilder::new_broadcast_phase(
        phase_id,
        start_time,
        flow_id,
        expected_visibility_scope,
    );

    match result {
        AnalyticsPhaseBuilder::Broadcast { common, visibility_scope } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(visibility_scope, expected_visibility_scope, "visibility_scope mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Broadcast phase builder but got non broadcast phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_finish_broadcast_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let end_time = Instant::now();
    let phase_id = PhaseId::Broadcast { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let flow_id = 12345;
    let mut builder = AnalyticsPhaseBuilder::Broadcast {
        common: CommonPhaseAttributes {
            phase_id: phase_id.clone(),
            start_time,
            end_time: None,
            flow_id,
        },
        visibility_scope: AnalyticsVisibilityScope::VisibilityScopeEveryone,
    };
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: Some(end_time),
        flow_id,
    };

    builder.finish_broadcast_phase(end_time);
    match builder {
        AnalyticsPhaseBuilder::Broadcast { common, visibility_scope } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(
                visibility_scope,
                AnalyticsVisibilityScope::VisibilityScopeEveryone,
                "visibility_scope mismatch"
            );
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Broadcast phase builder but got non broadcast phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_new_connection_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let phase_id = PhaseId::Connection {
        key: ProtocolKey::Presence(ServiceId::from(1)),
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id.clone(),
    };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };

    let result = AnalyticsPhaseBuilder::new_connection_phase(phase_id, start_time, flow_id);

    match result {
        AnalyticsPhaseBuilder::Connection { common, connected_time, result, error_code } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(connected_time, None, "connected_time mismatch");
            assert_eq!(result, None, "result mismatch");
            assert_eq!(error_code, None, "error_code mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Connection phase builder but got non connection phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_set_connected_time() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let phase_id = PhaseId::Connection {
        key: ProtocolKey::Presence(ServiceId::from(1)),
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id.clone(),
    };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let mut builder = AnalyticsPhaseBuilder::Connection {
        common: expect_common.clone(),
        connected_time: None,
        result: None,
        error_code: None,
    };

    let expect_connected_time = Instant::now();
    builder.set_connected_time(expect_connected_time);

    match builder {
        AnalyticsPhaseBuilder::Connection { common, connected_time, result, error_code } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(connected_time, Some(expect_connected_time), "connected_time mismatch");
            assert_eq!(result, None, "result mismatch");
            assert_eq!(error_code, None, "error_code mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Connection phase builder but got non connection phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_finish_connection_phase_with_error() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let phase_id = PhaseId::Connection {
        key: ProtocolKey::Presence(ServiceId::from(1)),
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id.clone(),
    };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let mut builder = AnalyticsPhaseBuilder::Connection {
        common: expect_common.clone(),
        connected_time: None,
        result: None,
        error_code: None,
    };

    builder.finish_connection_phase_with_error(ConnectionErrorCode::UserCancelled);

    match builder {
        AnalyticsPhaseBuilder::Connection { common, connected_time, result, error_code } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(connected_time, None, "connected_time mismatch");
            assert_eq!(result, Some(false), "result mismatch");
            assert_eq!(error_code, Some(ConnectionErrorCode::UserCancelled), "error_code mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Connection phase builder but got non connection phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_finish_connection_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let phase_id = PhaseId::Connection {
        key: ProtocolKey::Presence(ServiceId::from(1)),
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id.clone(),
    };
    let flow_id = 12345;
    let common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let mut expect_common = common.clone();
    let end_time = Instant::now();
    expect_common.end_time = Some(end_time);
    let mut builder = AnalyticsPhaseBuilder::Connection {
        common: expect_common.clone(),
        connected_time: None,
        result: None,
        error_code: None,
    };

    builder.finish_connection_phase(end_time);

    match builder {
        AnalyticsPhaseBuilder::Connection { common, connected_time, result, error_code } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(connected_time, None, "connected_time mismatch");
            assert_eq!(result, Some(true), "result mismatch");
            assert_eq!(error_code, None, "error_code mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Connection phase builder but got non connection phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_new_transfer_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };

    let result = AnalyticsPhaseBuilder::new_transfer_phase(
        phase_id,
        start_time,
        flow_id,
        expect_connection_key.clone(),
        TransferDirection::Incoming,
        PayloadType::Bytes,
    );

    match result {
        AnalyticsPhaseBuilder::Transfer {
            common,
            connection_key,
            direction,
            queue_end_time,
            payload_type,
            size,
            result,
        } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(connection_key, expect_connection_key, "connection_key mismatch");
            assert_eq!(direction, TransferDirection::Incoming, "direction mismatch");
            assert_eq!(payload_type, PayloadType::Bytes, "payload_type mismatch");
            assert_eq!(queue_end_time, None, "queue_end_time mismatch");
            assert_eq!(size, None, "size mismatch");
            assert_eq!(result, None, "result mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Transfer phase builder but got non transfer phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_set_queue_end_time_on_outgoing_and_success() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let mut builder = AnalyticsPhaseBuilder::Transfer {
        common: expect_common.clone(),
        connection_key: expect_connection_key.clone(),
        direction: TransferDirection::Outgoing,
        payload_type: PayloadType::Bytes,
        queue_end_time: None,
        size: None,
        result: None,
    };

    let expect_queue_end_time = Instant::now();
    builder.set_queue_end_time(expect_queue_end_time);

    match builder {
        AnalyticsPhaseBuilder::Transfer {
            common,
            connection_key,
            direction,
            queue_end_time,
            payload_type,
            size,
            result,
        } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(connection_key, expect_connection_key, "connection_key mismatch");
            assert_eq!(direction, TransferDirection::Outgoing, "direction mismatch");
            assert_eq!(payload_type, PayloadType::Bytes, "payload_type mismatch");
            assert_eq!(queue_end_time, Some(expect_queue_end_time), "queue_end_time mismatch");
            assert_eq!(size, None, "size mismatch");
            assert_eq!(result, None, "result mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Transfer phase builder but got non transfer phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_set_queue_end_time_on_outgoing_twice_and_skip_second(
) -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let mut builder = AnalyticsPhaseBuilder::Transfer {
        common: expect_common.clone(),
        connection_key: expect_connection_key.clone(),
        direction: TransferDirection::Outgoing,
        payload_type: PayloadType::Bytes,
        queue_end_time: None,
        size: None,
        result: None,
    };

    let expect_queue_end_time = Instant::now();
    builder.set_queue_end_time(expect_queue_end_time);
    builder.set_queue_end_time(expect_queue_end_time + Duration::from_millis(1000));

    match builder {
        AnalyticsPhaseBuilder::Transfer { queue_end_time, .. } => {
            assert_eq!(queue_end_time, Some(expect_queue_end_time), "queue_end_time mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Transfer phase builder but got non transfer phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_set_queue_end_time_on_incoming_and_skip() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let mut builder = AnalyticsPhaseBuilder::Transfer {
        common: expect_common.clone(),
        connection_key: expect_connection_key.clone(),
        direction: TransferDirection::Incoming,
        payload_type: PayloadType::Bytes,
        queue_end_time: None,
        size: None,
        result: None,
    };

    let expect_queue_end_time = Instant::now();
    builder.set_queue_end_time(expect_queue_end_time);

    match builder {
        AnalyticsPhaseBuilder::Transfer { queue_end_time, .. } => {
            assert_eq!(queue_end_time, None, "queue_end_time mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Transfer phase builder but got non transfer phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_set_size() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let mut builder = AnalyticsPhaseBuilder::Transfer {
        common: expect_common.clone(),
        connection_key: expect_connection_key.clone(),
        direction: TransferDirection::Incoming,
        payload_type: PayloadType::Bytes,
        queue_end_time: None,
        size: None,
        result: None,
    };

    builder.set_size(5678);

    match builder {
        AnalyticsPhaseBuilder::Transfer {
            common,
            connection_key,
            direction,
            queue_end_time,
            payload_type,
            size,
            result,
        } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(connection_key, expect_connection_key, "connection_key mismatch");
            assert_eq!(direction, TransferDirection::Incoming, "direction mismatch");
            assert_eq!(payload_type, PayloadType::Bytes, "payload_type mismatch");
            assert_eq!(queue_end_time, None, "queue_end_time mismatch");
            assert_eq!(size, Some(5678), "size mismatch");
            assert_eq!(result, None, "result mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Transfer phase builder but got non transfer phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_finish_transfer_phase_with_error() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let mut builder = AnalyticsPhaseBuilder::Transfer {
        common: expect_common.clone(),
        connection_key: expect_connection_key.clone(),
        direction: TransferDirection::Incoming,
        payload_type: PayloadType::Bytes,
        queue_end_time: None,
        size: Some(12345),
        result: None,
    };

    builder.finish_transfer_phase_with_error();

    match builder {
        AnalyticsPhaseBuilder::Transfer {
            common,
            connection_key,
            direction,
            queue_end_time,
            payload_type,
            size,
            result,
        } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(connection_key, expect_connection_key, "connection_key mismatch");
            assert_eq!(direction, TransferDirection::Incoming, "direction mismatch");
            assert_eq!(payload_type, PayloadType::Bytes, "payload_type mismatch");
            assert_eq!(queue_end_time, None, "queue_end_time mismatch");
            assert_eq!(size, Some(12345), "size mismatch");
            assert_eq!(result, Some(false), "result mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Transfer phase builder but got non transfer phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_finish_transfer_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        protocol,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let common =
        CommonPhaseAttributes { phase_id: phase_id.clone(), start_time, end_time: None, flow_id };
    let expect_end_time = Instant::now();
    let mut expect_common = common.clone();
    expect_common.end_time = Some(expect_end_time);
    let mut builder = AnalyticsPhaseBuilder::Transfer {
        common,
        connection_key: expect_connection_key.clone(),
        direction: TransferDirection::Incoming,
        payload_type: PayloadType::Bytes,
        queue_end_time: None,
        size: Some(12345),
        result: None,
    };

    builder.finish_transfer_phase(expect_end_time);

    match builder {
        AnalyticsPhaseBuilder::Transfer {
            common,
            connection_key,
            direction,
            queue_end_time,
            payload_type,
            size,
            result,
        } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(connection_key, expect_connection_key, "connection_key mismatch");
            assert_eq!(direction, TransferDirection::Incoming, "direction mismatch");
            assert_eq!(payload_type, PayloadType::Bytes, "payload_type mismatch");
            assert_eq!(queue_end_time, None, "queue_end_time mismatch");
            assert_eq!(size, Some(12345), "size mismatch");
            assert_eq!(result, Some(true), "result mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Transfer phase builder but got non transfer phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_into_clearcut_event_discovery() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let end_time = start_time + Duration::from_millis(100);
    let phase_id = PhaseId::Broadcast { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let flow_id = 12345;
    let builder = AnalyticsPhaseBuilder::Discovery {
        common: CommonPhaseAttributes { phase_id, start_time, end_time: Some(end_time), flow_id },
        ranging_process: HashMap::new(),
        visibility_scope: AnalyticsVisibilityScope::VisibilityScopeEveryone,
    };

    let result_log: PresenceClientLog = builder.into();

    let mut expect_log_proto = PresenceClientLog::new();
    expect_log_proto.set_session_type(PresenceSessionType::DiscoverySession);
    let mut expect_discovery_session = DiscoverySession::new();
    expect_discovery_session.set_duration_millis(100);
    expect_discovery_session
        .visibility_scope_mut()
        .push(AnalyticsVisibilityScope::VisibilityScopeEveryone);
    let mut expect_session = PresenceSession::new();
    expect_session.set_discovery_session(expect_discovery_session);
    expect_log_proto.set_session(expect_session);

    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        expect_log_proto.serialize().unwrap_or_default()
    );
    Ok(())
}

#[test]
fn test_into_clearcut_event_broadcast() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = Instant::now();
    let end_time = start_time + Duration::from_millis(100);
    let flow_id = 12345;
    let builder = AnalyticsPhaseBuilder::Broadcast {
        common: CommonPhaseAttributes {
            phase_id: PhaseId::Broadcast { key: ProtocolKey::Presence(ServiceId::from(1)) },
            start_time,
            end_time: Some(end_time),
            flow_id,
        },
        visibility_scope: AnalyticsVisibilityScope::VisibilityScopeEveryone,
    };

    let result_log: PresenceClientLog = builder.into();

    let mut expect_log_proto = PresenceClientLog::new();
    expect_log_proto.set_session_type(PresenceSessionType::BroadcastSession);
    let mut expect_broadcast_session = BroadcastSession::new();
    expect_broadcast_session.set_duration_millis(100);
    expect_broadcast_session
        .set_visibility_scope(AnalyticsVisibilityScope::VisibilityScopeEveryone);
    let mut expect_session = PresenceSession::new();
    expect_session.set_broadcast_session(expect_broadcast_session);
    expect_log_proto.set_session(expect_session);

    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        expect_log_proto.serialize().unwrap_or_default()
    );
    Ok(())
}
