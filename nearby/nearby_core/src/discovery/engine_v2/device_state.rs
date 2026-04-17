// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Manages the state of discovered devices for Discovery V2.
//!
//! This module is responsible for tracking discovered Nearby Presence V2 advertisements, merging them
//! into a unified view of each device, and managing their lifecycle. It handles advertisement
//! decoding, "instant on-lost" logic, and credential rotation.

use crate::discovery::{DevicePropertiesV2, DeviceUniqueId, DiscoveredDeviceInfoV2};
use crate::medium::{ConnectionInfo, ScanId, ScanMedium, ScanResult, ScannedConnectionInfo};

use identity_codec::api_v2::{CodecV2, ConnectivityConfig, DecodingResult};
use log::info;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::watch;

/// Tracks and aggregates advertisements from multiple sources into a unified, observable state
/// of discovered devices.
#[allow(dead_code)]
pub(super) struct DeviceStateTrackerV2 {
    /// Broadcasts the current map of `DiscoveredDeviceInfoV2` to all subscribers.
    device_state: watch::Sender<HashMap<DeviceUniqueId, DiscoveredDeviceInfoV2>>,
    /// Stores the currently active advertisements, keyed by their `ScanId`.
    /// The value is a tuple containing the device's unique ID, the raw scan result,
    /// and the decoded result.
    discovered_adv: HashMap<ScanId, (DeviceUniqueId, ScanResult, DecodingResult)>,
    /// All undecoded adv stores here. It needs to be stored in a Vec so that when discovery
    /// credential refreshes, we can re-decode them in received order.
    undecoded: Vec<(ScanId, ScanResult)>,
    /// The codec used to decode adv with identity-related operations.
    identity_codec: Arc<dyn CodecV2>,
}

pub(crate) enum DiscoveredEvent {
    Wakeup { service_id: crate::api::ServiceId, visibility_scope: crate::api::VisibilityScope },
}

impl DeviceStateTrackerV2 {
    /// Creates a new, empty `DeviceStateTrackerV2`.
    pub(super) fn new(identity_codec: Arc<dyn CodecV2>) -> Self {
        Self {
            device_state: watch::channel(HashMap::new()).0,
            discovered_adv: Default::default(),
            undecoded: vec![],
            identity_codec,
        }
    }

