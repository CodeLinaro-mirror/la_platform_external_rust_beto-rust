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

use super::super::broadcast_session_id_rotation::BroadcastSessionIdRotation;
use crate::broadcast::engine::scheme_encoder::EncodingScheme;
use crate::broadcast::engine::BROADCAST_SESSION_ID_ROTATION_INTERVAL_SECONDS;
use common::data_elements::{CoreDataElement, ServiceId};
use std::time::Duration;
use tokio::time::advance;

fn public_scheme() -> EncodingScheme {
    EncodingScheme {
        legacy_public: Some(vec![CoreDataElement::ServiceIds(vec![ServiceId::from(1)])]),
        ..Default::default()
    }
}

fn non_public_scheme() -> EncodingScheme {
    EncodingScheme::default()
}

#[test]
fn test_no_public_adv_no_rotation() {
    let mut rotator = BroadcastSessionIdRotation::new();

    assert!(!rotator.should_rotate(&non_public_scheme()));
}

#[test]
fn test_public_adv_starts_first_time_no_rotation() {
    let mut rotator = BroadcastSessionIdRotation::new();

    // First time enabling public adv should start the timer but not rotate.
    assert!(!rotator.should_rotate(&public_scheme()));
}

#[tokio::test(start_paused = true)]
async fn test_public_adv_continues_no_rotation() {
    let mut rotator = BroadcastSessionIdRotation::new();

    // Start public advertising.
    rotator.should_rotate(&public_scheme());

    // Advance time slightly.
    advance(Duration::from_secs(10)).await;

    // Calling again while public ad is still active should not rotate.
    assert!(!rotator.should_rotate(&public_scheme()));
}

#[tokio::test(start_paused = true)]
async fn test_public_adv_stops_and_starts_within_interval_no_rotation() {
    let mut rotator = BroadcastSessionIdRotation::new();

    // 1. Start public adv.
    rotator.should_rotate(&public_scheme());

    // 2. Stop public adv.
    rotator.should_rotate(&non_public_scheme());

    // 3. Advance time by less than the interval.
    advance(Duration::from_secs(BROADCAST_SESSION_ID_ROTATION_INTERVAL_SECONDS - 1)).await;

    // 4. Start public adv again.
    assert!(!rotator.should_rotate(&public_scheme()));
}

#[tokio::test(start_paused = true)]
async fn test_public_adv_stops_and_starts_after_interval_rotates() {
    let mut rotator = BroadcastSessionIdRotation::new();

    // 1. Start public adv.
    rotator.should_rotate(&public_scheme());

    // 2. Stop public adv.
    rotator.should_rotate(&non_public_scheme());

    // 3. Advance time by more than the interval.
    advance(Duration::from_secs(BROADCAST_SESSION_ID_ROTATION_INTERVAL_SECONDS + 1)).await;

    // 4. Start public adv again, which should now trigger a rotation.
    assert!(rotator.should_rotate(&public_scheme()));
}

#[tokio::test(start_paused = true)]
async fn test_rotation_resets_timer() {
    let mut rotator = BroadcastSessionIdRotation::new();

    // 1. Trigger a rotation.
    rotator.should_rotate(&public_scheme()); // Starts timer
    rotator.should_rotate(&non_public_scheme());
    advance(Duration::from_secs(BROADCAST_SESSION_ID_ROTATION_INTERVAL_SECONDS + 1)).await;
    assert!(rotator.should_rotate(&public_scheme()), "First rotation should happen");

    // 2. Stop public adv.
    rotator.should_rotate(&non_public_scheme());

    // 3. Advance time by less than the interval.
    advance(Duration::from_secs(BROADCAST_SESSION_ID_ROTATION_INTERVAL_SECONDS - 1)).await;

    // 4. Start public adv again. Should not rotate because the timer was reset.
    assert!(
        !rotator.should_rotate(&public_scheme()),
        "Should not rotate again before interval elapses"
    );
}
