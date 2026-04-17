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

use super::super::scheme_encoder::SchemeEncoder;
use crate::broadcast::{BroadcastEngineRequest, BroadcastEngineRequestPerIdentity};
use crate::{DataElement, VisibilityLevel, VisibilityScope};
use common::data_elements::{CoreDataElement, ServiceId};
use std::collections::{HashMap, HashSet};

fn new_per_identity_request(
    service_id: ServiceId,
    data_elements: HashSet<DataElement>,
) -> BroadcastEngineRequestPerIdentity {
    let mut services = HashSet::new();
    services.insert(service_id);
    BroadcastEngineRequestPerIdentity { services, data_elements }
}

#[test]
fn test_encoding_scheme_empty_request() {
    let request = BroadcastEngineRequest::default();
    let max_visibility_level = VisibilityLevel::SelfScope;
    let extra_data_elements = vec![];

    let encoder = SchemeEncoder::new(&request, max_visibility_level, extra_data_elements);
    let scheme = encoder.encoding_scheme();

    assert!(scheme.legacy_public.is_none());
    assert!(scheme.extended_public.is_none());
    assert!(scheme.legacy_identity_based.is_none());
    assert!(scheme.extended_identity_based.is_empty());
}

#[test]
fn test_public_request() {
    let mut request = BroadcastEngineRequest::default();
    let per_identity_request = new_per_identity_request(ServiceId::from(15), HashSet::new());
    request.services.insert(VisibilityScope::Public, per_identity_request);

    let encoder = SchemeEncoder::new(&request, VisibilityLevel::Public, vec![]);
    let scheme = encoder.encoding_scheme();

    let expected_data_elements: Vec<_> =
        vec![CoreDataElement::ServiceIds(vec![ServiceId::from(15)])];

    // Should be present in public scheme.
    assert_eq!(scheme.legacy_public, Some(expected_data_elements.clone()),);
    // Should also be present in extended public scheme.
    assert_eq!(scheme.extended_public, Some(expected_data_elements.clone()),);
    // Should also be present in identity scheme, capped at Contact level.
    #[cfg(feature = "encrypted_identity")]
    assert_eq!(
        scheme.legacy_identity_based,
        Some((VisibilityLevel::Contact, expected_data_elements.clone()))
    );
    // A public request also creates an extended identity request.
    #[cfg(feature = "encrypted_identity")]
    assert_eq!(
        scheme.extended_identity_based,
        HashMap::from([(
            VisibilityScope::new(VisibilityLevel::Contact, None),
            expected_data_elements
        )])
    );
}

#[test]
#[cfg(feature = "encrypted_identity")]
fn test_identity_request() {
    let mut request = BroadcastEngineRequest::default();
    let per_identity_request = new_per_identity_request(ServiceId::from(15), HashSet::new());
    request
        .services
        .insert(VisibilityScope::new(VisibilityLevel::Contact, None), per_identity_request);

    let encoder = SchemeEncoder::new(&request, VisibilityLevel::Contact, vec![]);
    let scheme = encoder.encoding_scheme();
    let expected_data_elements: Vec<_> =
        vec![CoreDataElement::ServiceIds(vec![ServiceId::from(15)])];

    assert!(scheme.legacy_public.is_none());
    assert!(scheme.extended_public.is_none());
    assert_eq!(
        scheme.legacy_identity_based,
        Some((VisibilityLevel::Contact, expected_data_elements.clone()))
    );
    // Extended scheme should also include the legacy service.
    assert_eq!(
        scheme.extended_identity_based,
        HashMap::from([(
            VisibilityScope::new(VisibilityLevel::Contact, None),
            expected_data_elements
        )])
    );
}

