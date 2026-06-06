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

use crate::fused_discovery_engine::device_state::{DeviceId, DiscoveredDeviceInfo};
use crate::fused_discovery_engine::discovery_engine_request::{NearbyMedium, Priority};
use crate::scan_controller::discovery_credential::DiscoveryCredential;
use crate::scan_provider::ScanProvider;

/// `SCanController` controls scanners (BLE, Wifi etc) and decodes scan results.
#[cfg_attr(feature = "testing", mockall::automock)]
pub(crate) trait ScanController: Send + Sync + 'static {
    /// Returns a [`ScanController`]. Takes a [`ScanControllerCallback`] to return scan results.
    fn new(callback: Box<dyn ScanControllerCallback>) -> Self
    where
        Self: Sized;
    /// Adds a [`ScanProvider`] for the [`NearbyMedium`].
    fn add_provider(&self, medium: NearbyMedium, provider: Box<dyn ScanProvider>);

    /// Updates the scan with the [`ScanOptions`].
    fn update_scan(&self, scan_options: ScanOptions);

    /// Updates the [`DiscoveryCredential`]s for decoding Presence advertisements.
    fn update_credentials(&self, credentials: Vec<DiscoveryCredential>);
}

#[cfg_attr(feature = "testing", mockall::automock)]
pub(crate) trait ScanControllerCallback: Send + 'static {
    fn on_scan_controller_event(&self, event: DiscoveryEvent);
}

/// Options used by fused_discovery_engine to control the scan process.
#[derive(PartialEq, Debug, Default, Clone)]
pub(crate) struct ScanOptions {
    pub(crate) priority: Priority,
    pub(crate) mediums: Vec<NearbyMedium>,
    // TODO: Pass WorkSource opaque to platform.
}

impl ScanOptions {
    pub(crate) fn new(priority: Priority, mediums: Vec<NearbyMedium>) -> Self {
        Self { priority, mediums }
    }
}

/// [`DiscoveryEvent`] sent from the scan controller to the fused Engine.
#[derive(PartialEq, Clone, Debug)]
pub(crate) enum DiscoveryEvent {
    /// The remote device is discovered when its advertisement is first received.
    Discovered(DeviceId, DiscoveredDeviceInfo),
    /// The remote device is updated by subsequent advertisements.
    Updated(DeviceId, DiscoveredDeviceInfo),
    /// The remote device is lost because it is moving away and out of range or stops broadcasting.
    Lost(DeviceId),
}

mod adv_decoder;
mod decode_error;
pub(crate) mod discovery_credential;
pub(crate) mod scan_controller_impl;

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod scan_controller_test;
#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod v0_adv_decoder_tests;
#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod v1_adv_decoder_tests;
