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
use crate::api::{ServiceId, VisibilityScope};
use crate::discovery::engine::wakeup_state::WakeupStateTracker;
use crate::medium::ScanId;
use crate::service_registration::wakeup_scan::WakeupScanState;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::timeout;

struct TestHarness {
    tracker: WakeupStateTracker,
    state_rx: watch::Receiver<WakeupScanState>,
}

impl TestHarness {
    fn new() -> Self {
        let tracker = WakeupStateTracker::new();
        let state_rx = tracker.subscribe();
        Self { tracker, state_rx }
    }

    async fn expect_state_change(&mut self) -> WakeupScanState {
        timeout(Duration::from_millis(100), self.state_rx.changed()).await.unwrap().unwrap();
        self.state_rx.borrow().clone()
    }

    fn detect_adv(
        &self,
        scan_id: ScanId,
        service_id: ServiceId,
        visibility_scope: VisibilityScope,
    ) {
        self.tracker.wakeup_adv_detected(scan_id, service_id, visibility_scope);
    }
}

#[tokio::test]
async fn test_initial_state_is_none() {
    let harness = TestHarness::new();
    assert_eq!(*harness.state_rx.borrow(), WakeupScanState::default());
}

#[tokio::test]
async fn test_adv_detected_updates_state() {
    let mut harness = TestHarness::new();
    let scan_id = ScanId(1);
    let service_id = ServiceId::new(15);
    let visibility_scope = VisibilityScope::Contacts;

    harness.detect_adv(scan_id, service_id, visibility_scope);

    let state = harness.expect_state_change().await;
    assert_eq!(state.service_id_visibility_mapping.len(), 1);
    assert!(state
        .service_id_visibility_mapping
        .get(&service_id)
        .unwrap()
        .contains(&visibility_scope));
}

#[tokio::test]
async fn test_adv_lost_updates_state() {
    let mut harness = TestHarness::new();
    let scan_id = ScanId(1);

    harness.detect_adv(scan_id, ServiceId::new(15), VisibilityScope::Contacts);
    let _ = harness.expect_state_change().await;

    harness.tracker.wakeup_adv_lost(scan_id);

    let state = harness.expect_state_change().await;
    assert_eq!(state, WakeupScanState::default());
}

#[tokio::test]
async fn test_clear_resets_state() {
    let mut harness = TestHarness::new();
    let scan_id = ScanId(1);

    harness.detect_adv(scan_id, ServiceId::new(15), VisibilityScope::Contacts);
    let _ = harness.expect_state_change().await;

    harness.tracker.clear();

    let state = harness.expect_state_change().await;
    assert_eq!(state, WakeupScanState::default());
}

#[tokio::test]
async fn test_aggregation_visibility_scope() {
    let mut harness = TestHarness::new();
    let service_id = ServiceId::new(15);

    // 1. Contacts
    harness.detect_adv(ScanId(1), service_id, VisibilityScope::Contacts);
    let state1 = harness.expect_state_change().await;
    assert!(state1
        .service_id_visibility_mapping
        .get(&service_id)
        .unwrap()
        .contains(&VisibilityScope::Contacts));

    // 2. Everyone (More permissive)
    harness.detect_adv(ScanId(2), service_id, VisibilityScope::Everyone);
    let state2 = harness.expect_state_change().await;
    let scopes2 = state2.service_id_visibility_mapping.get(&service_id).unwrap();
    assert!(scopes2.contains(&VisibilityScope::Contacts));
    assert!(scopes2.contains(&VisibilityScope::Everyone));

    // 3. Lose Everyone, reverts to Contacts
    harness.tracker.wakeup_adv_lost(ScanId(2));
    let state3 = harness.expect_state_change().await;
    let scopes3 = state3.service_id_visibility_mapping.get(&service_id).unwrap();
    assert!(scopes3.contains(&VisibilityScope::Contacts));
    assert!(!scopes3.contains(&VisibilityScope::Everyone));
}

#[tokio::test]
async fn test_aggregation_multiple_services() {
    let mut harness = TestHarness::new();
    let service_id_1 = ServiceId::new(15);
    let service_id_2 = ServiceId::new(16);

    harness.detect_adv(ScanId(1), service_id_1, VisibilityScope::Contacts);
    let _ = harness.expect_state_change().await;
    harness.detect_adv(ScanId(2), service_id_2, VisibilityScope::Everyone);
    let state2 = harness.expect_state_change().await;

    assert_eq!(state2.service_id_visibility_mapping.len(), 2);
    assert!(state2
        .service_id_visibility_mapping
        .get(&service_id_1)
        .unwrap()
        .contains(&VisibilityScope::Contacts));
    assert!(state2
        .service_id_visibility_mapping
        .get(&service_id_2)
        .unwrap()
        .contains(&VisibilityScope::Everyone));
}

