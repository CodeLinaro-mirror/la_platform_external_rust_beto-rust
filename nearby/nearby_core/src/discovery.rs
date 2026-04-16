// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//

//! This module defines the core traits and data structures for the discovery process.
//! The `DiscoveryManager` trait provides the main entry point for clients to initiate
//! and manage discovery sessions.

pub(crate) mod engine;
pub(crate) mod engine_v2;
pub(crate) mod fast_init_adv;
pub(crate) mod manager;
pub(crate) mod manager_v2;
pub(crate) mod wakeup;
use crate::api::DeviceInfo;
use crate::medium::{ConnectionInfo, MediumError, Rssi};
use crate::{
    DataElement, DeviceCapability, DiscoveryHandle, DiscoveryProtocol, DiscoveryRequest,
    FormFactor, NearbyDevice, VisibilityScope,
};
use async_trait::async_trait;
use common::data_elements::ServiceId;
use std::collections::{HashMap, HashSet};
use thiserror::Error;
use tokio::sync::{mpsc, watch};

/// A specialized `Result` type for discovery operations.
pub(crate) type Result<T> = std::result::Result<T, DiscoveryError>;

pub(crate) type DeviceUniqueId = identity_codec::types::DeviceUniqueId;

pub(crate) type IdentityHandle = identity_manager::types::IdentityHandle;

/// Manages discovery sessions, allowing clients to register and unregister for device
/// discovery. This is the primary entry point for the discovery feature.
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub(crate) trait DiscoveryManager: Send + Sync {
    /// Creates a new discovery handle for a given `DiscoveryRequest`.
    /// One handle can only actively use each discovery protocol at a time.
    async fn new_handle(&self, request: DiscoveryRequest) -> Result<Box<dyn DiscoveryHandle>>;

    /// Looks up the necessary information to establish a connection to a discovered device.
    /// This is used by the `ConnectionManager` to bridge discovery and connection.
    fn lookup_connection_prerequisites(
        &self,
        device: &NearbyDevice,
    ) -> Option<ConnectionPrerequisites>;
}

/// Manages discovery sessions for the new API (V2).
#[cfg_attr(test, mockall::automock)]
#[async_trait]
/// Trait for the V2 discovery manager.
pub(crate) trait DiscoveryManagerV2: Send + Sync {
    /// Starts a discovery session based on the new public API configuration.
    /// Returns a [`tokio::sync::watch::Receiver`] for the registry of devices found by this session.
    async fn start_discovery(
        &self,
        config: crate::api::DiscoveryConfig,
    ) -> Result<watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceRegistry>>>;

    /// Starts a discovery session based on the service ID.
    async fn stop_discovery(&self, service_id: crate::api::ServiceId);
}

/// Holds both public device info and internal connection details for a discovery session.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) struct DiscoveredDeviceRegistry {
    pub(crate) device: DeviceInfo,
    /// The unique identifier for the discovered device.
    pub(crate) device_unique_id: DeviceUniqueId,
    /// The optional identity handle of the discovery device.
    pub(crate) identity_handle: Option<IdentityHandle>,
    pub(crate) service_specific_info: Option<Vec<u8>>,
}

/// Contains the necessary information for the `ConnectionManager` to initiate a connection
/// to a device found via discovery.
#[derive(Debug, Clone)]
pub(crate) struct ConnectionPrerequisites {
    /// The unique identifier for the discovered device.
    pub(crate) device_unique_id: DeviceUniqueId,
    /// The discovery protocol through which the device was found.
    pub(crate) protocol: DiscoveryProtocol,
    /// The optional identity handle of the discovery device.
    pub(crate) identity_handle: Option<IdentityHandle>,
}

/// An abstraction for the underlying discovery technology (e.g., BLE scanner).
/// It performs the actual device scanning and reports discovered devices.
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub(super) trait DiscoveryEngine: Send + Sync {
    /// Sets the aggregated scan priority. The engine uses this to determine how
    /// aggressively to scan (e.g., power consumption vs. latency).
    async fn set_priority(&self, priority: DiscoveryEnginePriority) -> Result<()>;

    /// Returns a `watch::Receiver` that provides the current list of discovered devices.
    /// Clients can subscribe to this to receive updates as devices are found or lost.
    fn discovered_device_info_list(
        &self,
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>>;

    /// Retrieves the RSSI (Received Signal Strength Indication) for a specific device.
    fn rssi_for_device(&self, device_unique_id: &DeviceUniqueId) -> Option<mpsc::Receiver<Rssi>>;
}

/// Defines the priority levels for the `DiscoveryEngine`, balancing power and latency.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub enum DiscoveryEnginePriority {
    /// Discovery is turned off.
    Off,
    /// Passive scanning, lowest power consumption.
    Passive,
    /// A balance between power and discovery latency.
    Ambient,
    /// Active scanning, highest power consumption for lowest latency.
    Active,
}

