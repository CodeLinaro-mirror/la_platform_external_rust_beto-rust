// Copyright 2024 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Manages the state of Fast Initialization scanning.
//!
//! This module is responsible for tracking discovered Fast Init advertisements, aggregating their
//! data, and managing their lifecycle. It combines multiple scan results into a single,
// observable
//! `FastInitScanState` that can be used by other parts of the system.

use crate::broadcast::fast_init_scan::FastInitScanState;
use crate::discovery::fast_init_adv::DiscoveryType;
use crate::medium::{Rssi, ScanId};
use crate::{DeviceCapability, Proximity, ProximityInfo, RangingAccuracy, ServiceId};
use log::{info, warn};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::sleep;

/// The maximum duration a single detected Fast Init advertisement is considered active before it
/// expires.
pub(super) const FAST_INIT_EXPIRATION_SECONDS: u64 = 60 * 3;

/// The maximum total duration the Fast Init scan state will remain active.
///
/// This acts as a safety net to prevent the feature from running indefinitely. After this period,
/// the state is cleared, even if new advertisements are still being received.
pub(super) const MAX_TOTAL_ACTIVE_SECONDS: u64 = 60 * 10;

/// Tracks and aggregates Fast Init scan results from multiple advertisements into a single,
/// observable state.
///
/// This tracker is the central component for managing Fast Init scanning. It handles the detection,
/// aggregation, and expiration of advertisements, providing a unified `FastInitScanState` to its
/// subscribers.
#[derive(Default)]
pub(super) struct FastInitStateTracker {
    inner: Arc<TrackerInner>,
}

/// Holds the internal, shared state for the `FastInitStateTracker`.
#[derive(Default)]
struct TrackerInner {
    /// Broadcasts the current aggregated `FastInitScanState` to all subscribers.
    fast_init_scan_state: watch::Sender<FastInitScanState>,
    /// Stores the currently active Fast Init scan results, keyed by their `ScanId`.
    active_fast_init_results: Mutex<HashMap<ScanId, FastInitScanResult>>,
    /// A handle to the global timer that enforces `MAX_TOTAL_ACTIVE_SECONDS`.
    active_timer_handle: Mutex<Option<JoinHandle<()>>>,
}

impl TrackerInner {
    /// Spawns a task to handle the expiration of a single Fast Init advertisement.
    ///
    /// When the timer expires, the advertisement is removed from the active results, and the
    /// overall state is updated.
    fn setup_adv_timer(self: Arc<Self>, scan_id: ScanId) -> JoinHandle<()> {
        tokio::spawn(async move {
            sleep(Duration::from_secs(FAST_INIT_EXPIRATION_SECONDS)).await;
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let mut results = self.active_fast_init_results.lock().unwrap();
            if let Some(result) = results.remove(&scan_id) {
                // The advertisement has expired; abort its timer task and update the state.
                result.expiration_handle.abort();
                self.clone().update_state(&results);
            }
        })
    }

    /// Recalculates the aggregated `FastInitScanState`, notifies listeners, and manages the
    /// global timeout.
    ///
    /// This method is called whenever the set of active advertisements changes (i.e., an ad is
    /// detected, lost, or expires).
    fn update_state(self: Arc<Self>, results: &HashMap<ScanId, FastInitScanResult>) {
        let new_state = Self::calculate_aggregated_state(results);
        info!("Fast init state updated: {new_state:?}");

        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        let mut handle = self.active_timer_handle.lock().unwrap();
        match new_state {
            FastInitScanState::None => {
                // If there are no active advertisements, cancel the global timer.
                if let Some(prev_handle) = handle.take() {
                    prev_handle.abort();
                }
            }
            FastInitScanState::Detected { .. } => {
                // If advertisements are active, start the global timer if it's not already running.
                if handle.is_none() {
                    let self_clone = Arc::clone(&self);
                    *handle = Some(tokio::spawn(async move {
                        sleep(Duration::from_secs(MAX_TOTAL_ACTIVE_SECONDS)).await;
                        // The global timer has expired; clear all results and reset the state.
                        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                        #[allow(clippy::unwrap_used)]
                        self_clone.active_fast_init_results.lock().unwrap().clear();
                        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                        #[allow(clippy::unwrap_used)]
                        let _ = self_clone.active_timer_handle.lock().unwrap().take();
                        if let Err(e) =
                            self_clone.fast_init_scan_state.send(FastInitScanState::None)
                        {
                            warn!("Failed to send fast-init scan clear: {e}");
                        }
                    }));
                }
            }
        }

        // Notify subscribers of the new state.
        if let Err(e) = self.fast_init_scan_state.send(new_state) {
            warn!("Failed to update fast-init state: {e}");
        }
    }

