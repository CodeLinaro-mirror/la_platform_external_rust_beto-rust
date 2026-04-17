// Copyright 2024 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Manages the state of discovered devices.
//!
//! This module is responsible for tracking discovered Nearby Presence advertisements, merging them
//! into a unified view of each device, and managing their lifecycle. It handles advertisement
//! decoding, "instant on-lost" logic, and credential rotation.

use crate::discovery::{
    DeviceProperties, DeviceUniqueId, DiscoveredDeviceInfo, ServiceIdDeCapabilitiesMapping,
};
use crate::medium::{ConnectionInfo, ScanId, ScanMedium, ScanResult, ScannedConnectionInfo};
use crate::DataElement;
use common::data_elements::CoreDataElement;

use identity_codec::api::Codec;
use identity_codec::types::{
    AdvertisementFormat, ContentTypeHint, DecodedDeviceInfo, DecodedResult,
};
use identity_common::definitions::VisibilityScope;
use log::info;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::watch;

/// Tracks and aggregates advertisements from multiple sources into a unified, observable state
/// of discovered devices.
///
/// This tracker is the central component for managing discovered device information. It maintains a
/// map of all recently seen advertisements and rebuilds the complete `DiscoveredDeviceInfo` map
/// whenever a change occurs (e.g., an advertisement is discovered, lost, or credentials are
/// refreshed).
pub(super) struct DeviceStateTracker {
    /// Broadcasts the current map of `DiscoveredDeviceInfo` to all subscribers.
    device_state: watch::Sender<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>>,
    /// Stores the currently active advertisements, keyed by their `ScanId`.
    /// The value is a tuple containing the device's unique ID (if resolved), the raw scan result,
    /// and the decoded result.
    discovered_adv: HashMap<ScanId, (DeviceUniqueId, ScanResult, DecodedResult)>,
    /// All undecoded adv stores here. It needs to be stored in a Vec so that when discovery
    /// credential refreshes, we can re-decode them in received order.
    undecoded: Vec<(ScanId, ScanResult)>,
    /// The codec used to decode adv with identity-related operations.
    identity_codec: Arc<dyn Codec>,
}

impl DeviceStateTracker {
    /// Creates a new, empty `DeviceStateTracker`.
    pub(super) fn new(identity_codec: Arc<dyn Codec>) -> Self {
        Self {
            device_state: Default::default(),
            discovered_adv: Default::default(),
            undecoded: vec![],
            identity_codec,
        }
    }

