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

use crate::broadcast::fast_init_scan::FastInitScanState;

use crate::discovery::engine::device_state::DeviceStateTracker;
use crate::discovery::engine::fast_init_state::FastInitStateTracker;
use crate::discovery::engine::ScanRequest;
use crate::discovery::fast_init_adv::DiscoveryType;
use crate::discovery::{DeviceUniqueId, DiscoveredDeviceInfo, DiscoveryEnginePriority};
use crate::medium::{MediumScanPriority, Rssi, ScanId, ScanMedium, ScanResult};
use crate::system_state::ScreenState;
use common::data_elements::{CoreDataElement, DeviceCapability};
use identity_codec::api::Codec;
use log::{info, warn};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, watch};

const BACKGROUND_SCAN_MEDIUMS: [ScanMedium; 2] = [ScanMedium::Ble, ScanMedium::Mdns];

/// Manages the state of the discovery engine.
///
/// This struct is the central authority for discovery state. It tracks the discovery priority,
/// screen state, and the set of discovered devices (via `DeviceStateTracker`). It is also
/// responsible for calculating the appropriate scan parameters and issuing scan requests to the
/// `MediumManager`.
pub(super) struct StateManager {
    device_state_tracker: DeviceStateTracker,
    screen_state: ScreenState,
    priority: DiscoveryEnginePriority,
    fast_init_scan_enabled: bool,
    fast_init_state_tracker: FastInitStateTracker,
    rssi_senders: HashMap<DeviceUniqueId, mpsc::Sender<Rssi>>,
    supported_scan_mediums: HashSet<ScanMedium>,
    scan_request: ScanRequest,
}

impl StateManager {
    pub(super) fn new(
        identity_codec: Arc<dyn Codec>,

        supported_scan_mediums: HashSet<ScanMedium>,
    ) -> Self {
        Self {
            device_state_tracker: DeviceStateTracker::new(identity_codec.clone()),
            screen_state: Default::default(),
            priority: DiscoveryEnginePriority::Off,
            fast_init_scan_enabled: false,
            fast_init_state_tracker: FastInitStateTracker::new(),
            rssi_senders: Default::default(),
            supported_scan_mediums,
            scan_request: Default::default(),
        }
    }