    /// Calculates the aggregated `FastInitScanState` from all currently active scan results.
    ///
    /// The aggregation logic is as follows:
    /// - `discovery_type`: `Active` if any advertisement is active; otherwise, `Ambient`.
    /// - `active_services`: A map of all unique service ids.
    /// - `required_capabilities`: For each service_id, if any advertising device specifies no
    ///   requirements, the aggregated requirement is empty. Otherwise, it is the union of all
    ///   specified capabilities for that service_id.
    fn calculate_aggregated_state(
        results: &HashMap<ScanId, FastInitScanResult>,
    ) -> FastInitScanState {
        if results.is_empty() {
            return FastInitScanState::None;
        }

        let mut active_services = HashMap::new();
        let discovery_type =
            if results.values().any(|result| result.discovery_type == DiscoveryType::Active) {
                DiscoveryType::Active
            } else {
                DiscoveryType::Ambient
            };

        let all_service_ids: HashSet<_> =
            results.values().flat_map(|result| result.service_ids.clone()).collect();

        for service_id in all_service_ids {
            // If any device advertising this service_id has no capability requirements, then the
            // aggregated requirement is also none.
            let required_capabilities = if results.values().any(|result| {
                result.service_ids.contains(&service_id) && result.required_capabilities.is_empty()
            }) {
                HashSet::new()
            } else {
                // Otherwise, aggregate all specified requirements for this service_id.
                results
                    .values()
                    .filter(|result| result.service_ids.contains(&service_id))
                    .flat_map(|result| result.required_capabilities.clone())
                    .collect()
            };
            let _ = active_services.insert(service_id, (required_capabilities, None));
        }
        FastInitScanState::Detected { discovery_type, active_services }
    }
}

impl FastInitStateTracker {
    /// Creates a new `FastInitStateTracker`.
    pub(super) fn new() -> Self {
        Self {
            inner: Arc::new(TrackerInner {
                fast_init_scan_state: Default::default(),
                active_fast_init_results: Default::default(),
                active_timer_handle: Default::default(),
            }),
        }
    }

    /// Processes a newly detected Fast Init advertisement.
    ///
    /// This adds the advertisement to the set of active results and triggers a state update.
    /// If an advertisement with the same `ScanId` already exists, it is replaced.
    pub(super) fn fast_init_adv_detected(
        &self,
        scan_id: ScanId,
        service_ids: HashSet<ServiceId>,
        discovery_type: DiscoveryType,
        required_capabilities: HashSet<DeviceCapability>,
    ) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut results =
            self.inner.active_fast_init_results.lock().expect("Poisoned FAST init results");
        let expiration_handle = self.inner.clone().setup_adv_timer(scan_id);

        // Insert the new result, replacing any existing one with the same scan_id.
        let new_result = FastInitScanResult {
            service_ids,
            discovery_type,
            required_capabilities,
            expiration_handle,
        };
        if let Some(old_result) = results.insert(scan_id, new_result) {
            // If we replaced an old result, abort its expiration timer.
            old_result.expiration_handle.abort();
        }

        self.inner.clone().update_state(&results);
    }

    /// Processes a lost Fast Init advertisement.
    ///
    /// This removes the advertisement from the active results and triggers a state update.
    pub(super) fn fast_init_adv_lost(&self, scan_id: ScanId) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut results =
            self.inner.active_fast_init_results.lock().expect("Poisoned FAST init results");
        if let Some(result) = results.remove(&scan_id) {
            result.expiration_handle.abort();
            self.inner.clone().update_state(&results);
        }
    }

    pub(crate) fn rssi_reported(&self, scan_id: ScanId, rssi: Rssi) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let results =
            self.inner.active_fast_init_results.lock().expect("Poisoned FAST init results");
        if let Some(result) = results.get(&scan_id) {
            // A simple algorithm to decide if the device is nearby.
            let proximity = match rssi {
                Rssi::Ble(rssi) => match rssi {
                    ..=-90 => Proximity::Long,
                    -89..=-80 => Proximity::Far,
                    -79..=-60 => Proximity::Close,
                    -59.. => Proximity::WithInReach,
                },
                Rssi::Wifi(_) => {
                    todo!("WIFI RSSI not implemented")
                }
            };
            let _ = self.inner.fast_init_scan_state.send_if_modified(|m| match m {
                FastInitScanState::None => false,
                FastInitScanState::Detected { active_services, .. } => {
                    let mut changed = false;
                    for (service_id, (_, proximity_info)) in active_services.iter_mut() {
                        if result.service_ids.contains(service_id) {
                            let new_proximity_info =
                                ProximityInfo { proximity, accuracy: RangingAccuracy::Low };
                            if *proximity_info != Some(new_proximity_info) {
                                *proximity_info = Some(new_proximity_info);
                                changed = true;
                            }
                        }
                    }
                    changed
                }
            });
        }
    }

    /// Subscribes to changes in the `FastInitScanState`.
    ///
    /// Returns a `watch::Receiver` that will be notified whenever the aggregated state changes.
    pub(super) fn subscribe(&self) -> watch::Receiver<FastInitScanState> {
        self.inner.fast_init_scan_state.subscribe()
    }

    /// Clears the state of the tracker.
    ///
    /// This is called when Fast Init scanning is stopped. It removes all active advertisements,
    /// cancels any running timers, and notifies subscribers that the state is now `None`.
    pub(super) fn clear(&self) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        self.inner.active_fast_init_results.lock().expect("Poisoned FAST init results").clear();
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        if let Some(handle) =
            self.inner.active_timer_handle.lock().expect("active timer handle lock poisoned").take()
        {
            handle.abort();
        }
        if let Err(e) = self.inner.fast_init_scan_state.send(FastInitScanState::None) {
            warn!("Failed to send fast-init scan clear: {e}");
        }
    }
}

/// Represents the parsed data from a single Fast Init advertisement.
#[derive(Debug)]
struct FastInitScanResult {
    /// The set of service ids advertised.
    service_ids: HashSet<ServiceId>,
    /// The type of discovery advertised.
    discovery_type: DiscoveryType,
    /// The set of capabilities required by the advertiser.
    required_capabilities: HashSet<DeviceCapability>,
    /// A handle to the task that will expire this result.
    expiration_handle: JoinHandle<()>,
}
