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

use crate::api::{ServiceId, VisibilityScope};
use crate::service_registration::scheme_encoder::SchemeEncoderV2;
use crate::service_registration::ServiceInfo;
use identity_codec::api_v2::SHORT_FORMAT_SERVICE_ID_LIMIT;
use std::collections::HashMap;

fn create_service_info(id: u128) -> ServiceInfo {
    ServiceInfo { service_id: ServiceId::from_u128(id), service_specific_info: None }
}

#[test]
fn test_public_encoding_legacy_vs_extended() {
    let mut requests = HashMap::new();
    // Legacy ID
    let legacy_id = SHORT_FORMAT_SERVICE_ID_LIMIT - 1;
    // Extended ID
    let extended_id = SHORT_FORMAT_SERVICE_ID_LIMIT + 1;

    let _ = requests.insert(
        VisibilityScope::Everyone,
        vec![create_service_info(legacy_id), create_service_info(extended_id)],
    );

    let encoder = SchemeEncoderV2::new(&requests, VisibilityScope::Everyone);
    let scheme = encoder.encoding_scheme();

    // Legacy public should only have the legacy ID
    let legacy_public = scheme.legacy_public.unwrap();
    let section = legacy_public.get(&VisibilityScope::Everyone).unwrap();
    if let identity_codec::api_v2::SectionEncoding::Normal { service_info_map } = section {
        assert!(service_info_map.contains_key(&ServiceId::from_u128(legacy_id)));
        assert!(!service_info_map.contains_key(&ServiceId::from_u128(extended_id)));
    }

    // Extended public should have both
    let extended_public = scheme.extended_public.unwrap();
    let section = extended_public.get(&VisibilityScope::Everyone).unwrap();
    if let identity_codec::api_v2::SectionEncoding::Normal { service_info_map } = section {
        assert!(service_info_map.contains_key(&ServiceId::from_u128(legacy_id)));
        assert!(service_info_map.contains_key(&ServiceId::from_u128(extended_id)));
    }
}

#[test]
fn test_visibility_capping() {
    let mut requests = HashMap::new();
    let _ = requests.insert(VisibilityScope::SelfScope, vec![create_service_info(2)]);
    let _ = requests.insert(VisibilityScope::Everyone, vec![create_service_info(1)]);
    let encoder = SchemeEncoderV2::new(&requests, VisibilityScope::SelfScope);
    let scheme = encoder.encoding_scheme();

    // Public ads should be gone
    assert!(scheme.legacy_public.is_none());
    assert!(scheme.extended_public.is_none());

    // Identity-based should remain
    assert!(scheme.extended_identity_based.contains_key(&VisibilityScope::SelfScope));
}

#[test]
fn test_legacy_identity_based_visibility_logic() {
    let mut requests = HashMap::new();
    // Suppose we request SelfScope and Contacts (Contacts > SelfScope)
    let _ = requests.insert(VisibilityScope::SelfScope, vec![create_service_info(1)]);
    let _ = requests.insert(VisibilityScope::Contacts, vec![create_service_info(2)]);

    // Cap to Contacts
    let encoder = SchemeEncoderV2::new(&requests, VisibilityScope::Contacts);
    let scheme = encoder.encoding_scheme();

    // For legacy identity-based, it should be min(cap, max(requests))
    // max(SelfScope, Contacts) = Contacts. min(Contacts, Contacts) = Contacts.
    let legacy_identity = scheme.legacy_identity_based.unwrap();
    assert!(legacy_identity.contains_key(&VisibilityScope::Contacts));

    // If we cap to SelfScope
    let _ = requests.insert(VisibilityScope::SelfScope, vec![create_service_info(1)]);
    let _ = requests.insert(VisibilityScope::Everyone, vec![create_service_info(2)]);
    let encoder = SchemeEncoderV2::new(&requests, VisibilityScope::SelfScope);
    let scheme = encoder.encoding_scheme();

    let legacy_identity = scheme.legacy_identity_based.unwrap();
    assert!(legacy_identity.contains_key(&VisibilityScope::SelfScope));
}
