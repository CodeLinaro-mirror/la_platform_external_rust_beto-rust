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

use crate::broadcast::fast_init_scan::FastInitScanState;
use crate::discovery::engine::fast_init_state::{
    FastInitStateTracker, FAST_INIT_EXPIRATION_SECONDS, MAX_TOTAL_ACTIVE_SECONDS,
};
use crate::discovery::fast_init_adv::DiscoveryType;
use crate::medium::ScanId;
use crate::{DeviceCapability, ServiceId};
use std::collections::HashSet;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::{sleep, timeout};

struct TestHarness {
    tracker: FastInitStateTracker,
    state_rx: watch::Receiver<FastInitScanState>,
}

impl TestHarness {
    fn new() -> Self {
        let tracker = FastInitStateTracker::new();
        let state_rx = tracker.subscribe();
        Self { tracker, state_rx }
    }

    async fn expect_state_change(&mut self) -> FastInitScanState {
        timeout(Duration::from_millis(100), self.state_rx.changed()).await.unwrap().unwrap();
        self.state_rx.borrow().clone()
    }

    fn detect_adv(
        &self,
        scan_id: ScanId,
        service_ids: &[ServiceId],
        discovery_type: DiscoveryType,
        capabilities: &[DeviceCapability],
    ) {
        self.tracker.fast_init_adv_detected(
            scan_id,
            service_ids.iter().cloned().collect(),
            discovery_type,
            capabilities.iter().cloned().collect(),
        );
    }
}

#[tokio::test]
async fn test_initial_state_is_none() {
    let harness = TestHarness::new();
    assert_eq!(*harness.state_rx.borrow(), FastInitScanState::None);
}

#[tokio::test]
async fn test_adv_detected_updates_state() {
    let mut harness = TestHarness::new();
    let scan_id = ScanId(1);
    let service_ids = [ServiceId::from(15)];
    let capabilities = [DeviceCapability::Camera];

    harness.detect_adv(scan_id, &service_ids, DiscoveryType::Ambient, &capabilities);

    let state = harness.expect_state_change().await;
    match state {
        FastInitScanState::Detected { discovery_type, active_services } => {
            assert_eq!(discovery_type, DiscoveryType::Ambient);
            assert_eq!(active_services.len(), 1);
            let (caps, _) = active_services.get(&ServiceId::from(15)).unwrap();
            assert_eq!(*caps, HashSet::from_iter(capabilities));
        }
        _ => panic!("Expected Detected state"),
    }
}

#[tokio::test]
async fn test_adv_lost_updates_state() {
    let mut harness = TestHarness::new();
    let scan_id = ScanId(1);

    harness.detect_adv(scan_id, &[ServiceId::from(15)], DiscoveryType::Ambient, &[]);
    let _ = harness.expect_state_change().await;

    harness.tracker.fast_init_adv_lost(scan_id);

    let state = harness.expect_state_change().await;
    assert_eq!(state, FastInitScanState::None);
}

#[tokio::test]
async fn test_clear_resets_state() {
    let mut harness = TestHarness::new();
    let scan_id = ScanId(1);

    harness.detect_adv(scan_id, &[ServiceId::from(15)], DiscoveryType::Ambient, &[]);
    let _ = harness.expect_state_change().await;

    harness.tracker.clear();

    let state = harness.expect_state_change().await;
    assert_eq!(state, FastInitScanState::None);
}

#[tokio::test]
async fn test_aggregation_discovery_type() {
    let mut harness = TestHarness::new();

    // 1. Ambient
    harness.detect_adv(ScanId(1), &[ServiceId::from(15)], DiscoveryType::Ambient, &[]);
    let state1 = harness.expect_state_change().await;
    if let FastInitScanState::Detected { discovery_type, .. } = state1 {
        assert_eq!(discovery_type, DiscoveryType::Ambient);
    } else {
        panic!("Expected Detected state, got {state1:?}");
    }

    // 2. Active
    harness.detect_adv(ScanId(2), &[ServiceId::from(15)], DiscoveryType::Active, &[]);
    let state2 = harness.expect_state_change().await;
    if let FastInitScanState::Detected { discovery_type, .. } = state2 {
        assert_eq!(discovery_type, DiscoveryType::Active);
    } else {
        panic!("Expected Detected state, got {state2:?}");
    }

    // 3. Lose Active, reverts to Ambient
    harness.tracker.fast_init_adv_lost(ScanId(2));
    let state3 = harness.expect_state_change().await;
    if let FastInitScanState::Detected { discovery_type, .. } = state3 {
        assert_eq!(discovery_type, DiscoveryType::Ambient);
    } else {
        panic!("Expected Detected state, got {state3:?}");
    }
}

