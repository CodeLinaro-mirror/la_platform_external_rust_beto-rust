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
//

//! Manages the "Instant On-Lost" feature for broadcast advertisements.
//!
//! When a device stops broadcasting a particular advertisement (for example, because the user
//! navigates away from a feature), other nearby devices that are discovering won't be notified
//! immediately. They typically have to wait for a timeout period (e.g., 10 seconds) to consider
//! the broadcasting device "lost".
//!
//! The "Instant On-Lost" feature addresses this by broadcasting a special, empty "ghost"
//! advertisement for a short duration (e.g., 3 seconds) in place of the one that was just
//! stopped. Discovering devices that see this ghost advertisement know immediately that the
//! original advertisement is no longer valid and can react much more quickly, improving the user
//! experience.
//!
//! This module provides the `InstantOnLostManager` to track active and on-lost advertisements
//! and generate the correct encoding requests for the `StateManager`.

use crate::broadcast::engine::scheme_encoder::EncodingScheme;
use crate::medium::BroadcastMedium;
use crate::VisibilityLevel;
use identity_codec::types::{AdvertisementFormat, EncodingRequest};
use identity_common::definitions::VisibilityScope;
use std::collections::{HashMap, HashSet};
use std::mem;

/// Manages the state and logic for the "Instant On-Lost" feature.
///
/// This struct keeps track of which broadcast advertisement sections are currently active and
/// which have recently become "lost". When a section is lost, it's kept in a temporary state to
/// generate the ghost advertisement.
#[derive(Debug, Eq, PartialEq, Clone, Default)]
pub(super) struct InstantOnLostManager {
    /// The set of advertisement sections that are currently active and should be advertised
    /// normally.
    active_sections: HashSet<AdvertisementSection>,
    /// A map of advertisement sections that are being kept alive temporarily after being "lost".
    /// The value is a sequence number used to associate the on-lost advertisement with a specific
    /// "lost" event, allowing for its eventual cleanup via a timer.
    instant_on_lost_sections: HashMap<AdvertisementSection, u64>,
    /// A sequence number to uniquely identify each "instant on-lost" timer instance. This is
    /// incremented each time a new set of on-lost advertisements is generated.
    instant_on_lost_seq_num: u64,
}

impl InstantOnLostManager {
    /// Stops all instant on-lost advertisements associated with a given sequence number.
    ///
    /// This is typically called by a timer that was started when the on-lost advertisement
    /// was created.
    ///
    /// Returns `true` if any on-lost advertisements were stopped.
    pub(super) fn stop_instant_on_lost_adv(&mut self, seq_num: u64) -> bool {
        let adv_stopped = self.instant_on_lost_sections.values().any(|&v| v == seq_num);
        self.instant_on_lost_sections.retain(|_, v| *v != seq_num);
        adv_stopped
    }

