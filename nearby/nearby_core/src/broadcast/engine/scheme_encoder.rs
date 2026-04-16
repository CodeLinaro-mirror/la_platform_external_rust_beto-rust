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

use crate::broadcast::{BroadcastEngineRequest, BroadcastEngineRequestPerIdentity};
use crate::{DataElement, VisibilityLevel, VisibilityScope};
use common::data_elements::{CoreDataElement, ServiceId};
#[cfg(all(not(feature = "apple"), feature = "encrypted_identity"))]
use std::cmp::{max, min};
use std::collections::{HashMap, HashSet};
#[cfg(all(not(feature = "apple"), feature = "encrypted_identity"))]
use std::iter::once;

/// `SchemeEncoder` is responsible for translating a `BroadcastEngineRequest` into a structured
/// `EncodingScheme`.
///
/// This struct analyzes the broadcast request, considering the maximum allowed visibility level,
/// and any extra data elements that need to be
/// included in the advertisements. It then organizes this information into different encoding
/// categories (legacy public, extended public, identity-based) that will be used to construct the
/// final advertisement payloads for different mediums like BLE and mDNS.
pub(super) struct SchemeEncoder<'a> {
    request: &'a BroadcastEngineRequest,
    max_visibility_level: VisibilityLevel,
    extra_data_elements: Vec<CoreDataElement>,
}

impl<'a> SchemeEncoder<'a> {
    pub(super) fn new(
        request: &'a BroadcastEngineRequest,
        max_visibility_level: VisibilityLevel,
        extra_data_elements: Vec<CoreDataElement>,
    ) -> Self {
        Self { request, max_visibility_level, extra_data_elements }
    }

    /// Generates the complete `EncodingScheme` based on the provided request and environment.
    ///
    /// This is the main entry point for the `SchemeEncoder`. It constructs the different parts of
    /// the encoding scheme (e.g., public, identity-based) by calling the respective private
    /// methods. The resulting `EncodingScheme` is then used to generate the actual advertisement
    /// data.
    ///
    /// Note: The "apple" feature flag conditionally compiles the inclusion of different encoding
    /// types, adapting the scheme for different platforms.
    #[cfg(feature = "apple")]
    pub(super) fn encoding_scheme(&self) -> EncodingScheme {
        EncodingScheme {
            legacy_public: self.legacy_public_encoding_request(),
            extended_public: None,
            legacy_identity_based: None,
            extended_identity_based: Default::default(),
        }
    }

    #[cfg(not(feature = "encrypted_identity"))]
    pub(super) fn encoding_scheme(&self) -> EncodingScheme {
        EncodingScheme {
            legacy_public: self.legacy_public_encoding_request(),
            extended_public: self.extended_public_encoding_request(),
            legacy_identity_based: None,
            extended_identity_based: Default::default(),
        }
    }

    #[cfg(all(not(feature = "apple"), feature = "encrypted_identity"))]
    pub(super) fn encoding_scheme(&self) -> EncodingScheme {
        EncodingScheme {
            legacy_public: self.legacy_public_encoding_request(),
            extended_public: self.extended_public_encoding_request(),
            legacy_identity_based: self.legacy_identity_based_encoding_request(),
            extended_identity_based: self.extended_identity_based_encoding_request(),
        }
    }

    /// Extracts and aggregates all legacy (V0), public requests.
    ///
    /// It collects all service ids from requests with the `Public` visibility scope.
    /// If `max_visibility_level` is less than Public, it will only include service ids whose specific
    /// environment is currently active.
    /// Returns a list of `CoreDataElement`s for the advertisement, or `None` if there are no
    /// such service ids.
    fn legacy_public_encoding_request(&self) -> Option<Vec<CoreDataElement>> {
        let mut service_ids = vec![];
        for (visibility_scope, request) in self.request.services.iter() {
            if *visibility_scope != VisibilityScope::Public {
                continue;
            }
            if self.max_visibility_level >= VisibilityLevel::Public {
                service_ids.extend(request.legacy_services().copied());
            };
        }
        if !service_ids.is_empty() {
            let mut data_elements = vec![Self::service_ids(&service_ids)];
            data_elements.extend(
                self.extra_data_elements.iter().filter(|de| de.supports_short_format()).cloned(),
            );
            Some(data_elements)
        } else {
            None
        }
    }

    /// Extracts and aggregates all extended (V1), public requests.
    ///
    /// It collects all service ids and data elements from requests with the `Public` visibility scope.
    /// If `max_visibility_level` is less than Public, it will only include service ids whose specific
    /// environment is currently active.
    #[cfg(not(feature = "apple"))]
    fn extended_public_encoding_request(&self) -> Option<Vec<CoreDataElement>> {
        let mut service_ids = vec![];
        let mut data_elements = HashSet::new();
        for (visibility_scope, request) in self.request.services.iter() {
            if *visibility_scope != VisibilityScope::Public {
                continue;
            }
            if self.max_visibility_level >= VisibilityLevel::Public {
                service_ids.extend(request.services.iter().cloned());
                data_elements.extend(request.data_elements.iter());
            };
        }
        if !service_ids.is_empty() {
            let mut core_data_elements = vec![Self::service_ids(&service_ids)];
            core_data_elements.extend(data_elements.iter().map(|&de| de.into()));
            core_data_elements.extend(self.extra_data_elements.iter().cloned());
            Some(core_data_elements)
        } else {
            None
        }
    }