/// Defines the priority levels for the `DiscoveryEngineV2`.
#[allow(dead_code)]
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub enum DiscoveryEnginePriorityV2 {
    /// Discovery is turned off.
    Off,
    /// Passive scanning, lowest power consumption.
    Passive,
    /// Active scanning, highest power consumption for lowest latency.
    Active,
}

/// An abstraction for the underlying discovery technology for the new API (V2).
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub(super) trait DiscoveryEngineV2: Send + Sync {
    /// Sets the aggregated scan priority.
    async fn set_priority(&self, priority: DiscoveryEnginePriorityV2) -> Result<()>;

    /// Returns a `watch::Receiver` providing the latest set of discovered devices.
    fn discovered_device_info_list(
        &self,
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfoV2>>;
}

/// A container for all information discovered about a remote device.
#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct DiscoveredDeviceInfo {
    /// Properties related to the device's presence, if available.
    pub(super) device_properties: Option<DeviceProperties>,

    /// Information needed to establish a connection to the device.
    pub(super) connection_info_list: Vec<ConnectionInfo>,
}

/// Used to store service id and its associated data elements, and capabilities.
pub(crate) type ServiceIdDeCapabilitiesMapping =
    HashMap<ServiceId, (Vec<DataElement>, Option<HashSet<DeviceCapability>>)>;

/// Properties of a device discovered via the Presence protocol.
#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct DeviceProperties {
    /// The name of the device.
    pub(super) device_name: String,
    /// Whether the device name was truncated in the advertisement.
    pub(super) is_device_name_truncated: bool,
    /// An optional URL for the device's image.
    pub(super) device_image_url: Option<String>,
    /// The type of the device (e.g., phone, tablet).
    pub(super) form_factor: FormFactor,
    /// Identity handles for different visibility scopes.
    pub(super) identity_handle_map: HashMap<VisibilityScope, Option<IdentityHandle>>,
    /// A mapping from presence service ids to their associated data elements and optional capabilities.
    pub(super) service_id_de_capability_mapping: ServiceIdDeCapabilitiesMapping,
}

/// A container for all information discovered about a remote device.
#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct DiscoveredDeviceInfoV2 {
    /// Properties related to the device's presence, if available.
    pub(super) device_properties: Option<DevicePropertiesV2>,

    /// Information needed to establish a connection to the device.
    pub(super) connection_info_list: Vec<ConnectionInfo>,
}

/// Properties of a device discovered via the Presence protocol.
#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct DevicePropertiesV2 {
    /// The name of the device.
    pub(super) device_name: String,
    /// Whether the device name was truncated in the advertisement.
    pub(super) is_device_name_truncated: bool,
    /// An optional URL for the device's image.
    pub(super) device_image_url: Option<String>,
    /// The form factor of the device (e.g., phone, tablet).
    pub(super) form_factor: FormFactor,
    /// Identity handles for different visibility scopes.
    pub(super) identity_handle_map: HashMap<crate::api::VisibilityScope, Option<IdentityHandle>>,
    /// A mapping from presence service ids to their associated service specific info.
    pub(super) service_id_specific_info_mapping: HashMap<crate::api::ServiceId, Option<Vec<u8>>>,
}

/// Errors that can occur during the discovery process.
#[allow(unused)]
#[derive(Debug, Error)]
pub(crate) enum DiscoveryError {
    /// An attempt was made to start discovery with a protocol that is already in use.
    #[error("Another client is actively discovering with the same protocol: {protocol:?}")]
    ExistingProtocol { protocol: DiscoveryProtocol },
    /// An attempt was made to start discovery with a service ID that is already in use.
    #[error("Another client is actively discovering with the same service ID: {service_id:?}")]
    ExistingServiceId { service_id: crate::api::ServiceId },
    /// The underlying medium (e.g., BLE) failed to process a scan request.
    #[error("Failed to update the medium scan request: {0:?}")]
    MediumRequestFailure(#[source] MediumError),
}

#[allow(unused_results)]
#[allow(clippy::unwrap_used, clippy::panic)]
#[cfg(test)]
mod tests;
