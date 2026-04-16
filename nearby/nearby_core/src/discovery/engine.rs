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

mod device_state;
mod fast_init_state;
mod state_manager;

use crate::broadcast::fast_init_scan::{FastInitScan, FastInitScanState};

use crate::discovery::engine::state_manager::StateManager;
use crate::discovery::{
    DeviceUniqueId, DiscoveredDeviceInfo, DiscoveryEngine, DiscoveryEnginePriority, DiscoveryError,
};
use crate::medium::{MediumManager, MediumScanPriority, Rssi, ScanEvent, ScanMedium};
use crate::system_state::ScreenState;
use async_trait::async_trait;
use identity_codec::api::Codec;
use log::{info, warn};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio::sync::watch::Receiver;
use tokio::task::JoinHandle;

#[derive(Debug, Default, Clone, Eq, PartialEq)]
pub(crate) struct ScanRequest {
    pub(crate) priority: MediumScanPriority,
    pub(crate) mediums: HashSet<ScanMedium>,
}

/// The discovery engine.
///
/// This is the main entry point for all discovery-related operations. It manages the discovery
/// lifecycle, including starting and stopping scans, processing scan results, and handling
/// system events like screen state and credential changes.
pub(crate) struct DiscoveryEngineImpl {
    inner: EngineInner,
    screen_event_handle: JoinHandle<()>,
    scan_event_handle: JoinHandle<()>,
    discovery_credential_change_handle: JoinHandle<()>,
}

/// The inner state of the discovery engine, shared between the engine and its async tasks.
#[derive(Clone)]
struct EngineInner {
    state_manager: Arc<Mutex<StateManager>>,
    medium_manager: Arc<dyn MediumManager>,
}

#[async_trait]
impl DiscoveryEngine for DiscoveryEngineImpl {
    async fn set_priority(&self, priority: DiscoveryEnginePriority) -> Result<(), DiscoveryError> {
        info!("DiscoveryEngine: set_priority called with priority: {priority:?}");
        if let Some(request) = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let mut state_manager = self.inner.state_manager.lock().unwrap();
            state_manager.set_priority(priority)
        } {
            self.inner.update_scan(request.priority, request.mediums).await
        } else {
            Ok(())
        }
    }

    fn discovered_device_info_list(
        &self,
    ) -> Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        let state_manager = self.inner.state_manager.lock().unwrap();
        state_manager.subscribe_to_device_report()
    }

    fn rssi_for_device(&self, device_unique_id: &DeviceUniqueId) -> Option<mpsc::Receiver<Rssi>> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        let mut state_manager = self.inner.state_manager.lock().unwrap();
        state_manager.subscribe_to_rssi_report(device_unique_id.clone())
    }
}

impl Drop for DiscoveryEngineImpl {
    fn drop(&mut self) {
        self.screen_event_handle.abort();
        self.scan_event_handle.abort();
        self.discovery_credential_change_handle.abort();
    }
}

impl DiscoveryEngineImpl {
    #[allow(unused)]
    pub(crate) fn new(
        identity_codec: Arc<dyn Codec>,
        medium_manager: Arc<dyn MediumManager>,
        screen_state_watcher: Receiver<ScreenState>,
    ) -> Self {
        let state_manager = StateManager::new(
            identity_codec.clone(),
            HashSet::from_iter(medium_manager.supported_discovery_mediums().iter().copied()),
        );
        let inner =
            EngineInner { state_manager: Arc::new(Mutex::new(state_manager)), medium_manager };
        let screen_event_handle =
            Self::subscribe_to_screen_events(inner.clone(), screen_state_watcher);
        let scan_event_handle = Self::subscribe_to_scan_events(inner.clone());
        let discovery_credential_change_handle =
            Self::subscribe_to_discovery_credential_change(inner.clone(), identity_codec);

        Self { inner, screen_event_handle, scan_event_handle, discovery_credential_change_handle }
    }

