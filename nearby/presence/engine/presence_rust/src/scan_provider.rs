// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

mod ble_scan_processor;
pub(crate) mod ble_scan_provider;

#[cfg(test)]
#[cfg(target_vendor = "apple")]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod ble_scan_provider_tests;

use crate::fused_discovery_engine::discovery_engine_request::{NearbyMedium, Priority};

/// [`ScanProvider`] Provides the uniformed scanning interface for BLE, WiFi etc.
#[cfg_attr(feature = "testing", mockall::automock)]
pub(crate) trait ScanProvider: 'static + Send {
    fn update(&self, priority: Priority);
}

/// [`ScanCallback`] returns [`ScanEvent`] to a caller.
#[cfg_attr(feature = "testing", mockall::automock)]
pub(crate) trait ScanCallback: Send + 'static {
    fn on_scan_event(&self, event: ScanEvent);
}

/// [`ScanEvent`] sent from a scan provider to the scan controller.
#[derive(Debug, Clone)]
pub(crate) enum ScanEvent {
    Discovered(Discovered),
    Lost(ScanId),
    RangingReport,
}

/// The ID to uniquely identity scan results.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Default)]
pub(crate) struct ScanId {
    pub(crate) id: u64,
}

/// Represent the connectable status of a remote device.
#[derive(Eq, Hash, PartialEq, Copy, Clone, Debug, Default)]
pub(crate) enum Connectable {
    #[default]
    UnConnectable,
    BleConnectable,
}

/// Represents the data of [`ScanEvent::Discovered`].
#[derive(Eq, Hash, PartialEq, Clone, Default, Debug)]
pub(crate) struct Discovered {
    pub(crate) scan_id: ScanId,
    pub(crate) medium: NearbyMedium,
    pub(crate) connectable: Connectable,
    pub(crate) peripheral_id: Vec<u8>,
    pub(crate) advertisement_contents: Vec<u8>,
}
