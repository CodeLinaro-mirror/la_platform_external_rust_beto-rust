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

use super::super::instant_on_lost::InstantOnLostManager;
use crate::broadcast::engine::scheme_encoder::EncodingScheme;
use crate::medium::BroadcastMedium;
use crate::{VisibilityLevel, VisibilityScope};
use common::data_elements::{CoreDataElement, ServiceId};
use identity_codec::types::EncodingRequest;
use std::collections::{HashMap, HashSet};

#[test]
fn test_initial_state() {
    let mut manager = InstantOnLostManager::default();
    let encoding_scheme = EncodingScheme::default();
    let mediums = HashSet::new();

    // ACT
    let (seq_num, requests) =
        manager.encoding_requests_with_instant_on_lost(&encoding_scheme, &mediums);

    // ASSERT
    assert!(seq_num.is_none(), "Should be no sequence number for an initial empty state");
    assert!(requests.is_empty(), "Should be no encoding requests for an initial empty state");
}

#[test]
fn test_first_broadcast_no_lost_sections() {
    let mut manager = InstantOnLostManager::default();
    let encoding_scheme = EncodingScheme {
        legacy_public: Some(vec![CoreDataElement::ServiceIds(vec![ServiceId::from(1)])]),
        ..Default::default()
    };
    let mediums = HashSet::from([BroadcastMedium::BleLegacy]);

    // ACT
    let (seq_num, requests) =
        manager.encoding_requests_with_instant_on_lost(&encoding_scheme, &mediums);

    // ASSERT
    assert!(seq_num.is_none(), "A new broadcast should not trigger an on-lost event");
    assert_eq!(requests.len(), 1, "Should be one request for one medium");
    assert!(requests.contains_key(&BroadcastMedium::BleLegacy));
}

#[test]
fn test_no_change_in_broadcast() {
    let mut manager = InstantOnLostManager::default();
    let encoding_scheme = EncodingScheme {
        legacy_public: Some(vec![CoreDataElement::ServiceIds(vec![ServiceId::from(1)])]),
        ..Default::default()
    };
    let mediums = HashSet::from([BroadcastMedium::BleLegacy]);
    // Run once to establish state
    manager.encoding_requests_with_instant_on_lost(&encoding_scheme, &mediums);

    // ACT
    let (seq_num, requests) =
        manager.encoding_requests_with_instant_on_lost(&encoding_scheme, &mediums);

    // ASSERT
    assert!(seq_num.is_none(), "Calling with the same scheme should not trigger on-lost");
    assert_eq!(requests.len(), 1);
}

#[cfg(not(feature = "apple"))]
#[test]
fn test_lose_one_section() {
    let mut manager = InstantOnLostManager::default();
    let encoding_scheme = EncodingScheme {
        legacy_public: Some(vec![CoreDataElement::ServiceIds(vec![ServiceId::from(1)])]),
        ..Default::default()
    };
    let mediums = HashSet::from([BroadcastMedium::BleLegacy]);
    // Run once to establish state
    manager.encoding_requests_with_instant_on_lost(&encoding_scheme, &mediums);

    // ACT: Now lose the section by passing an empty scheme
    let (seq_num, requests) =
        manager.encoding_requests_with_instant_on_lost(&EncodingScheme::default(), &mediums);

    // ASSERT
    assert_eq!(seq_num, Some(0), "Losing a section should return a sequence number");
    assert_eq!(requests.len(), 1, "Should still be a request for the on-lost ad");

    let ble_requests = requests.get(&BroadcastMedium::BleLegacy).unwrap();
    assert_eq!(ble_requests.len(), 1, "Should be one on-lost request");

    match &ble_requests.first().unwrap() {
        EncodingRequest::V0 { data_elements, .. } => {
            assert!(data_elements.is_empty(), "On-lost ad should have no data elements");
        }
        _ => panic!("Expected a V0 encoding request"),
    }
}

#[cfg(not(feature = "apple"))]
#[test]
fn test_lose_multiple_sections() {
    let mut manager = InstantOnLostManager::default();
    let encoding_scheme = EncodingScheme {
        legacy_public: Some(vec![CoreDataElement::ServiceIds(vec![ServiceId::from(1)])]),
        legacy_identity_based: Some((
            VisibilityLevel::Contact,
            vec![CoreDataElement::ServiceIds(vec![ServiceId::from(2)])],
        )),
        ..Default::default()
    };
    let mediums = HashSet::from([BroadcastMedium::BleLegacy]);
    // Run once to establish state
    manager.encoding_requests_with_instant_on_lost(&encoding_scheme, &mediums);

    // ACT: Now lose all sections
    let (seq_num, requests) =
        manager.encoding_requests_with_instant_on_lost(&EncodingScheme::default(), &mediums);

    // ASSERT
    assert_eq!(seq_num, Some(0), "Losing sections should return a single sequence number");
    let ble_requests = requests.get(&BroadcastMedium::BleLegacy).unwrap();
    assert_eq!(ble_requests.len(), 2, "Should be two on-lost requests for V0");

    // Check that both are empty on-lost ads
    for req in ble_requests {
        match req {
            EncodingRequest::V0 { data_elements, .. } => {
                assert!(data_elements.is_empty());
            }
            _ => panic!("Expected a V0 encoding request"),
        }
    }
}

