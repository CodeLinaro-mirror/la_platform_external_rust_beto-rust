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

use super::init_logging;
use crate::discovery::engine::state_manager::DiscoveryEngineStateManagerImpl;
use crate::discovery::engine::DiscoveryEngineStateManager;
use crate::discovery::engine::ScanRequest;
use crate::discovery::DiscoveryEnginePriority;
use crate::medium::{MediumScanPriority, ScanMedium};
use crate::system_state::ScreenState;
use identity_codec::api::MockCodec;
use std::collections::HashSet;
use std::sync::Arc;

#[test]
fn test_initial_state() {
    init_logging();
    let mock_codec = Arc::new(MockCodec::new());
    let supported_mediums = HashSet::from([ScanMedium::Ble, ScanMedium::Mdns]);
    let mut sm = DiscoveryEngineStateManagerImpl::new(mock_codec, supported_mediums.clone());

    // Initially, screen state is default (which is usually Off or Locked),
    // priority is Off, wakeup scan is disabled.
    let req = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();
    // Default is Off and no wakeup scan enabled, so the request doesn't change from its initial state
    assert_eq!(req, None);
}

#[test]
fn test_enable_disable_wakeup_scan() {
    init_logging();
    let mock_codec = Arc::new(MockCodec::new());
    let supported_mediums = HashSet::from([ScanMedium::Ble, ScanMedium::Mdns]);
    let mut sm = DiscoveryEngineStateManagerImpl::new(mock_codec, supported_mediums.clone());

    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    let req = sm.enable_wakeup_scan().unwrap();
    assert_eq!(req.unwrap().priority, MediumScanPriority::Active);

    let req = sm.disable_wakeup_scan().unwrap();
    assert_eq!(req.unwrap().priority, ScanRequest::default().priority);
}

#[test]
fn test_set_priority_active() {
    init_logging();
    let mock_codec = Arc::new(MockCodec::new());
    let supported_mediums = HashSet::from([ScanMedium::Ble, ScanMedium::Mdns]);
    let mut sm = DiscoveryEngineStateManagerImpl::new(mock_codec, supported_mediums.clone());

    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    let req = sm.set_priority(DiscoveryEnginePriority::Active).unwrap();
    let request = req.unwrap();
    assert_eq!(request.priority, MediumScanPriority::Active);
    assert_eq!(request.mediums, supported_mediums);
}

#[test]
fn test_set_priority_passive() {
    init_logging();
    let mock_codec = Arc::new(MockCodec::new());
    let supported_mediums = HashSet::from([ScanMedium::Ble, ScanMedium::Mdns]);
    let mut sm = DiscoveryEngineStateManagerImpl::new(mock_codec, supported_mediums.clone());

    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    let req = sm.set_priority(DiscoveryEnginePriority::Passive).unwrap();
    let request = req.unwrap();
    assert_eq!(request.priority, MediumScanPriority::Passive);
}

#[test]
fn test_screen_state_locked() {
    init_logging();
    let mock_codec = Arc::new(MockCodec::new());
    let supported_mediums = HashSet::from([ScanMedium::Ble, ScanMedium::Mdns]);
    let mut sm = DiscoveryEngineStateManagerImpl::new(mock_codec, supported_mediums.clone());

    let _ = sm.set_priority(DiscoveryEnginePriority::Active).unwrap();
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    let req = sm.on_screen_state_changed(ScreenState::Locked).unwrap();
    let request = req.unwrap();
    // Screen Locked currently defaults to ScanRequest::default() in calc_request
    assert_eq!(request, ScanRequest::default());
}

#[test]
fn test_fixed_identity_hash_changed_screen_off() {
    init_logging();
    let mock_codec = Arc::new(MockCodec::new());
    let supported_mediums = HashSet::from([ScanMedium::Ble, ScanMedium::Mdns]);
    let mut sm = DiscoveryEngineStateManagerImpl::new(mock_codec, supported_mediums.clone());

    let _ = sm.enable_wakeup_scan().unwrap();
    let _ = sm.on_screen_state_changed(ScreenState::Off).unwrap();

    let hash = identity_codec::api::FixedIdentityHash([1, 2, 3]);
    let req = sm.on_fixed_identity_hash_changed(vec![hash]).unwrap();
    let request = req.unwrap();

    assert_eq!(request.priority, MediumScanPriority::Passive);
    assert_eq!(request.mediums, HashSet::from([ScanMedium::Ble]));
    assert_eq!(request.fixed_identity_hashes, Some(vec![hash]));
}

#[test]
fn test_fixed_identity_hash_changed_screen_unlocked() {
    init_logging();
    let mock_codec = Arc::new(MockCodec::new());
    let supported_mediums = HashSet::from([ScanMedium::Ble, ScanMedium::Mdns]);
    let mut sm = DiscoveryEngineStateManagerImpl::new(mock_codec, supported_mediums.clone());

    let _ = sm.enable_wakeup_scan().unwrap();
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();
    let _ = sm.set_priority(DiscoveryEnginePriority::Active).unwrap();

    let hash = identity_codec::api::FixedIdentityHash([1, 2, 3]);
    let req = sm.on_fixed_identity_hash_changed(vec![hash]).unwrap();
    // In Unlocked state with Active priority, changing fixed identity hashes does not
    // trigger a new scan request because active scanning does not filter by these hashes.
    assert_eq!(req, None);
}