    /// Calculates the final set of encoding requests, including any "instant on-lost" ghost
    /// advertisements.
    ///
    /// This method compares the new desired state (`encoding_scheme` and `mediums`) with the
    /// previously active state.
    ///
    /// 1.  It determines which `AdvertisementSection`s are no longer active ("lost").
    /// 2.  These lost sections are added to `instant_on_lost_sections` with a new sequence number.
    /// 3.  It generates `EncodingRequest`s for both the currently active and the on-lost sections.
    ///
    /// Returns a tuple containing:
    /// - An `Option<u64>` with the new sequence number if any advertisements were newly lost.
    ///   This sequence number should be used to start a timer to eventually stop the on-lost
    ///   advertisement.
    /// - A map from each `BroadcastMedium` to the list of `EncodingRequest`s to be broadcast.
    pub(super) fn encoding_requests_with_instant_on_lost(
        &mut self,
        encoding_scheme: &EncodingScheme,
        mediums: &HashSet<BroadcastMedium>,
    ) -> (Option<u64>, HashMap<BroadcastMedium, Vec<EncodingRequest>>) {
        let updated_active_sections =
            self.calculate_updated_active_sections(mediums, encoding_scheme);

        // If a section that was "on-lost" is now active again, remove it from the on-lost map.
        self.instant_on_lost_sections
            .retain(|section, _| !updated_active_sections.contains(section));

        let prev_broadcast_sections =
            mem::replace(&mut self.active_sections, updated_active_sections);

        // Any section that was in the previous set but not the new one is now "lost".
        let lost_sections: HashSet<_> = prev_broadcast_sections
            .into_iter()
            .filter(|section| !self.active_sections.contains(section))
            .collect();

        // If we have any newly lost sections, assign them a new sequence number.
        let seq_num = if !lost_sections.is_empty() {
            let seq_num = self.instant_on_lost_seq_num;
            self.instant_on_lost_sections.extend(lost_sections.into_iter().map(|s| (s, seq_num)));
            self.instant_on_lost_seq_num += 1;
            Some(seq_num)
        } else {
            None
        };

        // Combine active and on-lost sections to generate the final set of encoding requests.
        let all_mediums: HashSet<_> = self
            .active_sections
            .iter()
            .chain(self.instant_on_lost_sections.keys())
            .map(|v| v.medium)
            .collect();
        (
            seq_num,
            all_mediums
                .iter()
                .map(|&medium| (medium, self.create_encoding_requests(medium, encoding_scheme)))
                .collect(),
        )
    }

    /// Creates the `EncodingRequest`s for a specific medium, including active and on-lost ads.
    fn create_encoding_requests(
        &self,
        medium: BroadcastMedium,
        encoding_scheme: &EncodingScheme,
    ) -> Vec<EncodingRequest> {
        match medium.advertisement_format() {
            AdvertisementFormat::V0 => self.create_v0_requests(medium, encoding_scheme),
            AdvertisementFormat::V1 => self.create_v1_requests(medium, encoding_scheme),
            AdvertisementFormat::DctIos => self.create_ios_requests(medium, encoding_scheme),
        }
    }

    /// Creates V0 (legacy) encoding requests.
    ///
    /// For on-lost, this involves creating a separate `EncodingRequest` with empty data elements
    /// for each lost `AdvertisementSection`.
    fn create_v0_requests(
        &self,
        medium: BroadcastMedium,
        encoding_scheme: &EncodingScheme,
    ) -> Vec<EncodingRequest> {
        let mut requests = vec![];
        // Add active V0 advertisements.
        if let Some(public) = &encoding_scheme.legacy_public {
            requests.push(EncodingRequest::V0 {
                visibility: VisibilityLevel::Public,
                data_elements: public.clone(),
            });
        }
        if let Some((visibility, data_elements)) = &encoding_scheme.legacy_identity_based {
            requests.push(EncodingRequest::V0 {
                visibility: *visibility,
                data_elements: data_elements.clone(),
            });
        }

        // Add on-lost advertisements with empty data elements.
        // Without a service ID DE, the discovery device knows that all services have been stopped.
        for section in self.instant_on_lost_sections.keys() {
            if section.medium == medium {
                requests.push(EncodingRequest::V0 {
                    visibility: section.visibility_scope.level(),
                    data_elements: vec![],
                });
            }
        }
        requests
    }

