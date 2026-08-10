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
    AnalyticsPhaseBuilder, CommonPhaseAttributes, ConnectionErrorCode, PhaseId, TransferDirection,
};
use crate::analytics::{ConnectionDirection, ConnectionKey, PayloadType};
use crate::analytics::{PayloadId, ServiceId};
use crate::discovery::DeviceUniqueId;
use identity_manager::types::StableDeviceId;
use log::error;
use unified_protocol_common::VisibilityScope;

#[test]
fn test_connection_key_to_phase_id() -> Result<(), Box<dyn std::error::Error>> {
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let service_id = ServiceId::from(123);
    let connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id.clone(),
    };

    let phase_id: PhaseId = connection_key.into();

    assert_eq!(
        phase_id,
        PhaseId::Connection {
            service_id,
            direction: ConnectionDirection::Incoming,
            device_unique_id: device_id
        }
    );
    Ok(())
}

#[test]
fn test_new_discovery_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = chrono::Utc::now();
    let phase_id = PhaseId::Discovery { service_id: ServiceId::from(1) };
    let flow_id = 12345;
    let session_id = 11111;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: session_id,
    };
    let expected_visibility_scope = VisibilityScope::Everyone;

    let result = AnalyticsPhaseBuilder::new_discovery_phase(
        phase_id,
        start_time,
        flow_id,
        expected_visibility_scope,
        session_id,
    );

    match result {
        AnalyticsPhaseBuilder::Discovery { common, visibility_scope, .. } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(visibility_scope, expected_visibility_scope, "visibility_scope mismatch");
            assert_eq!(common.phase_id_int, session_id);
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Discovery phase builder but got non discovery phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_finish_discovery_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = chrono::Utc::now();
    let end_time = chrono::Utc::now();
    let phase_id = PhaseId::Discovery { service_id: ServiceId::from(1) };
    let flow_id = 12345;
    let session_id = 11111;
    let mut builder = AnalyticsPhaseBuilder::Discovery {
        common: CommonPhaseAttributes {
            phase_id: phase_id.clone(),
            start_time,
            end_time: None,
            flow_id,
            phase_id_int: session_id,
        },
        visibility_scope: VisibilityScope::Everyone,
        first_device_found_reported: false,
        discovered_devices: std::collections::HashSet::new(),
    };
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: Some(end_time),
        flow_id,
        phase_id_int: session_id,
    };

    builder.finish_discovery_phase(end_time);
    match builder {
        AnalyticsPhaseBuilder::Discovery { common, visibility_scope, .. } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(visibility_scope, VisibilityScope::Everyone, "visibility_scope mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Discovery phase builder but got non discovery phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_add_discovered_device() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = chrono::Utc::now();
    let phase_id = PhaseId::Discovery { service_id: ServiceId::from(1) };
    let flow_id = 12345;
    let session_id = 11111;
    let mut builder = AnalyticsPhaseBuilder::new_discovery_phase(
        phase_id,
        start_time,
        flow_id,
        VisibilityScope::Everyone,
        session_id,
    );

    assert_eq!(builder.total_discovered_devices(), 0);
    builder.add_discovered_device(100);
    assert_eq!(builder.total_discovered_devices(), 1);
    builder.add_discovered_device(100);
    assert_eq!(builder.total_discovered_devices(), 1);
    builder.add_discovered_device(200);
    assert_eq!(builder.total_discovered_devices(), 2);
    Ok(())
}

#[test]
fn test_new_broadcast_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = chrono::Utc::now();
    let phase_id = PhaseId::Broadcast { service_id: ServiceId::from(1) };
    let flow_id = 12345;
    let session_id = 11111;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: session_id,
    };
    let expected_visibility_scope = VisibilityScope::Everyone;

    let result = AnalyticsPhaseBuilder::new_broadcast_phase(
        phase_id,
        start_time,
        flow_id,
        expected_visibility_scope,
        session_id,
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
    let start_time = chrono::Utc::now();
    let end_time = chrono::Utc::now();
    let phase_id = PhaseId::Broadcast { service_id: ServiceId::from(1) };
    let flow_id = 12345;
    let session_id = 11111;
    let mut builder = AnalyticsPhaseBuilder::Broadcast {
        common: CommonPhaseAttributes {
            phase_id: phase_id.clone(),
            start_time,
            end_time: None,
            flow_id,
            phase_id_int: session_id,
        },
        visibility_scope: VisibilityScope::Everyone,
    };
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: Some(end_time),
        flow_id,
        phase_id_int: session_id,
    };

    builder.finish_broadcast_phase(end_time);
    match builder {
        AnalyticsPhaseBuilder::Broadcast { common, visibility_scope } => {
            assert_eq!(common, expect_common, "common attr mismatch");
            assert_eq!(visibility_scope, VisibilityScope::Everyone, "visibility_scope mismatch");
        }
        _ => {
            error!("AnalyticsPhaseBuilder type didn't match, expect a Broadcast phase builder but got non broadcast phase builder.");
        }
    }
    Ok(())
}