#[tokio::test]
async fn test_adv_update_replaces_old_one() {
    let mut harness = TestHarness::new();
    let scan_id = ScanId(1);
    let service_id = ServiceId::new(15);

    harness.detect_adv(scan_id, service_id, VisibilityScope::Contacts);
    let _ = harness.expect_state_change().await;

    // Same scan_id, but different visibility scope
    harness.detect_adv(scan_id, service_id, VisibilityScope::Everyone);
    let state2 = harness.expect_state_change().await;

    assert_eq!(state2.service_id_visibility_mapping.len(), 1);
    let scopes2 = state2.service_id_visibility_mapping.get(&service_id).unwrap();
    assert!(scopes2.contains(&VisibilityScope::Everyone));
    assert!(!scopes2.contains(&VisibilityScope::Contacts));
}

#[tokio::test(start_paused = true)]
async fn test_individual_adv_expiration() {
    init_logging();
    let mut harness = TestHarness::new();
    let scan_id = ScanId(1);
    let service_id = ServiceId::new(15);

    harness.detect_adv(scan_id, service_id, VisibilityScope::Contacts);
    let _ = harness.expect_state_change().await;

    // Let the timer run to expire the advertisement.
    tokio::time::sleep(Duration::from_secs(
        crate::discovery::engine::wakeup_state::WAKEUP_EXPIRATION_SECONDS,
    ))
    .await;

    let state = harness.expect_state_change().await;
    assert_eq!(state, WakeupScanState::default());
}

#[tokio::test(start_paused = true)]
async fn test_individual_adv_expiration_is_reset_by_new_adv() {
    let mut harness = TestHarness::new();
    let scan_id = ScanId(1);
    let service_id = ServiceId::new(15);

    // 1. Detect first ad
    harness.detect_adv(scan_id, service_id, VisibilityScope::Contacts);
    let _ = harness.expect_state_change().await;

    // 2. Sleep for slightly more than half the duration.
    let half_duration = crate::discovery::engine::wakeup_state::WAKEUP_EXPIRATION_SECONDS / 2;
    tokio::time::sleep(Duration::from_secs(half_duration + 1)).await;

    // 3. Detect the same ad again (resets timer)
    harness.detect_adv(scan_id, service_id, VisibilityScope::Contacts);

    // 4. Mark current state and sleep for the remaining half of the original duration.
    let _ = harness.state_rx.borrow_and_update();
    tokio::time::sleep(Duration::from_secs(half_duration)).await;

    // We shouldn't receive a state change to empty yet because the timer was reset.
    assert!(!harness.state_rx.has_changed().unwrap());

    // 5. Sleep the rest of the new duration to let the new timer expire.
    tokio::time::sleep(Duration::from_secs(half_duration + 1)).await;

    let final_state = harness.expect_state_change().await;
    assert_eq!(final_state, WakeupScanState::default());
}

#[tokio::test(start_paused = true)]
async fn test_global_timeout_is_not_reset_by_new_adv_and_clear_state() {
    init_logging();
    let mut harness = TestHarness::new();
    let scan_id1 = ScanId(1);
    let service_id1 = ServiceId::new(15);
    let scan_id2 = ScanId(2);
    let service_id2 = ServiceId::new(16);

    // 1. Detect first ad, start global timer
    harness.detect_adv(scan_id1, service_id1, VisibilityScope::Contacts);
    let _ = harness.expect_state_change().await;

    // 2. Detect the new ad every 1/10 of duration to avoid individual adv expiration.
    for _i in 0..9 {
        tokio::time::sleep(Duration::from_secs(
            crate::discovery::engine::wakeup_state::MAX_TOTAL_ACTIVE_SECONDS / 10,
        ))
        .await;
        harness.detect_adv(scan_id2, service_id2, VisibilityScope::Contacts);
    }

    // 4. Sleep for the remaining duration.
    tokio::time::sleep(Duration::from_secs(
        crate::discovery::engine::wakeup_state::MAX_TOTAL_ACTIVE_SECONDS / 10 + 1,
    ))
    .await;

    // Global timer should have fired, clearing the state
    let state = harness.expect_state_change().await;
    assert_eq!(state, WakeupScanState::default());
}