#[tokio::test]
async fn test_aggregation_services_and_capabilities() {
    let mut harness = TestHarness::new();
    let service_a = ServiceId::from(15);
    let service_b = ServiceId::from(9);
    let cap_cam = DeviceCapability::Camera;
    let cap_spk = DeviceCapability::Speaker;

    // 1. Two ads with different services and caps
    harness.detect_adv(ScanId(1), &[service_a], DiscoveryType::Ambient, &[cap_cam]);
    let _ = harness.expect_state_change().await;
    harness.detect_adv(ScanId(2), &[service_b], DiscoveryType::Ambient, &[cap_spk]);

    let state1 = harness.expect_state_change().await;
    if let FastInitScanState::Detected { active_services, .. } = state1 {
        assert_eq!(active_services.len(), 2);
        assert_eq!(active_services.get(&service_a).unwrap().0, HashSet::from_iter([cap_cam]));
        assert_eq!(active_services.get(&service_b).unwrap().0, HashSet::from_iter([cap_spk]));
    } else {
        panic!("Expected Detected state");
    }

    // 2. Third ad for service_a with a new capability
    harness.detect_adv(ScanId(3), &[service_a], DiscoveryType::Ambient, &[cap_spk]);
    let state2 = harness.expect_state_change().await;
    if let FastInitScanState::Detected { active_services, .. } = state2 {
        assert_eq!(
            active_services.get(&service_a).unwrap().0,
            HashSet::from_iter([cap_cam, cap_spk])
        );
    } else {
        panic!("Expected Detected state");
    }

    // 3. Fourth ad for service_a with *no* capabilities
    harness.detect_adv(ScanId(4), &[service_a], DiscoveryType::Ambient, &[]);
    let state3 = harness.expect_state_change().await;
    if let FastInitScanState::Detected { active_services, .. } = state3 {
        assert!(active_services.get(&service_a).unwrap().0.is_empty());
    } else {
        panic!("Expected Detected state");
    }
}

#[tokio::test]
async fn test_adv_update_replaces_old_one() {
    let mut harness = TestHarness::new();
    let scan_id = ScanId(1);

    harness.detect_adv(scan_id, &[ServiceId::from(15)], DiscoveryType::Ambient, &[]);
    let state1 = harness.expect_state_change().await;
    if let FastInitScanState::Detected { discovery_type, .. } = state1 {
        assert_eq!(discovery_type, DiscoveryType::Ambient);
    } else {
        panic!("Expected Detected state, got {state1:?}");
    }

    // Update with new data
    harness.detect_adv(scan_id, &[ServiceId::from(9)], DiscoveryType::Active, &[]);
    let state2 = harness.expect_state_change().await;
    if let FastInitScanState::Detected { discovery_type, active_services } = state2 {
        assert_eq!(discovery_type, DiscoveryType::Active);
        assert!(active_services.contains_key(&ServiceId::from(9)));
        assert!(!active_services.contains_key(&ServiceId::from(15)));
    } else {
        panic!("Expected Detected state");
    }
}

#[tokio::test(start_paused = true)]
async fn test_individual_adv_expiration() {
    let mut harness = TestHarness::new();

    harness.detect_adv(ScanId(1), &[ServiceId::from(15)], DiscoveryType::Ambient, &[]);
    let _ = harness.expect_state_change().await;

    // Let the timer run to expire the advertisement.
    sleep(Duration::from_secs(FAST_INIT_EXPIRATION_SECONDS)).await;

    let state = harness.expect_state_change().await;
    assert_eq!(state, FastInitScanState::None);
}

#[tokio::test(start_paused = true)]
async fn test_global_timeout_clears_state() {
    let mut harness = TestHarness::new();

    harness.detect_adv(ScanId(1), &[ServiceId::from(15)], DiscoveryType::Ambient, &[]);
    let _ = harness.expect_state_change().await;

    // Let the global timer run to clear the state.
    sleep(Duration::from_secs(MAX_TOTAL_ACTIVE_SECONDS)).await;

    let state = harness.expect_state_change().await;
    assert_eq!(state, FastInitScanState::None);
}

#[tokio::test(start_paused = true)]
async fn test_global_timeout_is_not_reset_by_new_adv() {
    let mut harness = TestHarness::new();

    // 1. Detect first ad, start global timer
    harness.detect_adv(ScanId(1), &[ServiceId::from(8)], DiscoveryType::Ambient, &[]);
    let _ = harness.expect_state_change().await;

    // 2. Sleep for half the duration.
    sleep(Duration::from_secs(MAX_TOTAL_ACTIVE_SECONDS / 2)).await;

    // 3. Detect second ad
    harness.detect_adv(ScanId(2), &[ServiceId::from(9)], DiscoveryType::Ambient, &[]);
    let _ = harness.expect_state_change().await;

    // 4. Sleep for the remaining half.
    sleep(Duration::from_secs(MAX_TOTAL_ACTIVE_SECONDS / 2)).await;

    // Global timer should have fired, clearing the state
    let state = harness.expect_state_change().await;
    assert_eq!(state, FastInitScanState::None);
}
