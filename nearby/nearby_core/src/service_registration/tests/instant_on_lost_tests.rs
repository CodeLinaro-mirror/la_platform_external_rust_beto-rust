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
use crate::service_registration::instant_on_lost::InstantOnLostManagerV2;
use crate::service_registration::scheme_encoder::EncodingSchemeV2;
use identity_codec::api::SectionEncoding;
use std::collections::{HashMap, HashSet};

#[test]
fn test_no_change_in_active_sections() {
    let mut manager = InstantOnLostManagerV2::new();
    let medium = BroadcastMedium::BleExtended;
    let mediums = HashSet::from([medium]);

    let mut sections = HashMap::new();
    let _ = sections.insert(
        VisibilityScope::Everyone,
        SectionEncoding::Normal { service_info_map: HashMap::new() },
    );
    let scheme = EncodingSchemeV2 { extended_public: Some(sections), ..Default::default() };

    // First call sets active sections
    let (seq1, result1) = manager.calculate_sections_with_instant_on_lost(&scheme, &mediums, false);
    assert!(seq1.is_none());
    assert_eq!(result1.get(&medium).unwrap().len(), 1);

    // Second call with same scheme should have no on-lost
    let (seq2, result2) = manager.calculate_sections_with_instant_on_lost(&scheme, &mediums, false);
    assert!(seq2.is_none());
    assert_eq!(result2.get(&medium).unwrap().len(), 1);
}

#[test]
fn test_lose_section_triggers_on_lost() {
    let mut manager = InstantOnLostManagerV2::new();
    let medium = BroadcastMedium::BleExtended;
    let mediums = HashSet::from([medium]);

    let mut sections = HashMap::new();
    let _ = sections.insert(
        VisibilityScope::Everyone,
        SectionEncoding::Normal { service_info_map: HashMap::new() },
    );
    let scheme = EncodingSchemeV2 { extended_public: Some(sections), ..Default::default() };

    manager.calculate_sections_with_instant_on_lost(&scheme, &mediums, false);

    // Lose the section
    let empty_scheme = EncodingSchemeV2::default();
    let (seq, result) =
        manager.calculate_sections_with_instant_on_lost(&empty_scheme, &mediums, false);

    assert!(seq.is_some());
    let medium_result = result.get(&medium).unwrap();
    assert_eq!(medium_result.get(&VisibilityScope::Everyone).unwrap(), &SectionEncoding::OnLost);
}

#[test]
fn test_reactivate_lost_section() {
    let mut manager = InstantOnLostManagerV2::new();
    let medium = BroadcastMedium::BleExtended;
    let mediums = HashSet::from([medium]);

    let mut sections = HashMap::new();
    let _ = sections.insert(
        VisibilityScope::Everyone,
        SectionEncoding::Normal { service_info_map: HashMap::new() },
    );
    let scheme = EncodingSchemeV2 { extended_public: Some(sections.clone()), ..Default::default() };

    manager.calculate_sections_with_instant_on_lost(&scheme, &mediums, false);
    manager.calculate_sections_with_instant_on_lost(&EncodingSchemeV2::default(), &mediums, false);

    // Reactivate
    let (seq, result) = manager.calculate_sections_with_instant_on_lost(&scheme, &mediums, false);
    assert!(seq.is_none());
    let medium_result = result.get(&medium).unwrap();
    // Should be Normal, not OnLost
    match medium_result.get(&VisibilityScope::Everyone).unwrap() {
        SectionEncoding::Normal { .. } => {}
        _ => panic!("Expected Normal section"),
    }
}

#[test]
fn test_stop_on_lost_by_seq_num() {
    let mut manager = InstantOnLostManagerV2::new();
    let medium = BroadcastMedium::BleExtended;
    let mediums = HashSet::from([medium]);

    let mut sections = HashMap::new();
    let _ = sections.insert(
        VisibilityScope::Everyone,
        SectionEncoding::Normal { service_info_map: HashMap::new() },
    );
    let scheme = EncodingSchemeV2 { extended_public: Some(sections), ..Default::default() };

    manager.calculate_sections_with_instant_on_lost(&scheme, &mediums, false);
    let (seq, _) = manager.calculate_sections_with_instant_on_lost(
        &EncodingSchemeV2::default(),
        &mediums,
        false,
    );
    let seq_num = seq.expect("Expected sequence number");

    assert!(manager.stop_instant_on_lost_adv(seq_num));

    let (_, result) = manager.calculate_sections_with_instant_on_lost(
        &EncodingSchemeV2::default(),
        &mediums,
        false,
    );
    assert!(result.is_empty());
}

#[test]
fn test_active_temp_credentials_forces_v1_active() {
    let mut manager = InstantOnLostManagerV2::new();
    let medium = BroadcastMedium::BleExtended; // V1 medium
    let mediums = HashSet::from([medium]);

    let empty_scheme = EncodingSchemeV2::default();
    let (seq, result) =
        manager.calculate_sections_with_instant_on_lost(&empty_scheme, &mediums, true);

    assert!(seq.is_none());
    assert!(result.contains_key(&medium));
    assert!(result.get(&medium).unwrap().is_empty());
}

#[test]
fn test_active_temp_credentials_does_not_force_v0_active() {
    let mut manager = InstantOnLostManagerV2::new();
    let medium = BroadcastMedium::BleLegacy; // V0 medium
    let mediums = HashSet::from([medium]);

    let empty_scheme = EncodingSchemeV2::default();
    let (seq, result) =
        manager.calculate_sections_with_instant_on_lost(&empty_scheme, &mediums, true);

    assert!(seq.is_none());
    assert!(!result.contains_key(&medium));
}