#[test]
#[cfg(feature = "encrypted_identity")]
fn test_max_visibility_level_restricts() {
    let mut request = BroadcastEngineRequest::default();
    let public_request = new_per_identity_request(ServiceId::from(9), HashSet::new());
    request.services.insert(VisibilityScope::Public, public_request);

    let contact_request = new_per_identity_request(ServiceId::from(15), HashSet::new());
    request.services.insert(VisibilityScope::new(VisibilityLevel::Contact, None), contact_request);

    let encoder = SchemeEncoder::new(&request, VisibilityLevel::SelfScope, vec![]);
    let scheme = encoder.encoding_scheme();

    assert!(scheme.legacy_public.is_none());
    assert!(scheme.extended_public.is_none());
    // The visibility is limited, but the entry should still exist with the reduced level.
    assert_eq!(scheme.legacy_identity_based.as_ref().unwrap().0, VisibilityLevel::SelfScope);
    let service_ids: HashSet<_> =
        match scheme.legacy_identity_based.as_ref().unwrap().1.first().unwrap() {
            CoreDataElement::ServiceIds(ids) => ids.iter().cloned().collect(),
            _ => panic!(),
        };
    assert_eq!(service_ids, HashSet::from_iter(vec![ServiceId::from(9), ServiceId::from(15),]));

    assert!(!scheme.extended_identity_based.is_empty());
    assert!(scheme
        .extended_identity_based
        .contains_key(&VisibilityScope::new(VisibilityLevel::SelfScope, None)));
}

#[test]
#[cfg(feature = "encrypted_identity")]
fn test_provider_scoped_request_is_extended_only() {
    let mut request = BroadcastEngineRequest::default();
    let per_identity_request = new_per_identity_request(ServiceId::from(15), HashSet::new());
    let provider = "com.samsung";
    request.services.insert(
        VisibilityScope::new(VisibilityLevel::Contact, Some(provider)),
        per_identity_request,
    );

    let encoder = SchemeEncoder::new(&request, VisibilityLevel::Contact, vec![]);
    let scheme = encoder.encoding_scheme();
    let expected_data_elements: Vec<_> =
        vec![CoreDataElement::ServiceIds(vec![ServiceId::from(15)])];

    // Legacy schemes do not support providers.
    assert!(scheme.legacy_public.is_none());
    assert!(scheme.legacy_identity_based.is_none());

    // Public schemes should not be affected.
    assert!(scheme.extended_public.is_none());

    // Should be present in extended identity scheme only.
    assert_eq!(
        scheme.extended_identity_based,
        HashMap::from([(
            VisibilityScope::new(VisibilityLevel::Contact, Some(provider)),
            expected_data_elements
        )])
    );
}

#[test]
fn test_google_cast_id_data_element_extended_only() {
    let mut request = BroadcastEngineRequest::default();
    let google_cast_id = [1; 32];
    let per_identity_request = new_per_identity_request(
        ServiceId::from(15),
        HashSet::from([DataElement::GoogleCastId(google_cast_id)]),
    );
    request.services.insert(VisibilityScope::Public, per_identity_request);

    let encoder = SchemeEncoder::new(&request, VisibilityLevel::Public, vec![]);
    let scheme = encoder.encoding_scheme();

    let service_id_de = CoreDataElement::ServiceIds(vec![ServiceId::from(15)]);
    let cast_id_de = CoreDataElement::GoogleCastId(google_cast_id);

    // Legacy schemes do not support extra data elements.
    assert_eq!(scheme.legacy_public, Some(vec![service_id_de.clone()]),);
    #[cfg(feature = "encrypted_identity")]
    assert_eq!(
        scheme.legacy_identity_based,
        Some((VisibilityLevel::Contact, vec![service_id_de.clone()]))
    );

    // Public schemes should not be affected.
    assert_eq!(scheme.extended_public, Some(vec![service_id_de.clone(), cast_id_de.clone()]),);

    // Should be present in extended identity scheme only.
    #[cfg(feature = "encrypted_identity")]
    assert_eq!(
        scheme.extended_identity_based,
        HashMap::from([(
            VisibilityScope::new(VisibilityLevel::Contact, None),
            vec![service_id_de, cast_id_de]
        )])
    );
}