    /// Extracts and aggregates all legacy (V0), identity-based requests.
    ///
    /// It finds the highest requested `VisibilityLevel` (up to `max_visibility_level`),
    /// collects all associated service ids, and bundles them with extra data elements.
    /// Returns `None` if there are no matching requests.
    #[cfg(all(not(feature = "apple"), feature = "encrypted_identity"))]
    fn legacy_identity_based_encoding_request(
        &self,
    ) -> Option<(VisibilityLevel, Vec<CoreDataElement>)> {
        let mut limited_visibility_level = VisibilityLevel::SelfScope;
        let mut service_ids = vec![];
        for (visibility_scope, request) in self.request.services.iter() {
            let services_in_request: Vec<_> = request.legacy_services().copied().collect();
            if visibility_scope.provider().is_some() || services_in_request.is_empty() {
                // Legacy only supports Google-only identities.
                continue;
            }
            limited_visibility_level = max(limited_visibility_level, visibility_scope.level());
            service_ids.extend(services_in_request);
        }
        limited_visibility_level =
            min(min(self.max_visibility_level, limited_visibility_level), VisibilityLevel::Contact);
        if !service_ids.is_empty() {
            let mut data_elements = vec![Self::service_ids(&service_ids)];
            data_elements.extend(
                self.extra_data_elements.iter().filter(|de| de.supports_short_format()).cloned(),
            );
            Some((limited_visibility_level, data_elements))
        } else {
            None
        }
    }
    /// Extracts and aggregates all extended (V1), identity-based requests.
    ///
    /// It groups service ids by their `VisibilityScope`, taking into account the `max_visibility_level` and
    /// any active environmental conditions. For each scope, it collects all associated service ids and
    /// data elements.
    ///
    /// Returns a map where keys are the `VisibilityScope` and values are the corresponding lists of
    /// `CoreDataElement`s to be included in the advertisement.
    #[cfg(all(not(feature = "apple"), feature = "encrypted_identity"))]
    fn extended_identity_based_encoding_request(
        &self,
    ) -> HashMap<VisibilityScope, Vec<CoreDataElement>> {
        let mut visibility_service_map: HashMap<_, (Vec<ServiceId>, Vec<DataElement>)> =
            HashMap::new();
        for (visibility_scope, request) in self.request.services.iter() {
            let limited_level = min(visibility_scope.level(), self.max_visibility_level);
            for service_id in request.services.iter() {
                let limited_visibility_scope = VisibilityScope::new(
                    min(VisibilityLevel::Contact, limited_level),
                    visibility_scope.provider(),
                );
                let (service_ids, data_elements) = visibility_service_map
                    .entry(limited_visibility_scope)
                    .or_insert(Default::default());
                service_ids.push(*service_id);
                data_elements.extend(request.data_elements.iter().cloned());
            }
        }
        visibility_service_map
            .into_iter()
            .map(|(visibility_scope, (service_ids, data_elements))| {
                (
                    visibility_scope,
                    once(Self::service_ids(&service_ids))
                        .chain(data_elements.iter().map(|de| de.into()))
                        .chain(self.extra_data_elements.iter().cloned())
                        .collect(),
                )
            })
            .collect()
    }

    /// Creates a `CoreDataElement` containing the service IDs for a list of service ids.
    fn service_ids(service_ids: &[ServiceId]) -> CoreDataElement {
        CoreDataElement::ServiceIds(service_ids.to_vec())
    }
}

impl BroadcastEngineRequestPerIdentity {
    /// Returns an iterator over the service ids that are part of the legacy (V0) advertisement
    /// format.
    fn legacy_services(&self) -> impl Iterator<Item = &ServiceId> {
        self.services
            .iter()
            .filter(|service_id| service_id.as_u8_if_in_supported_range().is_ok_and(|id| id < 16))
    }
}

impl From<&DataElement> for CoreDataElement {
    fn from(value: &DataElement) -> Self {
        match value {
            DataElement::TxPower(power) => CoreDataElement::BleTxPower(*power),
            DataElement::GoogleCastId(cast_id) => CoreDataElement::GoogleCastId(*cast_id),
            DataElement::ContextSequenceNumber(sequence_number) => {
                CoreDataElement::ContextSequenceNumber(*sequence_number)
            }
        }
    }
}

/// A container for all the different types of advertisement data to be encoded.
///
/// The `StateManager` calculates this scheme, and then the `update_broadcast_requests`
/// function uses it to generate the final advertisement payloads for each medium.
#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub(super) struct EncodingScheme {
    pub(super) legacy_public: Option<Vec<CoreDataElement>>,
    pub(super) extended_public: Option<Vec<CoreDataElement>>,
    pub(super) legacy_identity_based: Option<(VisibilityLevel, Vec<CoreDataElement>)>,
    pub(super) extended_identity_based: HashMap<VisibilityScope, Vec<CoreDataElement>>,
}
