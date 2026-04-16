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

use crate::discovery_engine::DiscoveryEngine;
use crate::fused_discovery_engine::discovery_engine_request::DiscoveryEngineRequest;
use crate::fused_discovery_engine::{BleState, FusedDiscoveryEngine};
use crate::network_availability::NetworkAvailability;
use crate::presence_feature::PresenceFeature;
use crate::scan_controller::{DiscoveryEvent, ScanController, ScanControllerCallback};
use event_loop::EventLoop;

pub(crate) struct DiscoveryEngineImpl<F: PresenceFeature, N: NetworkAvailability> {
    event_processor: EventLoop<FusedDiscoveryEngine<F, N>>,
}

impl<F, N> Clone for DiscoveryEngineImpl<F, N>
where
    F: PresenceFeature,
    N: NetworkAvailability,
{
    fn clone(&self) -> Self {
        Self { event_processor: self.event_processor.clone() }
    }
}
impl<F, N> DiscoveryEngine<F, N> for DiscoveryEngineImpl<F, N>
where
    F: PresenceFeature,
    N: NetworkAvailability,
{
    fn new(
        engine_callback: Box<dyn crate::discovery_engine::DiscoveryEngineCallback>,
        feature: F,
        network_availability: N,
    ) -> Self {
        Self {
            event_processor: EventLoop::new(FusedDiscoveryEngine::new(
                engine_callback,
                feature,
                network_availability,
            )),
        }
    }

    fn set_request(&self, request: DiscoveryEngineRequest) {
        self.event_processor.post(DiscoveryEngineEvent::DiscoveryEngineRequest(request));
    }

    fn on_ble_states_changed(&self, ble_state: BleState) {
        self.event_processor.post(DiscoveryEngineEvent::BleState(ble_state));
    }
}

impl<F, N> ScanControllerCallback for DiscoveryEngineImpl<F, N>
where
    F: PresenceFeature,
    N: NetworkAvailability,
{
    fn on_scan_controller_event(&self, event: DiscoveryEvent) {
        self.event_processor.post(DiscoveryEngineEvent::DiscoveryEvent(Box::new(event)));
    }
}

impl<F, N> DiscoveryEngineImpl<F, N>
where
    F: PresenceFeature,
    N: NetworkAvailability,
{
    pub fn add_scan_controller(&self, controller: Box<dyn ScanController>) {
        self.event_processor.post(DiscoveryEngineEvent::ScanController(controller));
    }
}

pub(crate) enum DiscoveryEngineEvent {
    ScanController(Box<dyn ScanController>),
    DiscoveryEngineRequest(DiscoveryEngineRequest),
    BleState(crate::fused_discovery_engine::BleState),
    DiscoveryEvent(Box<DiscoveryEvent>),
}
