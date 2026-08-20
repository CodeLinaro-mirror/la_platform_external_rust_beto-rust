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
use crate::service_registration::ServiceInfo;
use identity_codec::api::SectionEncoding;
use std::cmp::min;
use std::collections::HashMap;

pub(super) const LEGACY_SERVICE_ID_LIMIT: u128 = 16384;

/// `SchemeEncoderV2` is responsible for translating service registration requests into
/// structured advertisement sections.
///
/// It organizes information into at most four distinct encoding schemes:
/// legacy public, extended public, legacy identity-based, and extended identity-based.
pub(super) struct SchemeEncoderV2<'a> {
    requests: &'a HashMap<VisibilityScope, Vec<ServiceInfo>>,
    max_visibility: VisibilityScope,
}

impl<'a> SchemeEncoderV2<'a> {
    #[allow(dead_code)]
    pub(crate) fn new(
        requests: &'a HashMap<VisibilityScope, Vec<ServiceInfo>>,
        max_visibility: VisibilityScope,
    ) -> Self {
        Self { requests, max_visibility }
    }

    #[allow(dead_code)]
    pub(super) fn encoding_scheme(&self) -> EncodingSchemeV2 {
        EncodingSchemeV2 {
            legacy_public: self.legacy_public_sections(),
            extended_public: self.extended_public_sections(),
            legacy_identity_based: self.legacy_identity_based_sections(),
            extended_identity_based: self.extended_identity_based_sections(),
        }
    }

    fn legacy_public_sections(&self) -> Option<HashMap<VisibilityScope, SectionEncoding>> {
        if self.max_visibility < VisibilityScope::Everyone {
            return None;
        }
        let services = self.requests.get(&VisibilityScope::Everyone)?;
        let mut service_info_map = HashMap::new();
        for service in services {
            // TODO: This is temporary to unblock ios, and need to migrate to v0.4 using specific format as specified in cl/947349917
            // We trim SSI for legacy public services, limiting to 14-bit IDs (fits in 2 bytes LEB128).
            if service.service_id.as_u128() < LEGACY_SERVICE_ID_LIMIT {
                let _ = service_info_map.insert(service.service_id, None);
            }
        }
        if service_info_map.is_empty() {
            None
        } else {
            let mut sections = HashMap::new();
            let _ = sections
                .insert(VisibilityScope::Everyone, SectionEncoding::Normal { service_info_map });
            Some(sections)
        }
    }

    fn extended_public_sections(&self) -> Option<HashMap<VisibilityScope, SectionEncoding>> {
        if self.max_visibility < VisibilityScope::Everyone {
            return None;
        }
        let services = self.requests.get(&VisibilityScope::Everyone)?;
        let mut service_info_map = HashMap::new();
        for service in services {
            let _ =
                service_info_map.insert(service.service_id, service.service_specific_info.clone());
        }
        if service_info_map.is_empty() {
            None
        } else {
            let mut sections = HashMap::new();
            let _ = sections
                .insert(VisibilityScope::Everyone, SectionEncoding::Normal { service_info_map });
            Some(sections)
        }
    }

    fn legacy_identity_based_sections(&self) -> Option<HashMap<VisibilityScope, SectionEncoding>> {
        // For identity-based legacy advertisements, we only have one section and the visibility
        // is set to the min(cap, max(all requests)).
        let mut service_info_map = HashMap::new();
        let mut requested_max_scope: Option<VisibilityScope> = None;

        for (scope, services) in self.requests {
            if *scope == VisibilityScope::Everyone {
                continue;
            }

            // TODO: This is temporary to unblock ios, and need to migrate to v0.4 using specific format as specified in cl/947349917
            // We trim SSI for legacy identity services, limiting to 14-bit IDs (fits in 2 bytes LEB128).
            let services_in_legacy: Vec<_> = services
                .iter()
                .filter(|s| s.service_id.as_u128() < LEGACY_SERVICE_ID_LIMIT)
                .collect();

            if services_in_legacy.is_empty() {
                continue;
            }

            for service in services_in_legacy {
                let _ = service_info_map.insert(service.service_id, None);
            }

            if let Some(current_max) = requested_max_scope {
                if *scope > current_max {
                    requested_max_scope = Some(*scope);
                }
            } else {
                requested_max_scope = Some(*scope);
            }
        }

        if let Some(max_requested) = requested_max_scope {
            let final_scope =
                min(min(max_requested, self.max_visibility), VisibilityScope::Contacts);

            let mut sections = HashMap::new();
            let _ = sections.insert(final_scope, SectionEncoding::Normal { service_info_map });
            Some(sections)
        } else {
            None
        }
    }

    fn extended_identity_based_sections(&self) -> HashMap<VisibilityScope, SectionEncoding> {
        let mut sections = HashMap::new();
        for (scope, services) in self.requests {
            if *scope == VisibilityScope::Everyone {
                continue;
            }

            let limited_scope = min(*scope, self.max_visibility);
            let final_scope = min(VisibilityScope::Contacts, limited_scope);

            let mut service_info_map = HashMap::new();
            for service in services {
                let _ = service_info_map
                    .insert(service.service_id, service.service_specific_info.clone());
            }

            if !service_info_map.is_empty() {
                match sections
                    .entry(final_scope)
                    .or_insert(SectionEncoding::Normal { service_info_map: HashMap::new() })
                {
                    SectionEncoding::Normal { service_info_map: existing_map } => {
                        existing_map.extend(service_info_map);
                    }
                    _ => unreachable!(),
                }
            }
        }
        sections
    }
}

#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub(super) struct EncodingSchemeV2 {
    pub(super) legacy_public: Option<HashMap<VisibilityScope, SectionEncoding>>,
    pub(super) extended_public: Option<HashMap<VisibilityScope, SectionEncoding>>,
    pub(super) legacy_identity_based: Option<HashMap<VisibilityScope, SectionEncoding>>,
    pub(super) extended_identity_based: HashMap<VisibilityScope, SectionEncoding>,
}
