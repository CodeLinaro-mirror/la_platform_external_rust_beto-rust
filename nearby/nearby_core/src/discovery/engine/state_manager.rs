// Copyright 2026 Google LLC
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

use crate::discovery::engine::ScanRequest;
use crate::discovery::{
    DeviceUniqueId, DiscoveredDeviceInfo, DiscoveryEnginePriority, Result as DiscoveryResult,
};
use crate::medium::{MediumScanPriority, ScanEvent, ScanId, ScanMedium};
use crate::service_registration::wakeup_scan::WakeupScanState;
use crate::system_state::ScreenState;

use identity_codec::api::Codec;
use log::debug;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::watch;

use super::device_state::DeviceStateTracker;
use super::wakeup_state::WakeupStateTracker;
use super::DiscoveryEngineStateManager;

const BACKGROUND_SCAN_MEDIUMS: [ScanMedium; 2] = [ScanMedium::Ble, ScanMedium::Mdns];

/// An implementation of `DiscoveryEngineStateManager`
pub(crate) struct DiscoveryEngineStateManagerImpl {
    device_state_tracker: DeviceStateTracker,
    screen_state: ScreenState,
    priority: DiscoveryEnginePriority,
    wakeup_scan_enabled: bool,
    wakeup_state_tracker: WakeupStateTracker,
    supported_scan_mediums: HashSet<ScanMedium>,
    fixed_identity_hashes: Vec<identity_codec::api::FixedIdentityHash>,
    scan_request: ScanRequest,
    migration_session_id_sender:
        tokio::sync::broadcast::Sender<([u8; 7], Option<crate::medium::ScannedConnectionInfo>)>,
}

impl DiscoveryEngineStateManagerImpl {
    pub(crate) fn new(
        identity_codec: Arc<dyn Codec>,
        supported_scan_mediums: HashSet<ScanMedium>,
    ) -> Self {
        let (migration_session_id_sender, _) = tokio::sync::broadcast::channel(16);
        Self {
            device_state_tracker: DeviceStateTracker::new(identity_codec),
            screen_state: Default::default(),
            priority: DiscoveryEnginePriority::Off,
            wakeup_scan_enabled: false,
            wakeup_state_tracker: WakeupStateTracker::new(),
            supported_scan_mediums,
            fixed_identity_hashes: vec![],
            scan_request: Default::default(),
            migration_session_id_sender,
        }
    }

    fn calc_request(&mut self) -> Option<ScanRequest> {
        let new_request = {
            if self.screen_state != ScreenState::Unlocked {
                if self.wakeup_scan_enabled && !self.fixed_identity_hashes.is_empty() {
                    ScanRequest {
                        priority: MediumScanPriority::Passive,
                        mediums: HashSet::from_iter([ScanMedium::Ble]),
                        fixed_identity_hashes: Some(self.fixed_identity_hashes.clone()),
                    }
                } else {
                    ScanRequest::default()
                }
            } else {
                match self.priority {
                    DiscoveryEnginePriority::Off => {
                        if self.wakeup_scan_enabled {
                            // Even if we don't have any discovery request, we need to scan for wakeup
                            ScanRequest {
                                priority: MediumScanPriority::Active,
                                mediums: HashSet::from_iter([ScanMedium::Ble]),
                                fixed_identity_hashes: None,
                            }
                        } else {
                            ScanRequest::default()
                        }
                    }
                    DiscoveryEnginePriority::Passive => ScanRequest {
                        priority: MediumScanPriority::Passive,
                        mediums: HashSet::from_iter(BACKGROUND_SCAN_MEDIUMS.iter().copied()),
                        fixed_identity_hashes: None,
                    },
                    DiscoveryEnginePriority::Active => ScanRequest {
                        priority: MediumScanPriority::Active,
                        mediums: HashSet::from_iter(self.supported_scan_mediums.iter().copied()),
                        fixed_identity_hashes: None,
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

    fn process_control_advertisement(
        &mut self,
        id: ScanId,
        event: super::device_state::DiscoveredEvent,
    ) {
        match event {
            super::device_state::DiscoveredEvent::Wakeup { service_id, visibility_scope } => {
                self.wakeup_state_tracker.wakeup_adv_detected(id, service_id, visibility_scope);
            }
            super::device_state::DiscoveredEvent::MigrationSessionId {
                session_ids,
                connection_info,
            } => {
                for session_id in session_ids {
                    let _ = self
                        .migration_session_id_sender
                        .send((session_id, connection_info.clone()));
                }
            }
        }
    }
}

impl DiscoveryEngineStateManager for DiscoveryEngineStateManagerImpl {
    fn set_priority(
        &mut self,
        priority: DiscoveryEnginePriority,
    ) -> DiscoveryResult<Option<ScanRequest>> {
        if self.priority == priority {
            return Ok(None);
        }
        self.priority = priority;
        Ok(self.calc_request())
    }

    fn on_screen_state_changed(
        &mut self,
        state: ScreenState,
    ) -> DiscoveryResult<Option<ScanRequest>> {
        if self.screen_state == state {
            return Ok(None);
        }
        self.screen_state = state;
        Ok(self.calc_request())
    }

    fn on_fixed_identity_hash_changed(
        &mut self,
        hashes: Vec<identity_codec::api::FixedIdentityHash>,
    ) -> DiscoveryResult<Option<ScanRequest>> {
        self.fixed_identity_hashes = hashes;
        Ok(self.calc_request())
    }

    fn on_scan_event(&mut self, event: ScanEvent) {
        debug!("DiscoveryEngineStateManagerImpl: Received scan event: {event:?}");
        match event {
            ScanEvent::Discovered { id, result } => {
                if let Some(discovered_event) =
                    self.device_state_tracker.device_info_discovered(id, result)
                {
                    self.process_control_advertisement(id, discovered_event);
                }
            }
            ScanEvent::Lost { id } => {
                self.wakeup_state_tracker.wakeup_adv_lost(id);
                self.device_state_tracker.device_info_lost(id);
            }
            ScanEvent::Rssi { id: _, rssi: _ } => {
                // RSSI tracking left as a future expansion if needed in V2.
            }
        }
    }

    fn on_discovery_credential_changed(&mut self) {
        self.device_state_tracker.discovery_credential_refresh();
    }

    fn subscribe_to_device_report(
        &self,
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>> {
        self.device_state_tracker.subscribe()
    }

    fn subscribe_to_wakeup_scan_state(&self) -> watch::Receiver<WakeupScanState> {
        self.wakeup_state_tracker.subscribe()
    }

    fn subscribe_to_migration_session_id(
        &self,
    ) -> tokio::sync::broadcast::Receiver<([u8; 7], Option<crate::medium::ScannedConnectionInfo>)>
    {
        self.migration_session_id_sender.subscribe()
    }

    fn enable_wakeup_scan(&mut self) -> DiscoveryResult<Option<ScanRequest>> {
        if self.wakeup_scan_enabled {
            return Ok(None);
        }
        self.wakeup_scan_enabled = true;
        Ok(self.calc_request())
    }

    fn disable_wakeup_scan(&mut self) -> DiscoveryResult<Option<ScanRequest>> {
        if !self.wakeup_scan_enabled {
            return Ok(None);
        }
        self.wakeup_scan_enabled = false;
        self.wakeup_state_tracker.clear();
        Ok(self.calc_request())
    }
}