    /// Creates V1 (extended) encoding requests.
    ///
    /// V1 advertisements can contain multiple sections. On-lost advertisements are added as
    /// new sections (with empty data elements) to the existing `EncodingRequest` if possible,
    /// or as a new `EncodingRequest` if one doesn't already exist for that visibility.
    fn create_v1_requests(
        &self,
        medium: BroadcastMedium,
        encoding_scheme: &EncodingScheme,
    ) -> Vec<EncodingRequest> {
        let mut requests = vec![];
        // Add active V1 public advertisements.
        if let Some(public) = &encoding_scheme.extended_public {
            requests.push(EncodingRequest::V1 {
                data_elements: HashMap::from([(VisibilityScope::Public, public.clone())]),
            });
        }

        // Collect all identity-based advertisements, both active and on-lost.
        let mut data_elements = HashMap::new();
        if !encoding_scheme.extended_identity_based.is_empty() {
            data_elements.extend(encoding_scheme.extended_identity_based.clone());
        }

        // Since V1 supports multi-section advertisements, we merge on-lost sections into the
        // same advertisement payload where possible.
        for section in self.instant_on_lost_sections.keys() {
            if section.medium == medium {
                if section.visibility_scope == VisibilityScope::Public {
                    // Public on-lost needs its own request.
                    requests.push(EncodingRequest::V1 {
                        data_elements: HashMap::from([(VisibilityScope::Public, vec![])]),
                    });
                } else {
                    // Identity-based on-lost can be merged.
                    let _ = data_elements.insert(section.visibility_scope.clone(), vec![]);
                }
            }
        }
        if !data_elements.is_empty() {
            requests.push(EncodingRequest::V1 { data_elements });
        }
        requests
    }

    /// Creates iOS-specific (DctIos) encoding requests.
    fn create_ios_requests(
        &self,
        medium: BroadcastMedium,
        encoding_scheme: &EncodingScheme,
    ) -> Vec<EncodingRequest> {
        let mut requests = vec![];
        if let Some(public) = &encoding_scheme.legacy_public {
            requests.push(EncodingRequest::DctIos { data_elements: public.clone() });
        }
        // Add on-lost advertisement with empty data elements.
        for section in self.instant_on_lost_sections.keys() {
            if section.medium == medium {
                requests.push(EncodingRequest::DctIos { data_elements: vec![] });
            }
        }
        requests
    }

    /// Calculates the set of `AdvertisementSection`s that should be active based on the current
    /// `encoding_scheme` and available `mediums`.
    fn calculate_updated_active_sections(
        &self,
        mediums: &HashSet<BroadcastMedium>,
        encoding_scheme: &EncodingScheme,
    ) -> HashSet<AdvertisementSection> {
        let mut updated_sections = HashSet::new();
        for &medium in mediums {
            match medium.advertisement_format() {
                AdvertisementFormat::V0 => {
                    if encoding_scheme.legacy_public.is_some() {
                        updated_sections.extend([AdvertisementSection {
                            visibility_scope: VisibilityScope::Public,
                            medium,
                        }]);
                    }
                    if let Some((visibility_level, _)) = &encoding_scheme.legacy_identity_based {
                        updated_sections.extend([AdvertisementSection {
                            visibility_scope: VisibilityScope::new(*visibility_level, None),
                            medium,
                        }]);
                    }
                }
                AdvertisementFormat::V1 => {
                    if encoding_scheme.extended_public.is_some() {
                        updated_sections.extend([AdvertisementSection {
                            visibility_scope: VisibilityScope::Public,
                            medium,
                        }]);
                    }
                    updated_sections.extend(encoding_scheme.extended_identity_based.keys().map(
                        |visibility_scope| AdvertisementSection {
                            visibility_scope: visibility_scope.clone(),
                            medium,
                        },
                    ));
                }
                AdvertisementFormat::DctIos => {
                    if encoding_scheme.legacy_public.is_some() {
                        updated_sections.extend([AdvertisementSection {
                            visibility_scope: VisibilityScope::Public,
                            medium,
                        }])
                    }
                }
            }
        }

        updated_sections
    }
}

/// Represents a unique section of a broadcast advertisement, defined by its visibility and the
/// medium it's broadcast on.
///
/// This is the unit of tracking for the `InstantOnLostManager`. When an `AdvertisementSection`
/// that was previously active is no longer requested, it is considered "lost", and a ghost
/// advertisement section is broadcast in its place.
#[derive(Debug, Eq, PartialEq, Clone, Hash)]
struct AdvertisementSection {
    visibility_scope: VisibilityScope,
    medium: BroadcastMedium,
}
