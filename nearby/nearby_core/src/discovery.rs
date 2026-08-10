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
pub(crate) mod manager;
pub(crate) mod wakeup;
use crate::api::{DeviceInfo, OutOfBandDiscoveryPayload, VisibilityScope};
use crate::medium::{ConnectionInfo, MediumError};
use crate::DeviceType;
use async_trait::async_trait;
use identity_codec::errors::{DecodingWithVisibilityError, EncodingWithVisibilityError};
use std::collections::HashMap;
use std::time::Instant;
use thiserror::Error;
use tokio::sync::watch;

/// A specialized `Result` type for discovery operations.
pub(crate) type Result<T> = std::result::Result<T, DiscoveryError>;

pub(crate) type DeviceUniqueId = identity_codec::types::DeviceUniqueId;

pub(crate) type IdentityHandle = identity_manager::types::IdentityHandle;
pub(crate) type CredentialDomain = identity_manager::types::CredentialDomain;

/// Manages discovery sessions for the new API (V2).
#[cfg_attr(test, mockall::automock)]
#[async_trait]
/// Trait for the discovery manager.
pub(crate) trait DiscoveryManager: Send + Sync {
    /// Starts a discovery session based on the new public API configuration.
    /// Returns a [`tokio::sync::watch::Receiver`] for the registry of devices found by this session.
    async fn start_discovery(
        &self,
        config: crate::api::DiscoveryConfig,
    ) -> Result<watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceRegistry>>>;

    /// Starts a discovery session based on the service ID.
    async fn stop_discovery(&self, service_id: crate::api::ServiceId);

    /// Generates an out-of-band discovery payload for this discovery session.
    async fn get_out_of_band_discovery_payload(
        &self,
        service_id: crate::api::ServiceId,
    ) -> Result<OutOfBandDiscoveryPayload>;

    /// Notifies the discovery session that an out-of-band discovery payload from a target has been received locally.
    async fn on_out_of_band_discovery_payload(
        &self,
        service_id: crate::api::ServiceId,
        data: OutOfBandDiscoveryPayload,
    ) -> Result<()>;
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
    pub(crate) discovery_time: Instant,
    pub(crate) medium: crate::medium::ScanMedium,
}

/// Defines the priority levels for the `DiscoveryEngineV2`.
#[allow(dead_code)]
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub enum DiscoveryEnginePriority {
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
pub(super) trait DiscoveryEngine: Send + Sync {
    /// Sets the aggregated scan priority.
    async fn set_priority(&self, priority: DiscoveryEnginePriority) -> Result<()>;

    /// Returns a `watch::Receiver` providing the latest set of discovered devices.
    fn discovered_device_info_list(
        &self,
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>>;

    /// Detects a specific 7-byte migration session ID advertisement within the given timeout,
    /// returning the BLE identifier if discovered.
    #[allow(dead_code)]
    async fn detect_session_id(
        &self,
        session_id: [u8; 7],
        timeout: std::time::Duration,
    ) -> Result<Option<crate::medium::BleIdentifier>>;
}

/// A container for all information discovered about a remote device.
#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct DiscoveredDeviceInfo {
    /// Properties related to the device's presence, if available.
    pub(super) device_properties: Option<DeviceProperties>,

    /// Information needed to establish a connection to the device.
    pub(super) connection_info_list: Vec<ConnectionInfo>,
    pub(super) discovery_time: Instant,
    pub(super) discovery_medium: crate::medium::ScanMedium,
}

/// Scope of a discovered device credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum DiscoveryCredentialScope {
    Identity(VisibilityScope),
    Temporary,
}

impl DiscoveryCredentialScope {
    pub(super) fn to_visibility_scope(self) -> VisibilityScope {
        match self {
            DiscoveryCredentialScope::Identity(scope) => scope,
            DiscoveryCredentialScope::Temporary => VisibilityScope::Contacts,
        }
    }
}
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
    pub(super) device_type: DeviceType,
    /// Identity handles for different visibility scopes.
    pub(super) identity_handle_map: HashMap<DiscoveryCredentialScope, Option<IdentityHandle>>,
    /// A mapping from presence service ids to their associated service specific info.
    pub(super) service_id_specific_info_mapping: HashMap<crate::api::ServiceId, Option<Vec<u8>>>,
}

/// Errors that can occur during the discovery process.
#[allow(unused)]
#[derive(Debug, Error)]
pub(crate) enum DiscoveryError {
    /// An attempt was made to start discovery with a service ID that is already in use.
    #[error("Another client is actively discovering with the same service ID: {service_id:?}")]
    ExistingServiceId { service_id: crate::api::ServiceId },
    /// The underlying medium (e.g., BLE) failed to process a scan request.
    #[error("Failed to update the medium scan request: {0:?}")]
    MediumRequestFailure(#[source] MediumError),
    /// An error occurred during Out-Of-Band payload encoding or decoding.
    #[error("Failed to create Out-Of-Band payload: {0}")]
    IdentityCodec(#[from] EncodingWithVisibilityError),
    /// An error occurred during Out-Of-Band payload decoding.
    #[error("Failed to decode Out-Of-Band payload: {0}")]
    DecodingIdentityCodec(#[from] DecodingWithVisibilityError),
    /// The OOB payload is not valid UTF-8.
    #[error("OOB payload is not valid UTF-8")]
    InvalidUtf8Payload,
    /// The specified discovery session was not found.
    #[error("Discovery session not found for service: {0:?}")]
    NotFound(crate::api::ServiceId),
}

#[allow(unused_results)]
#[allow(clippy::unwrap_used, clippy::panic)]
#[cfg(test)]
mod tests;
