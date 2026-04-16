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

pub(crate) mod device_state;
/// Discovery Request to Engine.
pub mod discovery_engine_request;
/// Discovery Engine result.
pub mod discovery_engine_result;
/// Module to generate endpoint IDs.
pub mod endpoint_id;
/// Defines the Endpoint info.
pub mod endpoint_info;

use crate::fused_discovery_engine::device_state::{
    ConnectionInfo, ConnectivityInfo, UwbRangingState,
};
use device_state::{DedupId, DeviceId, DeviceRequestState, DeviceState, DiscoveredDeviceInfo};
use discovery_engine_request::{DiscoveryEngineRequest, NearbyMedium};
use discovery_engine_result::DiscoveryEngineResult;
use std::cmp::{max, PartialEq};

use crate::discovery_engine::discovery_engine_impl::DiscoveryEngineEvent;
use crate::discovery_engine::DiscoveryEngineCallback;
use crate::endpoint_info_ffi::endpoint_info_insert;
use crate::fused_discovery_engine::discovery_engine_request::{Medium, Priority};
use crate::network_availability::NetworkAvailability;
use crate::presence_feature::PresenceFeature;
use crate::scan_controller::{DiscoveryEvent, ScanController, ScanOptions};
use event_loop::{EventProcessor, ProcessOutput};
use std::collections::HashMap;
use std::future::Future;

/// FusedDiscoveryEngine aggregates results from Controllers for discovery, connection, and ranging.
/// Device discovery is a multistage filtering process:
///   * A device is first "discovered" by `ScanProvider` with UUID etc. and sent to
///     [`ScanController`].
///   * The device is filtered by [`ScanController`] with credentials. If matching a credential, the
///     device is sent to [`FusedDiscoveryEngine`] through [`Self::on_discovered()`].
///   * The device is further filtered by [`FusedDiscoveryEngine`] by the [`DiscoveryEngineRequest`]
///     set by [`Self::on_set_request()`].
///   * If filtering succeeds, [`FusedDiscoveryEngine`] reports the device in the discovery result
///     through [`Self::report_device_update()`].
///
/// Filtering in [`FusedDiscoveryEngine`] may involve multiple steps including connection and
/// ranging. The intermediate filtering results and states between each step is tracked by
/// [`Self::device_states`].
pub(crate) struct FusedDiscoveryEngine<F: PresenceFeature, N: NetworkAvailability> {
    /// Discovery request to filter inputs from `ScanController`.
    discovery_engine_request: DiscoveryEngineRequest,

    /// callback to report discovery.
    engine_callback: Box<dyn DiscoveryEngineCallback>,

    /// Track the intermediate results and states for discovery, connection, and ranging.
    device_states: HashMap<DeviceId, DeviceState>,
    connectivity_infos: HashMap<DedupId, Vec<ConnectivityInfo>>,
    ranging_states: HashMap<DedupId, UwbRangingState>,

    /// Track the operational environment of screen and medium status.
    ble_state: BleState,
    screen_on: bool,
    support_uwb: bool,
    network_availability: N,

    // TODO: investigate PH support in Rust and use the idiomatic way to config from the
    //               server.
    /// Configuration by external flags.
    presence_feature: F,
    /// Hook to `ScanController`.
    scan_controller: Option<Box<dyn ScanController>>,
}

impl<F, N> EventProcessor for FusedDiscoveryEngine<F, N>
where
    F: PresenceFeature,
    N: NetworkAvailability,
{
    type Event = DiscoveryEngineEvent;

    async fn process(
        &mut self,
        event: impl Future<Output = Option<Self::Event>> + Send,
    ) -> ProcessOutput {
        match event.await {
            None => ProcessOutput::Stop,
            Some(DiscoveryEngineEvent::ScanController(controller)) => {
                self.scan_controller = Some(controller);
                ProcessOutput::Continue
            }
            Some(DiscoveryEngineEvent::DiscoveryEngineRequest(request)) => {
                self.on_set_request(request);
                ProcessOutput::Continue
            }
            Some(DiscoveryEngineEvent::BleState(ble_state)) => {
                self.on_ble_states_changed(ble_state);
                ProcessOutput::Continue
            }
            Some(DiscoveryEngineEvent::DiscoveryEvent(discovery_event)) => {
                self.on_scan_controller_event(*discovery_event);
                ProcessOutput::Continue
            }
        }
    }
}

