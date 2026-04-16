// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::fused_discovery_engine::discovery_engine_request::{
    DiscoveryEngineRequest, DistanceMeasurementAccuracy, PresenceAction, PresenceIdentity,
};
use crate::fused_discovery_engine::discovery_engine_result::DeviceInstanceType;
use crate::fused_discovery_engine::endpoint_id::EndpointId;
use crate::fused_discovery_engine::endpoint_info::EndpointInfo;
use crate::fused_discovery_engine::NearbyMedium;
use std::cmp::PartialEq;
use std::hash::Hash;
use std::net::SocketAddr;

const MAX_ID_SIZE: usize = 8;
/// Unique ID to represent a remote device.
pub(crate) type DeviceId = i64;
/// `dedup_id` is used to associate multiple "virtual" `device_ids` into the same physical
/// device. A `device_id` is generated from Presence advertisements. A remote device may
/// broadcast multiple advertisement sessions and each session will generate a `device_id`.
/// To associate all the `device_ids` from the same physical device, the `dedup_id is defined
/// per physical device instead of per advertisement session.
pub(crate) type DedupId = i64;

/// `DeviceState` keeps the discovery intermediate result in `discovered_device_info` and tracks
/// the states (`device_request_state` etc.) in the discovery process.
/// It is initialized when a discovered device is reported from `ScanController` to
/// `FusedDiscoveryEngine`.
/// Its states are updated by various input events: `DiscoveryEngineRequest` change,
/// discovered device, ranging update etc.
#[derive(Clone)]
pub(crate) struct DeviceState {
    // TODO: remove the duplicated `device_id` here since it is in the key already?
    pub(crate) device_id: DeviceId,
    pub(crate) dedup_id: DedupId,
    pub(crate) discovered_device_info: DiscoveredDeviceInfo,
    pub(crate) device_request_state: DeviceRequestState,
    /// True if the device discovery has been reported.
    pub(crate) discovery_reported: bool,
    pub(crate) report_discovery_after_gatt_releasing: bool,
    pub(crate) report_update_after_gatt_releasing: bool,
}

impl DeviceState {
    pub fn new(
        device_id: DeviceId,
        dedup_id: DeviceId,
        discovered_device_info: DiscoveredDeviceInfo,
        device_request_state: DeviceRequestState,
    ) -> DeviceState {
        Self {
            device_id,
            dedup_id,
            discovered_device_info,
            device_request_state,
            discovery_reported: false,
            report_discovery_after_gatt_releasing: false,
            report_update_after_gatt_releasing: false,
        }
    }
}

/// Description of a discovered device reported from `ScanController` to `FusedDiscoveryEngine`.
/// [`DiscoveredDeviceInfo`] is decoded from a V0 advertisement or V1 section plus some extra
/// information added by `ScanController`.
#[derive(Clone, Default, Debug, PartialEq)]
pub(crate) struct DiscoveredDeviceInfo {
    /// Identity type of the discovered device.
    pub(crate) identity: PresenceIdentity,

    /// Below fields are decoded from data elements of an advertisement/section.
    pub(crate) actions: Vec<PresenceAction>,
    pub(crate) tx_power: Option<i8>,
    pub(crate) connection_info: Option<ConnectionInfo>,
    // TODO: sync with NP Spec lib definition.
    pub(crate) context_sequence_number: Option<u8>,
    pub(crate) device_type: DeviceType,
    pub(crate) cast_id: Option<[u8; MAX_ID_SIZE]>,
    pub(crate) dedup_hint: Option<[u8; MAX_ID_SIZE]>,
    pub(crate) psm: Option<u16>,
    pub(crate) connectivity_info: Vec<ConnectivityInfo>,
    pub(crate) uwb_connectivity_capability: UwbConnectivityCapability,