    /// Returns a receiver for the current list of discovered devices.
    pub(super) fn subscribe_to_device_report(
        &self,
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>> {
        self.device_state_tracker.subscribe()
    }

    /// Returns a receiver for the current state of fast init scan.
    pub(super) fn subscribe_to_fast_init_scan_state(&self) -> watch::Receiver<FastInitScanState> {
        self.fast_init_state_tracker.subscribe()
    }

    /// Returns a receiver for RSSI updates for the given device.
    pub(super) fn subscribe_to_rssi_report(
        &mut self,
        device_unique_id: DeviceUniqueId,
    ) -> Option<mpsc::Receiver<Rssi>> {
        if !self.device_state_tracker.has_device(&device_unique_id) {
            return None;
        }
        let (rssi_sender, rssi_receiver) = mpsc::channel::<Rssi>(1);
        let _ = self.rssi_senders.insert(device_unique_id, rssi_sender);
        Some(rssi_receiver)
    }

    /// Sets the discovery priority.
    ///
    /// This may result in a new scan request being issued.
    pub(super) fn set_priority(
        &mut self,
        priority: DiscoveryEnginePriority,
    ) -> Option<ScanRequest> {
        if self.priority == priority {
            return None;
        }
        self.priority = priority;
        self.calc_request()
    }

    /// Updates the screen state.
    ///
    /// This may result in a new scan request being issued.
    pub(super) fn screen_state_changed(
        &mut self,
        _screen_state: ScreenState,
    ) -> Option<ScanRequest> {
        if self.screen_state == _screen_state {
            return None;
        }
        self.screen_state = _screen_state;
        self.calc_request()
    }

    /// Called when a device is discovered.
    ///
    /// This can be either a standard presence advertisement or a control advertisement (e.g. for
    /// Fast Init). Standard advertisements are processed by the `DeviceStateTracker`, while control
    /// advertisements are handled separately.
    pub(super) fn on_discovered(&mut self, scan_id: ScanId, scan_result: ScanResult) {
        if let Some(data_elements) =
            self.device_state_tracker.device_info_discovered(scan_id, scan_result)
        {
            self.process_control_advertisement(scan_id, data_elements);
        }
    }

    /// Called when a device is lost. This event is reported to both the `FastInitStateTracker`
    /// and the `DeviceStateTracker` to handle both types of advertisements.
    pub(super) fn on_lost(&mut self, scan_id: ScanId) {
        self.fast_init_state_tracker.fast_init_adv_lost(scan_id);
        self.device_state_tracker.device_info_lost(scan_id);
    }

    /// Called when the RSSI of a discovered device changes.
    pub(super) fn on_rssi_update(&mut self, scan_id: ScanId, rssi: Rssi) {
        self.fast_init_state_tracker.rssi_reported(scan_id, rssi);
        if let Some(device_unique_id) = self.device_state_tracker.get_device_id(scan_id) {
            if let Some(sender) = self.rssi_senders.get_mut(&device_unique_id) {
                if let Err(e) = sender.try_send(rssi) {
                    match e {
                        TrySendError::Full(_) => {
                            warn!("RSSI queue is full, drop the latest value.");
                        }
                        TrySendError::Closed(_) => {
                            warn!("RSSI queue is closed, drop the sender.");
                            let _ = self.rssi_senders.remove(&device_unique_id);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn enable_fast_init_scan(&mut self) -> Option<ScanRequest> {
        if self.fast_init_scan_enabled {
            return None;
        }
        self.fast_init_scan_enabled = true;
        self.calc_request()
    }

    pub(super) fn disable_fast_init_scan(&mut self) -> Option<ScanRequest> {
        if !self.fast_init_scan_enabled {
            return None;
        }
        self.fast_init_scan_enabled = false;
        self.fast_init_state_tracker.clear();
        self.calc_request()
    }

    /// Called when discovery credentials have been refreshed.
    ///
    /// This triggers a check in the `DeviceStateTracker` to remove any devices that are no longer
    /// discoverable with the new credentials.
    pub(super) fn on_discovery_credential_refresh(&mut self) {
        self.device_state_tracker.discovery_credential_refresh();
    }

    fn calc_request(&mut self) -> Option<ScanRequest> {
        let new_request = {
            if self.screen_state != ScreenState::Unlocked {
                ScanRequest::default()
            } else {
                match self.priority {
                    DiscoveryEnginePriority::Off => {
                        if self.fast_init_scan_enabled {
                            // Even if we don't have any discovery request, we need to scan for Fast Init
                            ScanRequest {
                                priority: MediumScanPriority::Active,
                                mediums: HashSet::from_iter([ScanMedium::Ble]),
                            }
                        } else {
                            ScanRequest::default()
                        }
                    }
                    DiscoveryEnginePriority::Passive => ScanRequest {
                        priority: MediumScanPriority::Passive,
                        mediums: HashSet::from_iter(BACKGROUND_SCAN_MEDIUMS.iter().copied()),
                    },
                    DiscoveryEnginePriority::Ambient => ScanRequest {
                        priority: MediumScanPriority::Active,
                        mediums: HashSet::from_iter(BACKGROUND_SCAN_MEDIUMS.iter().copied()),
                    },

                    DiscoveryEnginePriority::Active => ScanRequest {
                        priority: MediumScanPriority::Active,
                        mediums: HashSet::from_iter(self.supported_scan_mediums.iter().copied()),
                    },
                }
            }
        };
        if new_request == self.scan_request {
            return None;
        }
        self.scan_request = new_request.clone();
        Some(new_request)
    }

    /// Parses and processes a control advertisement.
    ///
    /// Control advertisements are not for discovering devices but for sending commands to the
    /// discovery engine. Currently, the only supported control advertisement is for Fast Init.
    ///
    /// A valid Fast Init control advertisement must contain:
    /// - Service IDs (`ServiceId`)
    /// - Device requirements (`DeviceCapability`)
    /// - A discovery type (`DiscoveryType`)
    fn process_control_advertisement(&self, scan_id: ScanId, data_elements: Vec<CoreDataElement>) {
        // Right now, we only have one type of control adv: Fast Init, which comes with
        // requirements DE.
        let mut requirements: Option<HashSet<DeviceCapability>> = None;
        let mut service_ids = HashSet::new();
        let mut discovery_type: Option<DiscoveryType> = None;
        for data_element in data_elements {
            match data_element {
                CoreDataElement::ServiceIds(ids) => {
                    service_ids.extend(ids);
                }
                CoreDataElement::Requirements(capabilities) => {
                    requirements = Some(HashSet::from_iter(capabilities));
                }
                CoreDataElement::DiscoveryType(adv_type) => {
                    discovery_type = Some(adv_type);
                }
                _ => {
                    // Any other data element type is not expected in a Fast Init control
                    // advertisement, so we treat the advertisement as invalid.
                    return;
                }
            }
        }
        if service_ids.is_empty() {
            // Fast init must specify which service id it wants to trigger.
            return;
        }
        // Also, the adv must specify have a requirements DE and discovery type DE.
        if let (Some(requirements), Some(discovery_type)) = (requirements, discovery_type) {
            info!("Fast Init detected: {service_ids:?}, {discovery_type:?} {requirements:?}");
            self.fast_init_state_tracker.fast_init_adv_detected(
                scan_id,
                service_ids,
                discovery_type,
                requirements,
            )
        }
    }
}