    fn subscribe_to_screen_events(
        inner: EngineInner,
        mut screen_state_watcher: Receiver<ScreenState>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let screen_state = *screen_state_watcher.borrow_and_update();
                info!("Screen state: {screen_state:?}",);
                if let Some(request) = {
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::unwrap_used)]
                    let mut state_manager = inner.state_manager.lock().unwrap();
                    state_manager.screen_state_changed(screen_state)
                } {
                    if let Err(e) = inner.update_scan(request.priority, request.mediums).await {
                        warn!("Failed to update the screen state: {e}");
                    }
                }

                if screen_state_watcher.changed().await.is_err() {
                    warn!("Failed to subscribe to screen state changes");
                    break;
                };
            }
        })
    }

    fn subscribe_to_scan_events(inner: EngineInner) -> JoinHandle<()> {
        info!("DiscoveryEngine: subscribe_to_scan_events loop started");
        tokio::spawn(async move {
            while let Some(event) = inner.medium_manager.scan_event().await {
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::unwrap_used)]
                let mut state_manager = inner.state_manager.lock().unwrap();
                match event {
                    ScanEvent::Discovered { id, result } => {
                        info!(
                            "DiscoveryEngine: ScanEvent::Discovered: id={id:?}, result={result:?}"
                        );
                        state_manager.on_discovered(id, result)
                    }
                    ScanEvent::Rssi { id, rssi } => state_manager.on_rssi_update(id, rssi),
                    ScanEvent::Lost { id } => {
                        info!("DiscoveryEngine: ScanEvent::Lost: id={id:?}");
                        state_manager.on_lost(id)
                    }
                };
            }
        })
    }

    /// Spawns a task to listen for discovery credential changes from the `IdentityCodec`.
    ///
    /// When a change is detected, it triggers a refresh in the `StateManager` to ensure all
    /// discovered devices are still valid with the new credentials.
    fn subscribe_to_discovery_credential_change(
        inner: EngineInner,
        identity_codec: Arc<dyn Codec>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                if let Err(e) = identity_codec.discovery_credentials_changed().await {
                    warn!("Identity codec closed discovery credential change channel: {e}");
                    break;
                };
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::unwrap_used)]
                let mut state_manager = inner.state_manager.lock().unwrap();
                state_manager.on_discovery_credential_refresh();
            }
        })
    }
}

impl EngineInner {
    async fn update_scan(
        &self,
        priority: MediumScanPriority,
        mediums: HashSet<ScanMedium>,
    ) -> Result<(), DiscoveryError> {
        info!(
            "DiscoveryEngine: update_scan called with priority: {priority:?}, mediums: {mediums:?}"
        );
        self.medium_manager
            .update_scan(priority, mediums)
            .await
            .map_err(DiscoveryError::MediumRequestFailure)
    }
}

#[async_trait]
impl FastInitScan for DiscoveryEngineImpl {
    fn fast_init_scan_state(&self) -> Receiver<FastInitScanState> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        let state_manager = self.inner.state_manager.lock().unwrap();
        state_manager.subscribe_to_fast_init_scan_state()
    }

    async fn enable_fast_init_scan(&self) {
        let Some(request) = ({
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let mut state_manager = self.inner.state_manager.lock().unwrap();
            state_manager.enable_fast_init_scan()
        }) else {
            return;
        };
        if let Err(e) = self.inner.update_scan(request.priority, request.mediums).await {
            warn!("Failed to update the state: {e}");
        }
    }

    async fn disable_fast_init_scan(&self) {
        let Some(request) = ({
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let mut state_manager = self.inner.state_manager.lock().unwrap();
            state_manager.disable_fast_init_scan()
        }) else {
            return;
        };
        if let Err(e) = self.inner.update_scan(request.priority, request.mediums).await {
            warn!("Failed to update the state: {e}");
        }
    }
}

#[allow(unused_results)]
#[allow(clippy::unwrap_used, clippy::panic)]
#[cfg(test)]
mod tests;