impl<F, N> FusedDiscoveryEngine<F, N>
where
    F: PresenceFeature,
    N: NetworkAvailability,
{
    pub fn new(
        engine_callback: Box<dyn DiscoveryEngineCallback>,
        presence_feature: F,
        network_availability: N,
    ) -> Self {
        Self {
            // Initialized as an empty request.
            discovery_engine_request: DiscoveryEngineRequest::default(),
            engine_callback,
            device_states: HashMap::new(),
            connectivity_infos: HashMap::new(),
            ranging_states: HashMap::new(),
            screen_on: false,
            ble_state: BleState::Off,
            support_uwb: false,
            network_availability,
            presence_feature,
            scan_controller: None,
        }
    }

    pub fn add_scan_controller(&mut self, scan_controller: Box<dyn ScanController>) {
        self.scan_controller = Some(scan_controller);
    }

    pub fn on_set_request(&mut self, request: DiscoveryEngineRequest) {
        if request == self.discovery_engine_request {
            return;
        }
        // TODO: add performance tracker.
        self.on_request_changed(request);
    }

    /// Update the `discovery_engine_request` with the `request`.
    /// Also update each `DeviceRequestState` in `device_states`, and update `ScanController` with
    /// the new `ScanOptions`.
    /// If the updated `discovery_engine_request` matches devices in `device_states`, report them
    /// in discovery results.
    fn on_request_changed(&mut self, request: DiscoveryEngineRequest) {
        let device_ids = self.device_states.keys().cloned().collect::<Vec<DeviceId>>();
        for device_id in device_ids {
            if let Some(device_state) = self.device_states.get_mut(&device_id) {
                let new_request_state = Self::get_request_state(
                    &request,
                    &device_state.discovered_device_info,
                    self.support_uwb,
                );
                // Transitioning the `device_state.device_request_state` to the `new_request_state`
                // triggers actions of start/stop [scan | connection | ranging], and/or report
                // [discovery | lost]. There are total six transitions when each of the three
                // states transitions to the other two. The implementation below covers parts of
                // them by following the current Kotlin codes.
                // TODO: add unit-tests when on_discovery, on_lost() is hooked.
                // TODO: add unit-tests when connection and ranging controllers are hooked.
                if device_state.device_request_state != new_request_state {
                    device_state.device_request_state = new_request_state;
                    match new_request_state {
                        DeviceRequestState::NotRequested => self.on_not_requested(device_id),
                        DeviceRequestState::RequestedNoUwb => self.on_request_no_uwb(device_id),
                        DeviceRequestState::RequestedUwb => self.on_request_uwb(device_id),
                    }
                }
            }
        }
        self.discovery_engine_request = request;
        self.update_sensor_fusion();
        self.update_scan();
    }

    /// Process the device with `device_id` for `DeviceRequestState::NotRequested`.
    fn on_not_requested(&mut self, device_id: DeviceId) {
        if let Some(device_state) = self.device_states.get(&device_id) {
            let dedup_id = device_state.dedup_id;
            self.disable_uwb_if_not_requested(dedup_id);
            self.disconnect_if_not_requested(dedup_id);
            self.on_lost(device_id);
        }
    }

    /// Process the device with `device_id` for `DeviceRequestState::RequestedNoUwb`.
    fn on_request_no_uwb(&mut self, device_id: DeviceId) {
        if let Some(device_state) = self.device_states.get(&device_id) {
            let dedup_id = device_state.dedup_id;
            self.disable_uwb_if_not_requested(dedup_id);
            self.report_discovery(device_id);
        }
    }

    /// Process the device with `device_id` for `DeviceRequestState::RequestedUwb`.
    fn on_request_uwb(&mut self, device_id: DeviceId) {
        if let Some(device_state) = self.device_states.get_mut(&device_id) {
            let dedup_id = device_state.dedup_id;
            let should_start_uwb = if let Some(ranging_state) = self.ranging_states.get(&dedup_id) {
                *ranging_state != UwbRangingState::Ranging && self.screen_on
            } else {
                false
            };
            let support_gatt = if let Some(connection_info) =
                device_state.discovered_device_info.connection_info.as_ref()
            {
                matches!(*connection_info, ConnectionInfo::Gatt(..))
            } else {
                false
            };
            // delay reporting discovery if UWB is needed and GATT is supported.
            // Otherwise, report discovery now.
            if should_start_uwb && support_gatt {
                device_state.report_discovery_after_gatt_releasing = true;
            } else {
                self.report_discovery(device_id);
            }
            if should_start_uwb {
                self.start_uwb_oob(dedup_id);
            }
        }
    }

    fn on_scan_controller_event(&mut self, scan_event: DiscoveryEvent) {
        match scan_event {
            DiscoveryEvent::Discovered(id, device_info) => {
                let dedup_id = Self::get_dedup_id(id, &device_info);
                self.on_discovered(id, device_info, dedup_id);
            }
            DiscoveryEvent::Updated(id, device_info) => {
                self.report_device_update((id, device_info).into());
            }
            DiscoveryEvent::Lost(id) => {
                self.on_lost(id);
            }
        }
    }

    /// Report a discovered device to `DiscoveryClientMultiplexer`.
    /// It is possible to report the same device multiple times, and duplication will be handled by
    /// `DiscoveryClientMultiplexer`.
    fn report_discovery(&mut self, device_id: DeviceId) {
        if let Some(device_state) = self.device_states.get_mut(&device_id) {
            let discovered_device_info = device_state.discovered_device_info.clone();
            // Allow `on_lost()` to report lost after `discovery_reported` setting to true.
            device_state.discovery_reported = true;
            self.report_device_update((device_id, discovered_device_info).into());
        }
    }

    // TODO: hook to the `DiscoveryClientMultiplexer`.
    fn report_device_update(&mut self, result: DiscoveryEngineResult) {
        endpoint_info_insert(
            result.presence_device.endpoint_id.clone(),
            result.presence_device.endpoint_info.clone(),
        );
        self.engine_callback.on_update(result);
    }

    /// Update scan in `ScanController`.
    /// This can be triggered by various state change: `discovery_engine_request`, `screen_on`,
    /// `ble_state` etc and will re-compute the `ScanOptions` for `ScanController`.
    fn update_scan(&mut self) {
        let mut enabled_mediums = Vec::new();
        if self.discovery_engine_request.discovery_mediums.contains(&Medium::Ble)
            && self.ble_state != BleState::Off
        {
            enabled_mediums.push(NearbyMedium::Ble);
        };
        if self.discovery_engine_request.discovery_mediums.contains(&Medium::WiFiLan)
            && self.network_availability.is_network_available()
        {
            enabled_mediums.push(NearbyMedium::Lan);
        };
        let priority = Self::get_priority(
            &self.presence_feature,
            self.discovery_engine_request.priority,
            self.screen_on,
        );
        let scan_options = ScanOptions::new(priority, enabled_mediums);
        if let Some(scan_controller) = self.scan_controller.as_mut() {
            scan_controller.update_scan(scan_options);
        }
    }

    fn get_priority(presence_feature: &F, request_priority: Priority, screen_on: bool) -> Priority {
        if screen_on {
            request_priority
        } else {
            let priority = if presence_feature.enable_screen_off_scanning() {
                Priority::LowLatency
            } else {
                Priority::Passive
            };
            max(priority, request_priority)
        }
    }

    /// Receive a discovered device from `ScanController` including its `device_id`,
    /// `discovered_device_info` and `dedup_id`.
    /// The discovered device is added into `device_states` and filtered by
    /// `discovery_engine_request`.
    /// If filtering succeeds, the device is reported through `report_discovery()`.
    /// If filtering fails, the device is still added to `device_states` and may succeed in
    /// filtering by updated `discovery_engine_request` later.
    fn on_discovered(
        &mut self,
        device_id: DeviceId,
        discovered_device_info: DiscoveredDeviceInfo,
        dedup_id: DedupId,
    ) {
        let request_state = Self::get_request_state(
            &self.discovery_engine_request,
            &discovered_device_info,
            self.support_uwb,
        );
        let device_state =
            DeviceState::new(device_id, dedup_id, discovered_device_info, request_state);
        let _ = self.device_states.insert(device_id, device_state);
        match request_state {
            DeviceRequestState::RequestedNoUwb => self.report_discovery(device_id),
            DeviceRequestState::RequestedUwb => self.on_request_uwb(device_id),
            DeviceRequestState::NotRequested => {
                /* Only cache the discovered device for future matching with updated request. */
            }
        }
        self.update_sensor_fusion();
    }

    /// Return a `DeviceRequestState` by matching `discovered_device_info` with `request`,
    /// conditioned by `support_uwb`.
    fn get_request_state(
        request: &DiscoveryEngineRequest,
        discovered_device_info: &DiscoveredDeviceInfo,
        support_uwb: bool,
    ) -> DeviceRequestState {
        DeviceRequestState::new(request, discovered_device_info, support_uwb)
    }

    fn on_ble_states_changed(&mut self, ble_state: BleState) {
        self.ble_state = ble_state;
        self.update_scan();
    }

    fn on_screen_on_off(&mut self, screen_on: bool) {
        self.screen_on = screen_on;

        self.update_uwb_oob(screen_on);
        self.update_scan();
    }

    /// On WiFi network change.
    fn on_network_availability_changed(&mut self, network_availability: N) {
        let old_availability = self.network_availability.is_network_available();
        self.network_availability = network_availability;
        if self.network_availability.is_network_available() != old_availability {
            // Depending on the availability change, we either enable or disable MDNS discovery.
            self.update_scan();
        }
    }

    fn on_lost(&mut self, device_id: DeviceId) {
        if let Some(device_state) = self.device_states.get(&device_id) {
            // Report lost only when the device discovery has been reported.
            if device_state.discovery_reported {
                let device_info = device_state.discovered_device_info.clone();
                self.engine_callback.on_lost((device_id, device_info).into());
            }
        }
    }

    fn get_dedup_id(device_id: DeviceId, _discovery_info: &DiscoveredDeviceInfo) -> DedupId {
        device_id
    }

    fn update_sensor_fusion(&mut self) {}

    fn start_uwb_oob(&mut self, _dedup_id: DedupId) {}

    fn update_uwb_oob(&mut self, _screen_on: bool) {}

    fn disable_uwb_if_not_requested(&mut self, _dedup_id: DedupId) {}

    fn disconnect_if_not_requested(&mut self, _device_id: DeviceId) {}
}

/// Represent a device's BLE status.
#[derive(PartialEq)]
pub enum BleState {
    /// BLE is completely turned off.
    Off,
    /// BLE only supports scanning (to preserve privacy).
    ScanOnly,
    /// BLE supports both scanning and broadcasting.
    On,
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod discovery_engine_request_tests;
#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod fused_discovery_engine_tests;

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod device_state_tests;
#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod discovery_engine_result_tests;
