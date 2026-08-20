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

//! API for the identity codec.

use crate::errors::{DecodingWithVisibilityError, EncodingWithVisibilityError};
pub use crate::types::{
    AdvertisementServiceData, DeviceUniqueId, SectionEncoding, ServiceSpecificInfo,
};
use async_trait::async_trait;
use identity_manager::errors::IdentityManagerError;
pub use identity_manager::types::CredentialScope;
pub use identity_manager::types::TempDeviceId;
use identity_manager::types::{
    BackgroundVisibilityChangedReceiver, BroadcastSessionId, DiscoveryCredentialsChangesReceiver,
    IdentityHandle, StableDeviceId,
};
use std::collections::{HashMap, HashSet};
use unified_protocol_common::{DeviceName, DeviceType, ServiceId, VisibilityScope};

/// The maximum value for a service ID to be included in the short format advertisement.
pub const SHORT_FORMAT_SERVICE_ID_LIMIT: u128 = 16;

/// The duration of a time slot for fixed identity hashing, in seconds.
pub const TIME_SLOT_DURATION_SECS: u64 = 900;

/// Returns the closest time slots to the given time in seconds.
pub fn get_closest_time_slots(now_secs: u64) -> Vec<u64> {
    let current_slot = now_secs / TIME_SLOT_DURATION_SECS;
    let remainder = now_secs % TIME_SLOT_DURATION_SECS;

    if current_slot == 0 || remainder >= TIME_SLOT_DURATION_SECS / 2 {
        vec![current_slot, current_slot + 1]
    } else {
        vec![current_slot - 1, current_slot]
    }
}

/// A 3-byte fixed identity hash used for deterministic, privacy-sensitive discovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FixedIdentityHash(pub up_adv::v0::hash::FixedIdentityHash);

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
    /// A 7-byte migration session ID advertisement was decoded.
    MigrationSessionId {
        /// The 7-byte migration session IDs.
        session_ids: Vec<[u8; 7]>,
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
    pub device_type: DeviceType,
}

/// Trait for identity codec operations.
#[async_trait]
#[cfg_attr(feature = "test-utils", mockall::automock)]
pub trait Codec: Send + Sync {
    /// Encodes visibility-scoped sections and connectivity configuration into advertisement data.
    ///
    /// Multiple sections trigger public encoding of connectivity elements to protect privacy.
    /// If `short_format` is true, limits the advertisement to 24 bytes for BLE 4.2 compatibility,
    /// truncating the device name if necessary.
    fn encode(
        &self,
        sections: HashMap<CredentialScope, SectionEncoding>,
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
    async fn broadcast_credentials_changed(&self) -> Result<VisibilityScope, IdentityManagerError>;

    /// Listens for changes in peer discovery credentials.
    fn subscribe_to_discovery_credentials_changes(&self) -> DiscoveryCredentialsChangesReceiver;

    /// Subscribes to background visibility status changes.
    fn subscribe_to_background_visibility_changes(&self) -> BackgroundVisibilityChangedReceiver;

    /// Rotates the broadcast session ID used in public advertisements.
    fn rotate_broadcast_session_id(&self);

    /// Returns the current session ID used for broadcasting.
    fn local_broadcast_session_id(&self) -> BroadcastSessionId;

    /// Sets the list of active service IDs that the codec should look for during decoding.
    fn set_active_service_ids(&self, active_service_ids: HashSet<ServiceId>);

    /// Retrieves fixed identity hashes for the given service IDs and time slots.
    fn get_fixed_identity_hashes(
        &self,
        service_ids: Vec<ServiceId>,
        time_slots: Vec<u64>,
    ) -> Vec<FixedIdentityHash>;

    /// Encodes an OOB payload containing the local ephemeral public key.
    /// Returns a base64url-encoded string and the generated IdentityHandle.
    fn encode_oob_payload(&self) -> Result<(String, IdentityHandle), EncodingWithVisibilityError>;

    /// Decodes a base64url OOB payload, extracts the peer's public key,
    /// and triggers temporary credential derivation. Returns the derived IdentityHandle.
    fn decode_oob_payload(
        &self,
        payload: &str,
    ) -> Result<IdentityHandle, DecodingWithVisibilityError>;

    /// Encodes a 7-byte migration session ID advertisement.
    fn encode_migration_session_id(
        &self,
        session_id: [u8; 7],
    ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError>;
}
