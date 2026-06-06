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

use crate::analytics::flow_manager::{AnalyticsFlowManager, FlowKey};
use crate::analytics::phase_builder::{PhaseId, ProtocolKey};
use crate::analytics::ConnectionDirection;
use crate::discovery::DeviceUniqueId;
use crate::{PayloadId, ServiceId};
use identity_manager::types::StableDeviceId;

#[test]
fn test_phase_id_to_flow_key() -> Result<(), Box<dyn std::error::Error>> {
    let phase_id_a = PhaseId::Broadcast { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let phase_id_b = PhaseId::Broadcast { key: ProtocolKey::Presence(ServiceId::from(9)) };
    let phase_id_c = PhaseId::Discovery { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let phase_id_d = PhaseId::Connection {
        key: ProtocolKey::Presence(ServiceId::from(1)),
        direction: ConnectionDirection::Outgoing,
        device_unique_id: DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
    };
    let phase_id_e = PhaseId::Connection {
        key: ProtocolKey::Presence(ServiceId::from(1)),
        direction: ConnectionDirection::Incoming,
        device_unique_id: DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
    };

    let flow_key_a: FlowKey = phase_id_a.into();
    let flow_key_b: FlowKey = phase_id_b.into();
    let flow_key_c: FlowKey = phase_id_c.into();
    let flow_key_d: FlowKey = phase_id_d.into();
    let flow_key_e: FlowKey = phase_id_e.into();

    assert_eq!(
        flow_key_a,
        FlowKey::BroadcastRole { key: ProtocolKey::Presence(ServiceId::from(1)) }
    );
    assert_eq!(
        flow_key_b,
        FlowKey::BroadcastRole { key: ProtocolKey::Presence(ServiceId::from(9)) }
    );
    assert_eq!(
        flow_key_c,
        FlowKey::DiscoveryRole { key: ProtocolKey::Presence(ServiceId::from(1)) }
    );
    assert_eq!(
        flow_key_d,
        FlowKey::DiscoveryRole { key: ProtocolKey::Presence(ServiceId::from(1)) }
    );
    assert_eq!(
        flow_key_e,
        FlowKey::BroadcastRole { key: ProtocolKey::Presence(ServiceId::from(1)) }
    );
    Ok(())
}

#[test]
#[should_panic]
fn test_phase_transfer_to_flow_key_should_panic() {
    let transfer_phase = PhaseId::Transfer { payload_id: PayloadId(123) };
    let _key = FlowKey::from(transfer_phase);
}

#[test]
fn test_return_new_flow_id_for_same_broadcast_phase() -> Result<(), Box<dyn std::error::Error>> {
    let mut flow_manager = AnalyticsFlowManager::new();
    let phase_id = PhaseId::Broadcast { key: ProtocolKey::Presence(ServiceId::from(1)) };

    let flow_id_a = flow_manager.get_flow_id(phase_id.clone());
    let flow_id_b = flow_manager.get_flow_id(phase_id);

    assert_ne!(flow_id_a, flow_id_b);
    Ok(())
}

#[test]
fn test_return_new_flow_id_for_same_discovery_phase() -> Result<(), Box<dyn std::error::Error>> {
    let mut flow_manager = AnalyticsFlowManager::new();
    let phase_id = PhaseId::Discovery { key: ProtocolKey::Presence(ServiceId::from(1)) };

    let flow_id_a = flow_manager.get_flow_id(phase_id.clone());
    let flow_id_b = flow_manager.get_flow_id(phase_id);

    assert_ne!(flow_id_a, flow_id_b);
    Ok(())
}

#[test]
fn test_return_new_flow_id_for_broadcast_and_discovery_phase(
) -> Result<(), Box<dyn std::error::Error>> {
    let mut flow_manager = AnalyticsFlowManager::new();
    let phase_id_a = PhaseId::Broadcast { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let phase_id_b = PhaseId::Discovery { key: ProtocolKey::Presence(ServiceId::from(1)) };

    let flow_id_a = flow_manager.get_flow_id(phase_id_a);
    let flow_id_b = flow_manager.get_flow_id(phase_id_b);

    assert_ne!(flow_id_a, flow_id_b);
    Ok(())
}

#[test]
fn test_return_same_flow_id_for_connection_phase_with_existing_flow(
) -> Result<(), Box<dyn std::error::Error>> {
    let mut flow_manager = AnalyticsFlowManager::new();
    let phase_id_a = PhaseId::Broadcast { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let phase_id_b = PhaseId::Discovery { key: ProtocolKey::Presence(ServiceId::from(1)) };
    let phase_id_c = PhaseId::Connection {
        key: ProtocolKey::Presence(ServiceId::from(1)),
        direction: ConnectionDirection::Incoming,
        device_unique_id: DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
    };
    let phase_id_d = PhaseId::Connection {
        key: ProtocolKey::Presence(ServiceId::from(1)),
        direction: ConnectionDirection::Outgoing,
        device_unique_id: DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
    };

    let flow_id_a = flow_manager.get_flow_id(phase_id_a);
    let flow_id_b = flow_manager.get_flow_id(phase_id_b);
    let flow_id_c = flow_manager.get_flow_id(phase_id_c);
    let flow_id_d = flow_manager.get_flow_id(phase_id_d);

    assert_eq!(flow_id_a, flow_id_c);
    assert_eq!(flow_id_b, flow_id_d);
    Ok(())
}

#[test]
fn test_retrun_new_flow_id_for_connection_phase_wo_existing_flow(
) -> Result<(), Box<dyn std::error::Error>> {
    let mut flow_manager = AnalyticsFlowManager::new();
    let phase_id_a = PhaseId::Connection {
        key: ProtocolKey::Presence(ServiceId::from(1)),
        direction: ConnectionDirection::Incoming,
        device_unique_id: DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
    };
    let phase_id_b = PhaseId::Connection {
        key: ProtocolKey::Presence(ServiceId::from(1)),
        direction: ConnectionDirection::Outgoing,
        device_unique_id: DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
    };

    let flow_id_a = flow_manager.get_flow_id(phase_id_a);
    let flow_id_b = flow_manager.get_flow_id(phase_id_b);

    assert_ne!(flow_id_a, flow_id_b);
    Ok(())
}
