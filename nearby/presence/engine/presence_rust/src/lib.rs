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

//! presence_rust crate contains the core rust logic of Presence Engine.

use crate::discovery_engine::{DiscoveryEngine, DiscoveryEngineCallback};
use crate::fused_discovery_engine::discovery_engine_request::NearbyMedium;
use crate::presence_feature::PresenceFeature;
use crate::scan_controller::scan_controller_impl::ScanControllerImpl;
use crate::scan_controller::ScanController;
use crate::scan_provider::ble_scan_provider::BleScanProvider;
use ble::Ble;
use network_availability::NetworkAvailability;

/// Discovery Engine module provides Presence discovery functions.
pub mod discovery_engine;
/// API to retrieve Endpoint Info.
#[allow(unsafe_code)]
pub mod endpoint_info_ffi;
/// Discovery Engine APIs.
#[allow(dead_code)]
pub mod fused_discovery_engine;
/// Module to config network availability.
pub mod network_availability;
/// Module to config Presence features.
pub mod presence_feature;
#[allow(dead_code)]
mod scan_controller;
#[allow(dead_code)]
mod scan_provider;

/// Returns the [`DiscoveryEngine`].
/// This helps to hide the Engine implementation.
pub fn get_discovery_engine<F, N>(
    engine_callback: Box<dyn DiscoveryEngineCallback>,
    ble: Ble,
    feature: F,
    network_availability: N,
) -> Box<dyn DiscoveryEngine<F, N>>
where
    F: PresenceFeature,
    N: NetworkAvailability,
{
    let engine = crate::discovery_engine::discovery_engine_impl::DiscoveryEngineImpl::new(
        engine_callback,
        feature,
        network_availability,
    );
    let scan_controller = ScanControllerImpl::new(Box::new(engine.clone()));
    engine.add_scan_controller(Box::new(scan_controller.clone()));

    let scan_provider = BleScanProvider::new(ble, scan_controller.clone());
    scan_controller.add_provider(NearbyMedium::Ble, Box::new(scan_provider));
    Box::new(engine)
}
