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
use crate::discovery::engine::ScanRequest;
use crate::discovery::engine_v2::state_manager::DiscoveryEngineStateManagerImpl;
use crate::discovery::engine_v2::DiscoveryEngineStateManager;
use crate::discovery::DiscoveryEnginePriorityV2;
use crate::medium::{MediumScanPriority, ScanMedium};
use crate::system_state::ScreenState;
use identity_codec::api_v2::MockCodecV2;
use std::collections::HashSet;
use std::sync::Arc;

#[test]
fn test_initial_state() {
    init_logging();
    let mock_codec = Arc::new(MockCodecV2::new());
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
    let mock_codec = Arc::new(MockCodecV2::new());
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
    let mock_codec = Arc::new(MockCodecV2::new());
    let supported_mediums = HashSet::from([ScanMedium::Ble, ScanMedium::Mdns]);
    let mut sm = DiscoveryEngineStateManagerImpl::new(mock_codec, supported_mediums.clone());

    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    let req = sm.set_priority(DiscoveryEnginePriorityV2::Active).unwrap();
    let request = req.unwrap();
    assert_eq!(request.priority, MediumScanPriority::Active);
    assert_eq!(request.mediums, supported_mediums);
}

#[test]
fn test_set_priority_passive() {
    init_logging();
    let mock_codec = Arc::new(MockCodecV2::new());
    let supported_mediums = HashSet::from([ScanMedium::Ble, ScanMedium::Mdns]);
    let mut sm = DiscoveryEngineStateManagerImpl::new(mock_codec, supported_mediums.clone());

    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    let req = sm.set_priority(DiscoveryEnginePriorityV2::Passive).unwrap();
    let request = req.unwrap();
    assert_eq!(request.priority, MediumScanPriority::Passive);
}

#[test]
fn test_screen_state_locked() {
    init_logging();
    let mock_codec = Arc::new(MockCodecV2::new());
    let supported_mediums = HashSet::from([ScanMedium::Ble, ScanMedium::Mdns]);
    let mut sm = DiscoveryEngineStateManagerImpl::new(mock_codec, supported_mediums.clone());

    let _ = sm.set_priority(DiscoveryEnginePriorityV2::Active).unwrap();
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    let req = sm.on_screen_state_changed(ScreenState::Locked).unwrap();
    let request = req.unwrap();
    // Screen Locked currently defaults to ScanRequest::default() in calc_request
    assert_eq!(request, ScanRequest::default());
}