#[test]
fn test_new_connection_phase() -> Result<(), Box<dyn std::error::Error>> {
    let start_time = chrono::Utc::now();
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let phase_id = PhaseId::Connection {
        service_id: ServiceId::from(1),
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id.clone(),
    };
    let flow_id = 12345;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };

    let result = AnalyticsPhaseBuilder::new_connection_phase(phase_id, start_time, flow_id, 11111);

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
    let start_time = chrono::Utc::now();
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let phase_id = PhaseId::Connection {
        service_id: ServiceId::from(1),
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id.clone(),
    };
    let flow_id = 12345;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };
    let mut builder = AnalyticsPhaseBuilder::Connection {
        common: expect_common.clone(),
        connected_time: None,
        result: None,
        error_code: None,
    };

    let expect_connected_time = chrono::Utc::now();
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
    let start_time = chrono::Utc::now();
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let phase_id = PhaseId::Connection {
        service_id: ServiceId::from(1),
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id.clone(),
    };
    let flow_id = 12345;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };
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
    let start_time = chrono::Utc::now();
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let phase_id = PhaseId::Connection {
        service_id: ServiceId::from(1),
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id.clone(),
    };
    let flow_id = 12345;
    let common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };
    let mut expect_common = common.clone();
    let end_time = chrono::Utc::now();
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
    let start_time = chrono::Utc::now();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };

    let result = AnalyticsPhaseBuilder::new_transfer_phase(
        phase_id,
        start_time,
        flow_id,
        expect_connection_key.clone(),
        TransferDirection::Incoming,
        PayloadType::Bytes,
        11111,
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
    let start_time = chrono::Utc::now();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };
    let mut builder = AnalyticsPhaseBuilder::Transfer {
        common: expect_common.clone(),
        connection_key: expect_connection_key.clone(),
        direction: TransferDirection::Outgoing,
        payload_type: PayloadType::Bytes,
        queue_end_time: None,
        size: None,
        result: None,
    };

    let expect_queue_end_time = chrono::Utc::now();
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
    let start_time = chrono::Utc::now();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };
    let mut builder = AnalyticsPhaseBuilder::Transfer {
        common: expect_common.clone(),
        connection_key: expect_connection_key.clone(),
        direction: TransferDirection::Outgoing,
        payload_type: PayloadType::Bytes,
        queue_end_time: None,
        size: None,
        result: None,
    };

    let expect_queue_end_time = chrono::Utc::now();
    builder.set_queue_end_time(expect_queue_end_time);
    builder.set_queue_end_time(expect_queue_end_time + chrono::Duration::milliseconds(1000));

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
    let start_time = chrono::Utc::now();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };
    let mut builder = AnalyticsPhaseBuilder::Transfer {
        common: expect_common.clone(),
        connection_key: expect_connection_key.clone(),
        direction: TransferDirection::Incoming,
        payload_type: PayloadType::Bytes,
        queue_end_time: None,
        size: None,
        result: None,
    };

    let expect_queue_end_time = chrono::Utc::now();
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
    let start_time = chrono::Utc::now();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };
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
    let start_time = chrono::Utc::now();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let expect_common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };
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
    let start_time = chrono::Utc::now();
    let service_id = ServiceId::from(1);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let expect_connection_key = ConnectionKey {
        service_id,
        direction: ConnectionDirection::Incoming,
        device_unique_id: device_id,
    };
    let phase_id = PhaseId::Transfer { payload_id: PayloadId(123) };
    let flow_id = 12345;
    let common = CommonPhaseAttributes {
        phase_id: phase_id.clone(),
        start_time,
        end_time: None,
        flow_id,
        phase_id_int: 11111,
    };
    let expect_end_time = chrono::Utc::now();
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
