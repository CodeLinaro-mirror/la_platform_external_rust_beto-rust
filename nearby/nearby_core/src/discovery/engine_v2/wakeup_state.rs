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

//! Manages the state of Wakeup signals for Discovery V2.
//!
//! This module is responsible for tracking discovered Wakeup advertisements, aggregating their
//! data, and managing their lifecycle. It combines multiple scan results into a single, observable
//! `WakeupScanState` that can be used by other parts of the system.

use crate::api::{ServiceId, VisibilityScope};
use crate::broadcast::wakeup_scan::WakeupScanState;
use crate::medium::ScanId;
use log::{info, warn};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::sleep;

/// The maximum duration a single detected wakeup advertisement is considered active before it expires.
pub(super) const WAKEUP_EXPIRATION_SECONDS: u64 = 60 * 3;

/// The maximum total duration the wakeup scan state will remain active.
pub(super) const MAX_TOTAL_ACTIVE_SECONDS: u64 = 60 * 10;

struct WakeupScanResult {
    service_id: ServiceId,
    visibility_scope: VisibilityScope,
    expiration_handle: JoinHandle<()>,
}

/// Tracks detected Wakeup advertisements.
#[derive(Default)]
pub(super) struct WakeupStateTrackerV2 {
    inner: Arc<TrackerInner>,
}

#[derive(Default)]
struct TrackerInner {
    /// Broadcasts the current state of wakeup scan.
    wakeup_state: watch::Sender<WakeupScanState>,
    active_adv: Mutex<HashMap<ScanId, WakeupScanResult>>,
    active_timer_handle: Mutex<Option<JoinHandle<()>>>,
}

impl TrackerInner {
    fn setup_adv_timer(self: Arc<Self>, scan_id: ScanId) -> JoinHandle<()> {
        tokio::spawn(async move {
            sleep(Duration::from_secs(WAKEUP_EXPIRATION_SECONDS)).await;
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut results = self.active_adv.lock().expect("Poisoned Wakeup adv results");
            if let Some(_result) = results.remove(&scan_id) {
                self.clone().update_state(&results);
            }
        })
    }

    /// Recalculates the aggregated state and notifies subscribers if it has changed.
    ///
    /// This method is called whenever the set of active advertisements changes (i.e., an ad is
    /// detected, lost, or expires). It also manages the global timeout task.
    fn update_state(self: Arc<Self>, results: &HashMap<ScanId, WakeupScanResult>) {
        let mut mapping = HashMap::new();
        for result in results.values() {
            let current = mapping.entry(result.service_id).or_insert(result.visibility_scope);
            // When aggregating visibility scopes, we want the most permissive one.
            // For example, Both Device A from family and Device B from Contact want to wake up us,
            // we need to be visible to Contact
            if result.visibility_scope > *current {
                *current = result.visibility_scope;
            }
        }

        let new_state = WakeupScanState { service_id_visibility_mapping: mapping };

        info!("Wakeup state updated: {new_state:?}");

        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut handle = self.active_timer_handle.lock().expect("Poisoned Wakeup timer handle");

        if new_state.service_id_visibility_mapping.is_empty() {
            if let Some(prev_handle) = handle.take() {
                prev_handle.abort();
            }
        } else if handle.is_none() {
            let self_clone = Arc::clone(&self);
            *handle = Some(tokio::spawn(async move {
                sleep(Duration::from_secs(MAX_TOTAL_ACTIVE_SECONDS)).await;
                // The global timer has expired; clear all results and reset the state.
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                self_clone.active_adv.lock().expect("Poisoned Wakeup adv results").clear();
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                let _ = self_clone
                    .active_timer_handle
                    .lock()
                    .expect("Poisoned Wakeup timer handle")
                    .take();

                if let Err(e) = self_clone.wakeup_state.send(WakeupScanState::default()) {
                    warn!("Failed to send wakeup scan clear: {e}");
                }
            }));
        }

        if let Err(e) = self.wakeup_state.send(new_state) {
            warn!("Failed to update wakeup state: {e}");
        }
    }
}

impl WakeupStateTrackerV2 {
    pub(super) fn new() -> Self {
        Self {
            inner: Arc::new(TrackerInner {
                wakeup_state: Default::default(),
                active_adv: Default::default(),
                active_timer_handle: Default::default(),
            }),
        }
    }

    pub(super) fn subscribe(&self) -> watch::Receiver<WakeupScanState> {
        self.inner.wakeup_state.subscribe()
    }

    pub(super) fn wakeup_adv_detected(
        &self,
        scan_id: ScanId,
        service_id: ServiceId,
        visibility_scope: VisibilityScope,
    ) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut results = self.inner.active_adv.lock().expect("Poisoned Wakeup adv results");
        let expiration_handle = self.inner.clone().setup_adv_timer(scan_id);

        // Insert the new result, replacing any existing one with the same scan_id.
        let new_result = WakeupScanResult { service_id, visibility_scope, expiration_handle };
        if let Some(old_result) = results.insert(scan_id, new_result) {
            // If we replaced an old result, abort its expiration timer.
            old_result.expiration_handle.abort();
        }

        self.inner.clone().update_state(&results);
    }

    pub(super) fn wakeup_adv_lost(&self, scan_id: ScanId) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut results = self.inner.active_adv.lock().expect("Poisoned Wakeup adv results");

        if let Some(result) = results.remove(&scan_id) {
            result.expiration_handle.abort();
            self.inner.clone().update_state(&results);
        }
    }

    /// Clears all state.
    ///
    /// This is called when Wakeup scanning is stopped. It removes all active advertisements,
    /// cancels any running timers, and notifies subscribers that the state is now empty.
    #[allow(dead_code)]
    pub(super) fn clear(&self) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut results = self.inner.active_adv.lock().expect("Poisoned Wakeup adv results");
        for result in results.values() {
            result.expiration_handle.abort();
        }
        results.clear();

        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        if let Some(handle) =
            self.inner.active_timer_handle.lock().expect("Poisoned Wakeup timer handle").take()
        {
            handle.abort();
        }

        if let Err(e) = self.inner.wakeup_state.send(WakeupScanState::default()) {
            warn!("Failed to send wakeup scan clear: {e}");
        }
    }
}