#[cfg(not(feature = "apple"))]
#[test]
fn test_reactivate_lost_section() {
    let mut manager = InstantOnLostManager::default();
    let encoding_scheme = EncodingScheme {
        legacy_public: Some(vec![CoreDataElement::ServiceIds(vec![ServiceId::from(1)])]),
        ..Default::default()
    };
    let mediums = HashSet::from([BroadcastMedium::BleLegacy]);
    // Lose the section first
    manager.encoding_requests_with_instant_on_lost(&encoding_scheme, &mediums);
    manager.encoding_requests_with_instant_on_lost(&EncodingScheme::default(), &mediums);

    // ACT: Reactivate the section
    let (seq_num, requests) =
        manager.encoding_requests_with_instant_on_lost(&encoding_scheme, &mediums);

    // ASSERT
    assert!(seq_num.is_none(), "Reactivating a section should not trigger a new on-lost event");
    let ble_requests = requests.get(&BroadcastMedium::BleLegacy).unwrap();
    assert_eq!(ble_requests.len(), 1, "Should be one active request");

    match &ble_requests.first().unwrap() {
        EncodingRequest::V0 { data_elements, .. } => {
            assert!(!data_elements.is_empty(), "Reactivated ad should have data elements");
        }
        _ => panic!("Expected a V0 encoding request"),
    }
}

#[test]
fn test_stop_instant_on_lost_adv() {
    let mut manager = InstantOnLostManager::default();
    let encoding_scheme = EncodingScheme {
        legacy_public: Some(vec![CoreDataElement::ServiceIds(vec![ServiceId::from(1)])]),
        ..Default::default()
    };
    let mediums = HashSet::from([BroadcastMedium::BleLegacy]);
    // Create a lost section
    manager.encoding_requests_with_instant_on_lost(&encoding_scheme, &mediums);
    let (seq_num, _) =
        manager.encoding_requests_with_instant_on_lost(&EncodingScheme::default(), &mediums);
    let seq_num = seq_num.unwrap();

    // ACT
    let stopped = manager.stop_instant_on_lost_adv(seq_num);

    // ASSERT
    assert!(stopped, "Should return true when an advertisement is stopped");
    let (_, requests) =
        manager.encoding_requests_with_instant_on_lost(&EncodingScheme::default(), &mediums);
    assert!(requests.is_empty(), "Should be no more requests after stopping on-lost ad");

    // ACT
    let stopped_again = manager.stop_instant_on_lost_adv(seq_num);
    assert!(!stopped_again, "Should return false for a non-existent sequence number");
}

#[test]
fn test_v1_merging_of_lost_sections() {
    let mut manager = InstantOnLostManager::default();
    let contact_scope = VisibilityScope::new(VisibilityLevel::Contact, None);
    let initial_scheme = EncodingScheme {
        extended_identity_based: HashMap::from([(
            contact_scope.clone(),
            vec![CoreDataElement::ServiceIds(vec![ServiceId::from(1)])],
        )]),
        ..Default::default()
    };
    let mediums = HashSet::from([BroadcastMedium::BleExtended]);
    // Establish initial state with one identity section
    manager.encoding_requests_with_instant_on_lost(&initial_scheme, &mediums);

    // ACT: Lose the identity section
    let (seq_num, requests) =
        manager.encoding_requests_with_instant_on_lost(&EncodingScheme::default(), &mediums);

    // ASSERT
    assert_eq!(seq_num, Some(0));
    let ble_requests = requests.get(&BroadcastMedium::BleExtended).unwrap();
    assert_eq!(ble_requests.len(), 1, "Should be one V1 request for the on-lost ad");

    match &ble_requests.first().unwrap() {
        EncodingRequest::V1 { data_elements } => {
            assert_eq!(data_elements.len(), 1, "Should be one section in the V1 ad");
            let on_lost_section = data_elements.get(&contact_scope).unwrap();
            assert!(on_lost_section.is_empty(), "The on-lost section should be empty");
        }
        _ => panic!("Expected a V1 encoding request"),
    }
}
