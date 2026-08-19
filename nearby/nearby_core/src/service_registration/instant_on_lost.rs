// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

use crate::api::VisibilityScope;
use crate::medium::BroadcastMedium;
use crate::service_registration::scheme_encoder::EncodingSchemeV2;
use identity_codec::api::SectionEncoding;
use identity_codec::types::AdvertisementFormat;
use std::collections::{HashMap, HashSet};
use std::mem;

#[derive(Debug, Eq, PartialEq, Clone, Copy, Hash)]
struct AdvertisementSectionKey {
    medium: BroadcastMedium,
    visibility_scope: VisibilityScope,
}

pub(super) struct InstantOnLostManagerV2 {
    active_sections: HashSet<AdvertisementSectionKey>,
    on_lost_sections: HashMap<AdvertisementSectionKey, u64>,
    instant_on_lost_seq_num: u64,
}

impl InstantOnLostManagerV2 {
    #[allow(dead_code)]
    pub(super) fn new() -> Self {
        Self {
            active_sections: HashSet::new(),
            on_lost_sections: HashMap::new(),
            instant_on_lost_seq_num: 0,
        }
    }

    #[allow(dead_code)]
    pub(super) fn stop_instant_on_lost_adv(&mut self, seq_num: u64) -> bool {
        let adv_stopped = self.on_lost_sections.values().any(|&v| v == seq_num);
        self.on_lost_sections.retain(|_, v| *v != seq_num);
        adv_stopped
    }

    #[allow(dead_code)]
    pub(super) fn calculate_sections_with_instant_on_lost(
        &mut self,
        encoding_scheme: &EncodingSchemeV2,
        mediums: &HashSet<BroadcastMedium>,
        has_active_temp_creds: bool,
    ) -> (Option<u64>, HashMap<BroadcastMedium, HashMap<VisibilityScope, SectionEncoding>>) {
        let mut updated_active_sections = HashSet::new();

        for &medium in mediums {
            let mut active_visibilities =
                self.get_active_visibilities_for_medium(medium, encoding_scheme);
            if has_active_temp_creds && !active_visibilities.contains(&VisibilityScope::Contacts) {
                active_visibilities.push(VisibilityScope::Contacts);
            }
            for scope in active_visibilities {
                let _ = updated_active_sections
                    .insert(AdvertisementSectionKey { medium, visibility_scope: scope });
            }
        }

        // Reactivate any on-lost section that is now active again
        self.on_lost_sections.retain(|key, _| !updated_active_sections.contains(key));

        let prev_active_sections = mem::replace(&mut self.active_sections, updated_active_sections);

        let lost_sections: Vec<_> = prev_active_sections
            .into_iter()
            .filter(|key| !self.active_sections.contains(key))
            .collect();

        let mut maybe_seq = None;
        if !lost_sections.is_empty() {
            let seq = self.instant_on_lost_seq_num;
            for key in lost_sections {
                let _ = self.on_lost_sections.insert(key, seq);
            }
            maybe_seq = Some(seq);
            self.instant_on_lost_seq_num += 1;
        }

        let mut result = HashMap::new();
        for &medium in mediums {
            let mut medium_sections = HashMap::new();

            // Add active sections from scheme
            match medium.advertisement_format() {
                AdvertisementFormat::V0 | AdvertisementFormat::DctIos => {
                    // For legacy formats, each section must be broadcast as an individual advertisement.
                    // We store them in a single map for now and handle separate encoding later.
                    if let Some(sections) = &encoding_scheme.legacy_identity_based {
                        medium_sections.extend(sections.clone());
                    }
                    if let Some(sections) = &encoding_scheme.legacy_public {
                        medium_sections.extend(sections.clone());
                    }
                }
                AdvertisementFormat::V1 => {
                    if let Some(sections) = &encoding_scheme.extended_public {
                        medium_sections.extend(sections.clone());
                    }
                    medium_sections.extend(encoding_scheme.extended_identity_based.clone());
                }
            }

            // Add OnLost sections for this medium
            for key in self.on_lost_sections.keys() {
                if key.medium == medium {
                    let _ = medium_sections.insert(key.visibility_scope, SectionEncoding::OnLost);
                }
            }

            if !medium_sections.is_empty()
                || (has_active_temp_creds
                    && medium.advertisement_format() == AdvertisementFormat::V1)
            {
                let _ = result.insert(medium, medium_sections);
            }
        }

        (maybe_seq, result)
    }

    fn get_active_visibilities_for_medium(
        &self,
        medium: BroadcastMedium,
        scheme: &EncodingSchemeV2,
    ) -> Vec<VisibilityScope> {
        match medium.advertisement_format() {
            AdvertisementFormat::V0 | AdvertisementFormat::DctIos => {
                if let Some(sections) = &scheme.legacy_identity_based {
                    sections.keys().cloned().collect()
                } else if let Some(sections) = &scheme.legacy_public {
                    sections.keys().cloned().collect()
                } else {
                    vec![]
                }
            }
            AdvertisementFormat::V1 => {
                let mut visibilities = vec![];
                if let Some(sections) = &scheme.extended_public {
                    visibilities.extend(sections.keys().cloned());
                }
                visibilities.extend(scheme.extended_identity_based.keys().cloned());
                visibilities
            }
        }
    }
}