    /// Subscribes to changes in the discovered devices map.
    ///
    /// Returns a `watch::Receiver` that will be notified whenever the map of `DiscoveredDeviceInfo`
    /// is updated.
    pub(super) fn subscribe(
        &self,
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>> {
        self.device_state.subscribe()
    }

    /// Processes a newly discovered advertisement.
    ///
    /// This adds the advertisement to the internal map and triggers a full rebuild of the
    /// device state.
    /// If the decoded result is a control adv, we don't store it but return it to state manager
    /// for further processing.
    pub(crate) fn device_info_discovered(
        &mut self,
        scan_id: ScanId,
        scan_result: ScanResult,
    ) -> Option<Vec<CoreDataElement>> {
        match scan_result.content_type_hint {
            ContentTypeHint::Up => {
                if let Ok(decoded_result) = self.identity_codec.decode_with_visibility(
                    &scan_result.advertising_content,
                    scan_result.content_type_hint,
                ) {
                    if let DecodedResult::Control { data_elements } = decoded_result {
                        // This is a control advertisement (e.g., for Fast Init), not a standard presence
                        // advertisement. We don't track it as a device, but pass the data elements up
                        // to the state manager for special handling.
                        return Some(data_elements);
                    }
                    self.update_decoded_result_map(scan_id, scan_result, decoded_result);
                    self.rebuild_device_info_map();
                }
                None
            }

            _ => None,
        }
    }

    /// Processes a lost advertisement.
    ///
    /// This removes the advertisement from the internal map and triggers a full rebuild of the
    /// device state.
    pub(crate) fn device_info_lost(&mut self, scan_id: ScanId) {
        if self.discovered_adv.remove(&scan_id).is_some() {
            self.rebuild_device_info_map();
        }
    }

    /// Handles a discovery credential refresh event.
    ///
    /// This method iterates through all tracked advertisements and removes any that are no longer
    /// valid with the new credentials. If any advertisements are removed, it triggers a rebuild
    /// of the device state.
    pub(super) fn discovery_credential_refresh(&mut self) {
        let before_refresh_count = self.discovered_adv.len();
        self.discovered_adv.retain(|_, (_, _, decoded_result)| {
            Self::is_adv_still_valid(decoded_result, self.identity_codec.as_ref())
        });
        let new_adv_decoded_successfully = self.decode_undecoded_after_credential_refresh();
        if self.discovered_adv.len() < before_refresh_count || new_adv_decoded_successfully {
            self.rebuild_device_info_map()
        }
    }

    /// Checks if a device with the given `DeviceUniqueId` is currently being tracked.
    pub(super) fn has_device(&self, device_unique_id: &DeviceUniqueId) -> bool {
        self.device_state.borrow().contains_key(device_unique_id)
    }

    /// Retrieves the `DeviceUniqueId` associated with a given `ScanId`.
    pub(super) fn get_device_id(&self, scan_id: ScanId) -> Option<DeviceUniqueId> {
        self.discovered_adv.get(&scan_id).map(|(unique_id, ..)| unique_id.clone())
    }

    /// Updates the internal map of advertisements and implements "instant on-lost" logic.
    ///
    /// When a new advertisement is received, this method first removes any existing advertisements
    /// that are considered "stale" by the new one (based on the `UniqueAdvIdentifier`). This
    /// ensures that if a device changes its advertisement (e.g., switches visibility), the old
    /// advertisement is immediately removed without waiting for a "lost" event from the medium.
    fn update_decoded_result_map(
        &mut self,
        scan_id: ScanId,
        new_scan_result: ScanResult,
        new_decoded_result: DecodedResult,
    ) {
        let new_identifier = Self::unique_adv_identifier(&new_scan_result, &new_decoded_result);
        if let Some(new_identifier) = new_identifier {
            // Implements instant on-lost tracking: we remove expired advertisements,
            // even if the medium manager hasn't reported them as lost yet.
            self.discovered_adv.retain(|_, (_, scan_result, decoded_result)| {
                if let Some(old_identifier) =
                    Self::unique_adv_identifier(scan_result, decoded_result)
                {
                    !new_identifier.is_the_same(&old_identifier)
                } else {
                    true
                }
            });
            let _ = self
                .discovered_adv
                .insert(scan_id, (new_identifier.id, new_scan_result, new_decoded_result));
        } else {
            self.undecoded.retain(|(old_scan_id, _)| *old_scan_id != scan_id);
            self.undecoded.push((scan_id, new_scan_result));
        }
    }

    /// Creates a `UniqueAdvIdentifier` for a given advertisement.
    ///
    /// This identifier is used to determine if two advertisements are from the same device and
    /// should not be active simultaneously.
    fn unique_adv_identifier(
        scan_result: &ScanResult,
        decoded_result: &DecodedResult,
    ) -> Option<UniqueAdvIdentifier> {
        match decoded_result {
            DecodedResult::V0 { device_unique_id, decoded_info } => Some(UniqueAdvIdentifier {
                id: device_unique_id.clone(),
                medium: scan_result.medium,
                advertisement_format: AdvertisementFormat::V0,
                visibility_scopes: HashSet::from([decoded_info.visibility_scope.clone()]),
            }),
            DecodedResult::DctIos { device_unique_id, decoded_info } => Some(UniqueAdvIdentifier {
                id: device_unique_id.clone(),
                medium: scan_result.medium,
                advertisement_format: AdvertisementFormat::DctIos,
                visibility_scopes: HashSet::from([decoded_info.visibility_scope.clone()]),
            }),
            DecodedResult::V1 { device_unique_id, decoded_info_list, .. } => {
                Some(UniqueAdvIdentifier {
                    id: device_unique_id.clone(),
                    medium: scan_result.medium,
                    advertisement_format: AdvertisementFormat::V1,
                    visibility_scopes: decoded_info_list
                        .iter()
                        .map(|info| info.visibility_scope.clone())
                        .collect(),
                })
            }

            _ => None,
        }
    }

    /// Deduplicates device identifiers by mapping public IDs to stable IDs where possible.
    ///
    /// This function iterates through all discovered advertisements. If an advertisement has a
    /// public ID (dedupe hint) that corresponds to a known stable ID, it updates the
    /// advertisement's ID to the stable one. This allows grouping public and private
    /// advertisements from the same device.
    fn dedupe_device_ids(&mut self) {
        let stable_ids: HashSet<_> = self
            .discovered_adv
            .values()
            .filter_map(|(device_unique_id, _, _)| {
                if let DeviceUniqueId::Stable(stable_id) = device_unique_id {
                    Some(*stable_id)
                } else {
                    None
                }
            })
            .collect();
        for adv in self.discovered_adv.values_mut() {
            if let DeviceUniqueId::Public(dedupe_hint) = adv.0 {
                if let Some(matched_stable_id) = stable_ids.iter().find(|stable_id| {
                    self.identity_codec.is_the_same_device(**stable_id, dedupe_hint)
                }) {
                    adv.0 = DeviceUniqueId::Stable(*matched_stable_id);
                }
            }
        }
    }

    fn decode_undecoded_after_credential_refresh(&mut self) -> bool {
        let mut new_adv_decoded = false;
        for (device_unique_id, scan_result, decoded_result) in self.discovered_adv.values_mut() {
            let should_retry = matches!(decoded_result, DecodedResult::V1 { invalid_sections_count, .. } if *invalid_sections_count > 0);
            if should_retry {
                if let Ok(new_decoded_result) = self.identity_codec.decode_with_visibility(
                    &scan_result.advertising_content,
                    scan_result.content_type_hint,
                ) {
                    if *decoded_result != new_decoded_result {
                        if let Some(identifier) =
                            Self::unique_adv_identifier(scan_result, &new_decoded_result)
                        {
                            new_adv_decoded = true;
                            *device_unique_id = identifier.id;
                            *decoded_result = new_decoded_result;
                        }
                    }
                }
            }
        }
        self.undecoded.retain(|(scan_id, old_scan_result)| {
            if let Ok(decoded_result) = self.identity_codec.decode_with_visibility(
                &old_scan_result.advertising_content,
                old_scan_result.content_type_hint,
            ) {
                if let Some(identifier) =
                    Self::unique_adv_identifier(old_scan_result, &decoded_result)
                {
                    new_adv_decoded = true;
                    let _ = self
                        .discovered_adv
                        .insert(*scan_id, (identifier.id, old_scan_result.clone(), decoded_result));
                    // Move all-decoded results out.
                    return false;
                }
            }
            true
        });

        new_adv_decoded
    }

    /// Rebuilds the complete map of `DiscoveredDeviceInfo` from the raw advertisement data.
    ///
    /// This is the core logic of the tracker. It performs the following steps:
    /// 1. Deduplicates device IDs to link public and private advertisements.
    /// 2. Gathers all unique device IDs.
    /// 3. For each unique ID, merges all its associated advertisements into a single
    ///    `DiscoveredDeviceInfo`.
    /// 4. Notifies subscribers if the final map has changed.
    fn rebuild_device_info_map(&mut self) {
        self.dedupe_device_ids();
        let device_unique_ids: HashSet<_> =
            self.discovered_adv.values().map(|adv| adv.0.clone()).collect();
        let device_info_map: HashMap<_, _> = device_unique_ids
            .into_iter()
            .filter_map(|id| self.merge_by_unique_id(&id).map(|device_info| (id, device_info)))
            .collect();
        info!("Updated device info map: {device_info_map:?}");
        if self.device_state.send_if_modified(|old_device_info| {
            if *old_device_info != device_info_map {
                *old_device_info = device_info_map;
                true
            } else {
                false
            }
        }) {
            let device_state: &HashMap<_, _> = &(self.device_state.borrow());
            info!("Device state updated: {device_state:?}");
        }
    }

    /// Merges all advertisements for a given `DeviceUniqueId` into a single `DiscoveredDeviceInfo`.
    fn merge_by_unique_id(
        &self,
        device_unique_id: &DeviceUniqueId,
    ) -> Option<DiscoveredDeviceInfo> {
        let mut device_properties_list = vec![];
        let mut connection_info_list = vec![];

        for (id, scan_result, decoded_result) in self.discovered_adv.values() {
            if id != device_unique_id {
                continue;
            }
            match decoded_result {
                DecodedResult::V0 { decoded_info, .. } => {
                    if let Some(properties) = Self::device_properties(decoded_info) {
                        device_properties_list.push(properties);
                        connection_info_list
                            .extend(Self::connection_info(decoded_info, scan_result));
                    }
                }
                DecodedResult::DctIos { decoded_info, .. } => {
                    if let Some(properties) = Self::device_properties(decoded_info) {
                        device_properties_list.push(properties);
                        connection_info_list
                            .extend(Self::connection_info(decoded_info, scan_result));
                    }
                }
                DecodedResult::V1 { decoded_info_list, .. } => {
                    device_properties_list
                        .extend(decoded_info_list.iter().filter_map(Self::device_properties));
                    connection_info_list.extend(
                        decoded_info_list
                            .iter()
                            .flat_map(|info| Self::connection_info(info, scan_result)),
                    );
                }

                _ => {}
            };
        }

        if device_properties_list.is_empty() {
            return None;
        }

        Some(DiscoveredDeviceInfo {
            device_properties: Self::merge_device_properties(device_properties_list),

            connection_info_list,
        })
    }

    /// Extracts `ConnectionInfo` from a decoded advertisement and its raw scan result.
    fn connection_info(
        decoded_info: &DecodedDeviceInfo,
        scan_result: &ScanResult,
    ) -> Vec<ConnectionInfo> {
        // The only connection-related DE now implemented is PSM.
        let mut psm = decoded_info.data_elements.iter().find_map(|de| {
            if let CoreDataElement::BleL2capCocPsm(psm) = de {
                Some(*psm)
            } else {
                None
            }
        });
        if psm.is_none() {
            psm = decoded_info.data_elements.iter().find_map(|de| {
                if let CoreDataElement::BleConnectionInformation { psm, .. } = de {
                    Some(*psm)
                } else {
                    None
                }
            });
        };
        let mut connection_info_list = vec![];
        if let Some(scanned_connection_info) = &scan_result.scanned_connection_info {
            match scanned_connection_info {
                ScannedConnectionInfo::Ble { identifier } => {
                    if let Some(psm) = psm {
                        connection_info_list
                            .push(ConnectionInfo::BleL2cap { identifier: *identifier, psm });
                    } else {
                        connection_info_list
                            .push(ConnectionInfo::BleGatt { identifier: *identifier });
                    }
                }
                ScannedConnectionInfo::MdnsTcp { ip_addr, port } => {
                    connection_info_list
                        .push(ConnectionInfo::Tcp { ip_addr: *ip_addr, port: *port });
                }
                ScannedConnectionInfo::MdnsUdp { ip_addr, port } => {
                    connection_info_list
                        .push(ConnectionInfo::Udp { ip_addr: *ip_addr, port: *port });
                }
            }
        }
        connection_info_list
    }

    /// Merges a list of `DeviceProperties` from multiple advertisements into a single, unified one.
    ///
    /// The merging logic prioritizes properties from identity-based (non-public) advertisements,
    /// as they are assumed to be more complete. It then aggregates all identity handles and
    /// data elements from all advertisements.
    fn merge_device_properties(
        device_properties_list: Vec<DeviceProperties>,
    ) -> Option<DeviceProperties> {
        if device_properties_list.is_empty() {
            return None;
        }
        // First, find any properties from an identity-based advertisement, as it should contain
        // the most complete information (e.g., full device name).
        let mut base_properties = device_properties_list
            .iter()
            .find(|properties| {
                properties
                    .identity_handle_map
                    .keys()
                    .any(|visibility| *visibility != VisibilityScope::Public)
            })
            .cloned();

        // If no identity-based advertisement is found, fall back to the first extended adv that has the full name.
        if base_properties.is_none() {
            base_properties = device_properties_list
                .iter()
                .find(|properties| !properties.is_device_name_truncated)
                .cloned();
        }
        // Otherwise, pick the first adv.
        if base_properties.is_none() {
            base_properties = device_properties_list.first().cloned();
        }

        let mut base_properties = base_properties?;

        // Now, merge the information from all advertisements.
        let mut service_id_de_capability_mapping: ServiceIdDeCapabilitiesMapping = HashMap::new();
        let mut identity_handle_map = HashMap::new();
        for properties in &device_properties_list {
            identity_handle_map.extend(properties.identity_handle_map.clone());
            for (service_id, (data_elements, capabilities)) in
                &properties.service_id_de_capability_mapping
            {
                let (existing_data_elements, existing_capabilities) =
                    service_id_de_capability_mapping.entry(*service_id).or_default();

                // Merge Data Elements by service_id, avoiding duplicates.
                for data_element in data_elements {
                    if !existing_data_elements.contains(data_element) {
                        existing_data_elements.push(data_element.clone());
                    }
                }

                // The capabilities DE should be the same across all advertisements for a given
                // service_id, so we can just take the last one seen.
                if capabilities.is_some() {
                    *existing_capabilities = capabilities.clone();
                }
            }
        }

        base_properties.service_id_de_capability_mapping = service_id_de_capability_mapping;
        base_properties.identity_handle_map = identity_handle_map;
        Some(base_properties)
    }

    /// Converts a `DecodedDeviceInfo` from the `identity_codec` into the internal
    /// `DeviceProperties` representation.
    fn device_properties(decoded_info: &DecodedDeviceInfo) -> Option<DeviceProperties> {
        let service_ids = decoded_info
            .data_elements
            .iter()
            .find_map(|de| {
                if let CoreDataElement::ServiceIds(service_ids) = de {
                    Some(service_ids.clone())
                } else {
                    None
                }
            })
            .unwrap_or(vec![]);
        // An advertisement with no services is considered an "instant on-lost" message and should
        // not result in a discovered device.
        if service_ids.is_empty() {
            return None;
        }

        let data_elements: Vec<DataElement> =
            decoded_info.data_elements.iter().filter_map(|de| de.try_into().ok()).collect();
        let capabilities = decoded_info.data_elements.iter().find_map(|de| {
            if let CoreDataElement::Capabilities(c) = de {
                Some(HashSet::from_iter(c.iter().cloned()))
            } else {
                None
            }
        });

        let service_id_de_capability_mapping = service_ids
            .iter()
            .map(|service_id| (*service_id, (data_elements.clone(), capabilities.clone())))
            .collect();
        let identity_handle_map = HashMap::from([(
            decoded_info.visibility_scope.clone(),
            decoded_info.identity_handle.clone(),
        )]);

        Some(DeviceProperties {
            device_name: decoded_info.device_name.clone(),
            is_device_name_truncated: decoded_info.is_name_truncated,
            device_image_url: decoded_info.device_image_url.clone(),
            form_factor: decoded_info.form_factor,
            identity_handle_map,
            service_id_de_capability_mapping,
        })
    }

    /// Checks if a decoded advertisement is still valid after a credential refresh.
    fn is_adv_still_valid(decoded_result: &DecodedResult, identity_codec: &dyn Codec) -> bool {
        match decoded_result {
            DecodedResult::V0 { decoded_info, .. } => {
                Self::is_decoded_info_still_valid(decoded_info, identity_codec)
            }
            DecodedResult::V1 { decoded_info_list, .. } => {
                decoded_info_list.iter().all(|decoded_info| {
                    Self::is_decoded_info_still_valid(decoded_info, identity_codec)
                })
            }
            // Advertisements that don't use identity credentials are always valid.
            _ => true,
        }
    }

    /// Checks if a single `DecodedDeviceInfo` is still valid by checking its identity handle.
    fn is_decoded_info_still_valid(
        decoded_info: &DecodedDeviceInfo,
        identity_codec: &dyn Codec,
    ) -> bool {
        if let Some(handle) = decoded_info.identity_handle.clone() {
            identity_codec.is_decoded_device_valid(handle)
        } else {
            // Public advertisements have no identity handle and are always valid.
            true
        }
    }
}

/// Defines a unique identifier for an advertisement to support "instant on-lost".
///
/// When a device changes its advertisement (e.g., by switching from public to private visibility),
/// we want to immediately "lose" the old advertisement without waiting for a timeout from the
/// underlying scan medium. This struct creates a key to identify such advertisements.
#[derive(Debug, Eq, PartialEq, Clone)]
struct UniqueAdvIdentifier {
    /// The unique ID of the advertising device.
    id: DeviceUniqueId,
    /// The medium the advertisement was received on.
    medium: ScanMedium,
    /// The format of the advertisement (V0, V1, etc.).
    advertisement_format: AdvertisementFormat,
    /// Visibility Scopes contained in the advertisement.
    visibility_scopes: HashSet<VisibilityScope>,
}

impl UniqueAdvIdentifier {
    /// Checks if this identifier conflicts with another one, indicating that the other
    /// advertisement should be considered lost.
    fn is_the_same(&self, other: &Self) -> bool {
        // An advertisement is considered stale if a new one arrives from the same device, on the
        // same medium, with the same format, and contains at least one common visibility.
        self.id == other.id
            && self.medium == other.medium
            && self.advertisement_format == other.advertisement_format
            && !self.visibility_scopes.is_disjoint(&other.visibility_scopes)
    }
}

impl TryFrom<&CoreDataElement> for DataElement {
    type Error = ();

    /// Converts a `CoreDataElement` into a `DataElement`, filtering out elements that are not
    /// relevant to the public API.
    fn try_from(value: &CoreDataElement) -> Result<Self, Self::Error> {
        match value {
            CoreDataElement::BleTxPower(power) => Ok(DataElement::TxPower(*power)),
            CoreDataElement::GoogleCastId(id) => Ok(DataElement::GoogleCastId(*id)),
            CoreDataElement::ContextSequenceNumber(number) => {
                Ok(DataElement::ContextSequenceNumber(*number))
            }
            // Other CoreDataElement types are internal to the discovery process and not exposed.
            _ => Err(()),
        }
    }
}