    /// Below fields are decoded from metadata.
    pub(crate) decrypted_metadata: Vec<u8>,
    pub(crate) device_name: String,
    pub(crate) device_instance_type: DeviceInstanceType,
    pub(crate) dusi: String,
    pub(crate) model_name: String,
    pub(crate) manufacturer: String,

    /// Extra information of the discovery.
    pub(crate) endpoint_id: EndpointId,
    pub(crate) endpoint_info: EndpointInfo,
    pub(crate) presence_medium: NearbyMedium,
}

impl DiscoveredDeviceInfo {
    pub(crate) fn is_connectable(&self) -> bool {
        self.connection_info.is_some()
    }

    pub(crate) fn add_action(&mut self, action: PresenceAction) {
        self.actions.push(action);
    }
}

/// `FusedDiscoveryEngine` uses multiple steps to filter devices including ranging etc., and use
/// `DeviceRequestState` to track state transition between each step. It is computed by matching
/// the `DiscoveryEngineRequest` with `DiscoveredDeviceInfo`, the description of a discovered device
/// reported from `ScanController`.
/// The state will be updated by various upcoming events: `DiscoveryEngineRequest` update,
/// discovered device, connection and ranging results etc.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub(crate) enum DeviceRequestState {
    /// The device is not requested by the `DiscoveryEngineRequest`,
    /// i.e. not matching its discovery conditions.
    /// Note, we still maintain a "not requested" device in case it will be requested by updated
    /// `DiscoveryEngineRequest` later.
    #[default]
    NotRequested,
    /// The device is requested, and UWB is not required for further filtering.
    RequestedNoUwb,
    /// The device is requested, while UWB is required for further filtering.
    RequestedUwb,
}

impl DeviceRequestState {
    /// Returns a `DeviceRequestState` by matching `discovered_device_info` with the `request`,
    /// conditioned by `support_uwb`.
    pub(crate) fn new(
        request: &DiscoveryEngineRequest,
        discovered_device_info: &DiscoveredDeviceInfo,
        support_uwb: bool,
    ) -> Self {
        if let Some(condition) = request.get_discovery_condition(
            &discovered_device_info.identity,
            &discovered_device_info.actions,
        ) {
            return if request.has_discovery_medium(&discovered_device_info.presence_medium.into())
                && condition.measurement_accuracy == DistanceMeasurementAccuracy::BestAvailable
                && discovered_device_info.is_connectable()
                && support_uwb
            {
                DeviceRequestState::RequestedUwb
            } else {
                DeviceRequestState::RequestedNoUwb
            };
        }
        DeviceRequestState::NotRequested
    }
}

#[derive(Clone, Copy, PartialEq, Hash, Debug)]
pub(crate) enum ConnectionInfo {
    // TODO: more generic structure to represent a GATT connection across platforms.
    Gatt(BluetoothAddr),
    Tcp(SocketAddr), // contain a TCP address and port.
}

impl Default for ConnectionInfo {
    fn default() -> Self {
        Self::Gatt(BluetoothAddr)
    }
}

#[derive(Clone, Copy, PartialEq, Hash, Debug)]
pub(crate) struct BluetoothAddr;

#[derive(Clone, Debug)]
pub(crate) struct DecryptedSharedCredential;

#[derive(Clone, Debug)]
pub(crate) struct DecryptedDiscoveryCredential;

#[derive(Clone, Default, Debug, PartialEq)]
pub(crate) enum DeviceType {
    Unknown,
    #[default]
    Phone,
    Tablet,
    Display,
    Laptop,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ConnectivityInfo;

#[derive(PartialEq, Clone, Default, Debug)]
pub(crate) enum UwbConnectivityCapability {
    Unknown,
    #[default]
    NotSupported,
}

#[derive(PartialEq, Debug)]
pub(crate) enum UwbRangingState {
    /// UWB ranging is not started.
    NotRanging,
    /// UWB is ranging.
    Ranging,
    /// Ranging stopped, but ranging should be restarted once device motion is detected.
    WaitingForDeviceMotion,
}
