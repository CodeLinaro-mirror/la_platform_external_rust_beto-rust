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

use crate::fused_discovery_engine::device_state::{DeviceId, DiscoveredDeviceInfo};
use crate::fused_discovery_engine::discovery_engine_request::{
    Medium, PresenceAction, PresenceIdentity,
};
use crate::fused_discovery_engine::endpoint_id::EndpointId;
use crate::fused_discovery_engine::endpoint_info::EndpointInfo;
use crate::fused_discovery_engine::NearbyMedium;
use std::time::Instant;

const MAX_ENDPOINT_INFO_SIZE: usize = 8;
const BLUETOOTH_MAC_ADDR_SIZE: usize = 6;

const CONNECTIVITY_BYTES_SIZE: usize = 6;

/// Discovery result returned from the Engine.
#[derive(Debug)]
pub struct DiscoveryEngineResult {
    /// Represents a Presence device.
    pub presence_device: PresenceDevice,
    pub(crate) presence_identity: PresenceIdentity,
    pub(crate) presence_medium: NearbyMedium,
    pub(crate) ranging_data: Option<RangingData>,
}

impl DiscoveryEngineResult {
    fn new(
        presence_device: PresenceDevice,
        presence_identity: PresenceIdentity,
        presence_medium: NearbyMedium,
        ranging_data: Option<RangingData>,
    ) -> Self {
        Self { presence_device, presence_identity, presence_medium, ranging_data }
    }
}

impl From<(DeviceId, DiscoveredDeviceInfo)> for DiscoveryEngineResult {
    fn from((device_id, discovered_device_info): (DeviceId, DiscoveredDeviceInfo)) -> Self {
        let presence_identity = discovered_device_info.identity.clone();
        let presence_medium = discovered_device_info.presence_medium;
        DiscoveryEngineResult::new(
            (device_id, discovered_device_info).into(),
            presence_identity,
            presence_medium,
            None,
        )
    }
}

/// Represent a discovered device.
#[derive(Debug)]
pub struct PresenceDevice {
    pub(crate) device_id: DeviceId,

    pub(crate) presence_identity: PresenceIdentity,
    /// Actions in the discovered device.
    pub actions: Vec<PresenceAction>,

    /// description of the discovered device.
    pub device_name: String,
    pub(crate) device_type: i32,
    pub(crate) device_image_url: String,
    pub(crate) instance_type: DeviceInstanceType,
    pub(crate) dusi: String,
    pub(crate) device_model_name: String,
    pub(crate) device_manufacturer: String,

    /// information used to connection after discovery.
    /// identifies the session in the remote device.
    pub endpoint_id: EndpointId,
    /// Information to connect to the discovered device.
    pub endpoint_info: EndpointInfo,
    pub(crate) bluetooth_mac_addr: Option<[u8; BLUETOOTH_MAC_ADDR_SIZE]>,
    pub(crate) connectivity_bytes: Option<[u8; CONNECTIVITY_BYTES_SIZE]>,

    /// Other data elements used by applications.
    pub(crate) data_element_collection: Option<DataElementCollection>,

    /// Extra information of the discovery.
    pub(crate) discovery_time: Instant,
    pub(crate) discovery_medium: Medium,
}

impl From<(DeviceId, DiscoveredDeviceInfo)> for PresenceDevice {
    fn from(value: (DeviceId, DiscoveredDeviceInfo)) -> Self {
        let (device_id, device_info) = value;
        Self {
            device_id,
            device_name: device_info.device_name,
            device_type: device_info.device_type as i32,
            device_image_url: String::from(""),
            discovery_time: Instant::now(),
            endpoint_id: device_info.endpoint_id,
            endpoint_info: device_info.endpoint_info,
            bluetooth_mac_addr: None,
            actions: device_info.actions,
            presence_identity: device_info.identity,
            connectivity_bytes: None,
            data_element_collection: None,
            discovery_medium: device_info.presence_medium.into(),
            instance_type: device_info.device_instance_type,
            dusi: device_info.dusi,
            device_model_name: device_info.model_name,
            device_manufacturer: device_info.manufacturer,
        }
    }
}

#[derive(Debug)]
pub(crate) struct DataElementCollection;

#[derive(Debug)]
pub(crate) struct RangingData;

#[derive(Default, Clone, Debug, PartialEq)]
pub(crate) enum DeviceInstanceType {
    Unknown,
    // The metadata is associated with the main instance.
    // (Usually first-registered personal profile.)
    #[default]
    Main,
    // The metadata is associated with a secondary instance,
    // such as a working profile.
    Secondary,
}
