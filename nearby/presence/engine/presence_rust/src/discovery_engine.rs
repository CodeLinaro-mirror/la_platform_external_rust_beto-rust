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

use crate::fused_discovery_engine::discovery_engine_request::DiscoveryEngineRequest;
use crate::fused_discovery_engine::discovery_engine_result::DiscoveryEngineResult;
use crate::network_availability::NetworkAvailability;
use crate::presence_feature::PresenceFeature;

pub(crate) mod discovery_engine_impl;

#[cfg(test)]
#[cfg(target_vendor = "apple")]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod discovery_engine_test;

/// Interface for Presence Discovery Engine.
#[cfg_attr(feature = "testing", mockall::automock)]
pub trait DiscoveryEngine<F: PresenceFeature, N: NetworkAvailability>: Send + Sync {
    /// Returns an instance of [`DiscoveryEngine`].
    fn new(
        engine_callback: Box<dyn crate::discovery_engine::DiscoveryEngineCallback>,
        feature: F,
        network_availability: N,
    ) -> Self
    where
        Self: Sized;

    /// Sets the discovery request.
    fn set_request(&self, request: DiscoveryEngineRequest);

    /// Updates the BLE states.
    fn on_ble_states_changed(&self, ble_state: crate::fused_discovery_engine::BleState);
}

/// Callback to return the discovery results.
#[cfg_attr(feature = "testing", mockall::automock)]
pub trait DiscoveryEngineCallback: Send {
    /// Updates the discovery result.
    fn on_update(&self, result: DiscoveryEngineResult);

    /// Report a lost device.
    fn on_lost(&self, result: DiscoveryEngineResult);
}