    /// Subscribes to changes in the discovered devices map.
    pub(super) fn subscribe(
        &self,
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfoV2>> {
        self.device_state.subscribe()
    }

    /// Processes a newly discovered advertisement.
    pub(crate) fn device_info_discovered(
        &mut self,
        scan_id: ScanId,
        scan_result: ScanResult,
    ) -> Option<DiscoveredEvent> {
        match self.identity_codec.decode(&scan_result.advertising_content) {
            Ok(DecodingResult::Wakeup { service_id, visibility_scope }) => {
                return Some(DiscoveredEvent::Wakeup { service_id, visibility_scope });
            }
            Ok(decoded_result @ DecodingResult::Decoded { .. }) => {
                self.update_decoded_result_map(scan_id, scan_result, decoded_result);
                self.rebuild_device_info_map();
            }
            Ok(DecodingResult::OnLost { device_unique_id, lost_visibilities }) => {
                let on_lost_identifier = UniqueAdvIdentifier {
                    id: device_unique_id,
                    medium: scan_result.medium,
                    visibility_scopes: lost_visibilities,
                };
                let before_count = self.discovered_adv.len();
                self.apply_instant_on_lost(&on_lost_identifier);
                if self.discovered_adv.len() < before_count {
                    self.rebuild_device_info_map();
                }
            }
            Ok(DecodingResult::NotDecoded) | Err(_) => {
                // Store undecoded
                self.undecoded.retain(|(old_scan_id, _)| *old_scan_id != scan_id);
                self.undecoded.push((scan_id, scan_result));
            }
        }
        None
    }

    /// Processes a lost advertisement.
    pub(crate) fn device_info_lost(&mut self, scan_id: ScanId) {
        if self.discovered_adv.remove(&scan_id).is_some() {
            self.rebuild_device_info_map();
        } else {
            self.undecoded.retain(|(old_scan_id, _)| *old_scan_id != scan_id);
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

    fn apply_instant_on_lost(&mut self, identifier: &UniqueAdvIdentifier) {
        self.discovered_adv.retain(|_, (_, old_scan_result, old_decoded_result)| {
            if let Some(old_identifier) =
                Self::unique_adv_identifier(old_scan_result, old_decoded_result)
            {
                !identifier.is_the_same(&old_identifier)
            } else {
                true
            }
        });
    }

    fn update_decoded_result_map(
        &mut self,
        scan_id: ScanId,
        new_scan_result: ScanResult,
        new_decoded_result: DecodingResult,
    ) {
        let new_identifier = Self::unique_adv_identifier(&new_scan_result, &new_decoded_result);
        if let Some(new_identifier) = new_identifier {
            // Instant on-lost logic
            self.apply_instant_on_lost(&new_identifier);
            let _ = self
                .discovered_adv
                .insert(scan_id, (new_identifier.id, new_scan_result, new_decoded_result));
        } else {
            self.undecoded.retain(|(old_scan_id, _)| *old_scan_id != scan_id);
            self.undecoded.push((scan_id, new_scan_result));
        }
    }

    fn decode_undecoded_after_credential_refresh(&mut self) -> bool {
        let mut new_adv_decoded = false;

        // Re-evaluate previously decoded ones that had undecrypted sections
        for (device_unique_id, scan_result, decoded_result) in self.discovered_adv.values_mut() {
            let should_retry = match decoded_result {
                DecodingResult::Decoded { has_undecrypted_sections, .. } => {
                    *has_undecrypted_sections
                }
                _ => false,
            };
            if should_retry {
                if let Ok(new_decoded_result) =
                    self.identity_codec.decode(&scan_result.advertising_content)
                {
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

        let mut still_undecoded = Vec::new();
        let undecoded = std::mem::take(&mut self.undecoded);
        for (scan_id, old_scan_result) in undecoded {
            if let Ok(decoded_result) =
                self.identity_codec.decode(&old_scan_result.advertising_content)
            {
                match decoded_result {
                    DecodingResult::Decoded { .. } => {
                        if let Some(identifier) =
                            Self::unique_adv_identifier(&old_scan_result, &decoded_result)
                        {
                            new_adv_decoded = true;
                            let _ = self
                                .discovered_adv
                                .insert(scan_id, (identifier.id, old_scan_result, decoded_result));
                            continue; // remove from undecoded by not adding to still_undecoded
                        }
                    }
                    DecodingResult::OnLost { device_unique_id, lost_visibilities } => {
                        let on_lost_identifier = UniqueAdvIdentifier {
                            id: device_unique_id,
                            medium: old_scan_result.medium,
                            visibility_scopes: lost_visibilities,
                        };
                        self.apply_instant_on_lost(&on_lost_identifier);
                        new_adv_decoded = true;
                        continue; // remove from undecoded by not adding to still_undecoded
                    }
                    // For Wakeup, they are broadcasted as public, should not be in the undecoded list.
                    // For NotDecoded, we just keep them in the undecoded list.
                    _ => {}
                }
            }
            still_undecoded.push((scan_id, old_scan_result)); // keep in undecoded
        }
        self.undecoded = still_undecoded;

        new_adv_decoded
    }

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

    fn merge_by_unique_id(
        &self,
        device_unique_id: &DeviceUniqueId,
    ) -> Option<DiscoveredDeviceInfoV2> {
        let mut device_properties_list = vec![];
        let mut connection_info_list = vec![];

        for (id, scan_result, decoded_result) in self.discovered_adv.values() {
            if id != device_unique_id {
                continue;
            }
            if let DecodingResult::Decoded {
                decoded_device_info,
                connectivity_config,
                service_info,
                identity_handle,
                visibility_scope,
                ..
            } = decoded_result
            {
                let mut identity_handle_map = HashMap::new();
                let _ = identity_handle_map.insert(*visibility_scope, identity_handle.clone());

                let properties = DevicePropertiesV2 {
                    device_name: decoded_device_info.device_name.raw_device_name().to_string(),
                    is_device_name_truncated: decoded_device_info.device_name.is_truncated(),
                    device_image_url: decoded_device_info.device_image_url.clone(),
                    form_factor: decoded_device_info.form_factor,
                    identity_handle_map,
                    service_id_specific_info_mapping: service_info
                        .iter()
                        .map(|(k, v)| (*k, v.as_ref().map(|info| info.0.clone())))
                        .collect(),
                };
                device_properties_list.push(properties);
                connection_info_list
                    .extend(Self::connection_info(connectivity_config, scan_result));
            }
        }

        if device_properties_list.is_empty() {
            return None;
        }

        Some(DiscoveredDeviceInfoV2 {
            device_properties: Self::merge_device_properties(device_properties_list),
            connection_info_list,
        })
    }

    /// Merges a list of `DevicePropertiesV2` from multiple advertisements into a single, unified one.
    ///
    /// The merging logic prioritizes properties from identity-based (non-public) advertisements,
    /// as they are assumed to be more complete. It then aggregates all identity handles and
    /// specific service info mappings from all advertisements.
    fn merge_device_properties(
        device_properties_list: Vec<DevicePropertiesV2>,
    ) -> Option<DevicePropertiesV2> {
        if device_properties_list.is_empty() {
            return None;
        }

        // First, find any properties from an identity-based advertisement, as it should contain
        // the most complete information (e.g., full device name).
        let mut base_properties = device_properties_list
            .iter()
            .find(|properties| {
                properties.identity_handle_map.keys().any(|visibility| {
                    *visibility != unified_protocol_common::VisibilityScope::Everyone
                })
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
        let mut service_id_specific_info_mapping: HashMap<crate::api::ServiceId, Option<Vec<u8>>> =
            HashMap::new();
        let mut identity_handle_map = HashMap::new();
        for properties in &device_properties_list {
            identity_handle_map.extend(properties.identity_handle_map.clone());
            for (service_id, specific_info) in &properties.service_id_specific_info_mapping {
                match service_id_specific_info_mapping.entry(*service_id) {
                    Entry::Occupied(mut existing_entry) => {
                        // For service ID<16 and in BLE legacy format, it won't  contain the SSI.
                        // Always set the SSI when available.
                        if existing_entry.get().is_none() && specific_info.is_some() {
                            let _ = existing_entry.insert(specific_info.clone());
                        }
                    }
                    Entry::Vacant(vacant_entry) => {
                        let _ = vacant_entry.insert(specific_info.clone());
                    }
                }
            }
        }

        base_properties.service_id_specific_info_mapping = service_id_specific_info_mapping;
        base_properties.identity_handle_map = identity_handle_map;
        Some(base_properties)
    }

    /// Extracts `ConnectionInfo` from a decoded advertisement and its raw scan result.
    fn connection_info(
        connectivity_config: &ConnectivityConfig,
        scan_result: &ScanResult,
    ) -> Vec<ConnectionInfo> {
        let mut connection_info_list = vec![];
        if let Some(scanned_connection_info) = &scan_result.scanned_connection_info {
            match scanned_connection_info {
                ScannedConnectionInfo::Ble { identifier } => {
                    if let Some(psm) = connectivity_config.l2cap_coc_psm {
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

    fn unique_adv_identifier(
        scan_result: &ScanResult,
        decoded_result: &DecodingResult,
    ) -> Option<UniqueAdvIdentifier> {
        match decoded_result {
            DecodingResult::Decoded { device_unique_id, visibility_scope, .. } => {
                Some(UniqueAdvIdentifier {
                    id: device_unique_id.clone(),
                    medium: scan_result.medium,
                    visibility_scopes: HashSet::from([*visibility_scope]),
                })
            }
            _ => None,
        }
    }

    fn is_adv_still_valid(decoded_result: &DecodingResult, identity_codec: &dyn CodecV2) -> bool {
        match decoded_result {
            DecodingResult::Decoded { identity_handle: Some(handle), .. } => {
                identity_codec.is_decoded_device_valid(handle.clone())
            }
            _ => true,
        }
    }
}

#[derive(Debug, Eq, PartialEq, Clone)]
struct UniqueAdvIdentifier {
    id: DeviceUniqueId,
    medium: ScanMedium,
    visibility_scopes: HashSet<unified_protocol_common::VisibilityScope>,
}

impl UniqueAdvIdentifier {
    /// Checks if this identifier conflicts with another one, indicating that the other
    /// advertisement should be considered lost.
    fn is_the_same(&self, other: &Self) -> bool {
        self.id == other.id
            && self.medium == other.medium
            && !self.visibility_scopes.is_disjoint(&other.visibility_scopes)
    }
}
