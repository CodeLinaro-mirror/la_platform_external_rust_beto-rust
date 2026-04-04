// Copyright 2026 Google LLC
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
//

//! V2 API for the identity codec.

use crate::errors::{DecodingWithVisibilityError, EncodingWithVisibilityError};
use crate::types::{AdvertisementServiceData, DeviceUniqueId};
use async_trait::async_trait;
use identity_manager::errors::IdentityManagerError;
use identity_manager::types::{BroadcastSessionId, IdentityHandle, StableDeviceId};
use std::collections::{HashMap, HashSet};
use unified_protocol_common::{DeviceName, FormFactor, ServiceId, VisibilityScope};

/// The maximum value for a service ID to be included in the short format advertisement.
pub const SHORT_FORMAT_SERVICE_ID_LIMIT: u128 = 16;

/// Opaque service-specific data associated with a `ServiceId`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceSpecificInfo(pub Vec<u8>);

/// Connectivity configuration for a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ConnectivityConfig {
    /// L2CAP PSM for the device.
    pub l2cap_coc_psm: Option<u16>,
    /// Whether Wi-Fi Aware is supported.
    pub wifi_aware_supported: bool,
}

impl ConnectivityConfig {
    /// Returns `true` if all fields are empty or disabled.
    pub fn is_none(&self) -> bool {
        self.l2cap_coc_psm.is_none() && !self.wifi_aware_supported
    }
}

/// Encoding information for a section of an advertisement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SectionEncoding {
    /// A standard broadcast section containing active services.
    Normal {
        /// A non-empty map of service IDs to their associated data.
        service_info_map: HashMap<ServiceId, Option<ServiceSpecificInfo>>,
    },
    /// Indicates that all services within the visibility scope have been stopped.
    OnLost,
}

/// Result of decoding an advertisement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodingResult {
    /// Service data was not decoded due to a decryption failure.
    NotDecoded,
    /// Service data was successfully decoded.
    Decoded {
        /// Unique identity of the discovered device.
        device_unique_id: DeviceUniqueId,
        /// The visibility scope used to decrypt the advertisement.
        visibility_scope: VisibilityScope,
        /// Decoded identity and metadata for the device.
        decoded_device_info: DecodedDeviceInfo,
        /// Connectivity configuration of the device.
        connectivity_config: ConnectivityConfig,
        /// Decoded service information.
        service_info: HashMap<ServiceId, Option<ServiceSpecificInfo>>,
        /// Optional token used for secure connection handshakes.
        /// Not present for public advertisements.
        identity_handle: Option<IdentityHandle>,
        /// A set of visibility scopes for which the device is no longer advertising.
        lost_visibilities: HashSet<VisibilityScope>,
        /// Indicates if at least one section could not be decrypted.
        has_undecrypted_sections: bool,
    },
    /// The advertisement only contains "lost" signal sections.
    OnLost {
        /// Unique identity of the device reporting lost.
        device_unique_id: DeviceUniqueId,
        /// The visibility scopes for which the device is no longer advertising.
        lost_visibilities: HashSet<VisibilityScope>,
    },
    /// A wakeup advertisement was decoded.
    Wakeup {
        /// Service ID targeted by the wakeup.
        service_id: ServiceId,
        /// Visibility scope of the wakeup.
        visibility_scope: VisibilityScope,
    },
}

/// Device information of the decoded incoming advertisement.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DecodedDeviceInfo {
    /// Name of the discovered device.
    pub device_name: DeviceName,
    /// Optional URL for the device's image.
    pub device_image_url: Option<String>,
    /// Form factor (e.g., phone, tablet) of the discovered device.
    pub form_factor: FormFactor,
}

/// Trait for V2 identity codec operations.
#[async_trait]
#[cfg_attr(feature = "test-utils", mockall::automock)]
pub trait CodecV2: Send + Sync {
    /// Encodes visibility-scoped sections and connectivity configuration into advertisement data.
    ///
    /// Multiple sections trigger public encoding of connectivity elements to protect privacy.
    /// If `short_format` is true, limits the advertisement to 24 bytes for BLE 4.2 compatibility,
    /// truncating the device name if necessary.
    fn encode(
        &self,
        sections: HashMap<VisibilityScope, SectionEncoding>,
        short_format: bool,
        connectivity_config: ConnectivityConfig,
    ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError>;

    /// Decodes raw advertisement data.
    fn decode(&self, data: &[u8]) -> Result<DecodingResult, DecodingWithVisibilityError>;

    /// Encodes a wakeup advertisement.
    fn encode_wakeup(
        &self,
        visibility_scope: VisibilityScope,
        service_id: ServiceId,
    ) -> Result<Vec<AdvertisementServiceData>, EncodingWithVisibilityError>;

    /// Checks if the discovered device associated with the given identity handle is still valid
    /// after discovery credentials have changed.
    fn is_decoded_device_valid(&self, identity_handle: IdentityHandle) -> bool;

    /// Checks if a broadcast session ID matches the device identity of a stable device ID.
    fn is_the_same_device(
        &self,
        stable_id: StableDeviceId,
        broadcast_session_id: BroadcastSessionId,
    ) -> bool;

    /// Listens for changes in local broadcast credentials.
    async fn broadcast_credentials_changed(
        &self,
    ) -> Result<identity_common::definitions::VisibilityScope, IdentityManagerError>;

    /// Listens for changes in peer discovery credentials.
    async fn discovery_credentials_changed(&self) -> Result<(), IdentityManagerError>;

    /// Rotates the broadcast session ID used in public advertisements.
    fn rotate_broadcast_session_id(&self);

    /// Returns the current session ID used for broadcasting.
    fn local_broadcast_session_id(&self) -> BroadcastSessionId;

    /// Sets the list of active service IDs that the codec should look for during decoding.
    fn set_active_service_ids(&self, active_service_ids: HashSet<ServiceId>);
}
