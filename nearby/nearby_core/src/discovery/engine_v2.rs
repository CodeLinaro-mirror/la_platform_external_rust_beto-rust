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

#[cfg(test)]
mod tests;

mod device_state;
pub(crate) mod state_manager;
mod wakeup_state;
pub(crate) use state_manager::DiscoveryEngineStateManagerImpl;

use crate::broadcast::wakeup_scan::{WakeupScan, WakeupScanState};
use crate::discovery::engine::ScanRequest;
use crate::discovery::{
    DeviceUniqueId, DiscoveredDeviceInfoV2, DiscoveryEnginePriorityV2, DiscoveryEngineV2,
    DiscoveryError, Result as DiscoveryResult,
};
use crate::medium::{MediumManager, ScanEvent};
use crate::system_state::ScreenState;
use async_trait::async_trait;
use identity_codec::api_v2::CodecV2;
use log::{info, warn};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Defines the internal state machine for the discovery engine V2.
#[cfg_attr(test, mockall::automock)]
#[allow(dead_code)]
pub(crate) trait DiscoveryEngineStateManager: Send + Sync + 'static {
    /// Sets or updates the overall discovery priority.
    fn set_priority(
        &mut self,
        priority: DiscoveryEnginePriorityV2,
    ) -> DiscoveryResult<Option<ScanRequest>>;

    /// Called when the screen state changes.
    fn on_screen_state_changed(
        &mut self,
        state: ScreenState,
    ) -> DiscoveryResult<Option<ScanRequest>>;

    /// Called when a scan event is received.
    fn on_scan_event(&mut self, event: ScanEvent);

    /// Called when the discovery identity credentials have changed.
    fn on_discovery_credential_changed(&mut self);

    /// Returns a receiver for the current state of discovered devices.
    fn subscribe_to_device_report(
        &self,
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfoV2>>;

    /// Returns a receiver for the current state of detected wakeup signals.
    fn subscribe_to_wakeup_scan_state(&self) -> watch::Receiver<WakeupScanState>;

    /// Enables scanning for wakeup signals.
    fn enable_wakeup_scan(&mut self) -> DiscoveryResult<Option<ScanRequest>>;

    /// Disables scanning for wakeup signals.
    fn disable_wakeup_scan(&mut self) -> DiscoveryResult<Option<ScanRequest>>;
}

/// The internal implementation of the `DiscoveryEngineV2`.
pub(crate) struct DiscoveryEngineV2Impl<SM: DiscoveryEngineStateManager> {
    inner: Arc<EngineInnerV2<SM>>,
    screen_event_handle: JoinHandle<()>,
    scan_event_handle: JoinHandle<()>,
    discovery_credential_change_handle: JoinHandle<()>,
}

struct EngineInnerV2<SM: DiscoveryEngineStateManager> {
    state_manager: Arc<Mutex<SM>>,
    medium_manager: Arc<dyn MediumManager>,
}

impl<SM: DiscoveryEngineStateManager> Drop for DiscoveryEngineV2Impl<SM> {
    fn drop(&mut self) {
        self.screen_event_handle.abort();
        self.scan_event_handle.abort();
        self.discovery_credential_change_handle.abort();
    }
}

impl<SM: DiscoveryEngineStateManager> DiscoveryEngineV2Impl<SM> {
    #[allow(dead_code)]
    pub(crate) fn new(
        state_manager: SM,
        identity_codec: Arc<dyn CodecV2>,
        medium_manager: Arc<dyn MediumManager>,
        screen_state_watcher: watch::Receiver<ScreenState>,
    ) -> Self {
        let inner = Arc::new(EngineInnerV2 {
            state_manager: Arc::new(Mutex::new(state_manager)),
            medium_manager,
        });

        let screen_event_handle =
            Self::spawn_screen_state_subscriber(inner.clone(), screen_state_watcher);
        let scan_event_handle = Self::spawn_scan_event_subscriber(inner.clone());
        let discovery_credential_change_handle =
            Self::spawn_identity_change_subscriber(inner.clone(), identity_codec);

        Self { inner, screen_event_handle, scan_event_handle, discovery_credential_change_handle }
    }

    fn spawn_screen_state_subscriber(
        inner: Arc<EngineInnerV2<SM>>,
        mut screen_state_watcher: watch::Receiver<ScreenState>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let screen_state = *screen_state_watcher.borrow_and_update();
                info!("DiscoveryEngineV2: Screen state changed to {screen_state:?}");

                let action = {
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::unwrap_used)]
                    let mut sm = inner.state_manager.lock().unwrap();
                    sm.on_screen_state_changed(screen_state)
                };

                match action {
                    Ok(Some(request)) => {
                        if let Err(e) = inner.update_scan(request).await {
                            warn!("Failed to update scan on screen state change: {e}");
                        }
                    }
                    Ok(None) => {}
                    Err(e) => warn!("Error processing screen state change: {e}"),
                }

                if screen_state_watcher.changed().await.is_err() {
                    warn!("Screen state observer channel closed.");
                    break;
                }
            }
        })
    }

    fn spawn_scan_event_subscriber(inner: Arc<EngineInnerV2<SM>>) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(event) = inner.medium_manager.scan_event().await {
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::unwrap_used)]
                let mut sm = inner.state_manager.lock().unwrap();
                sm.on_scan_event(event);
            }
        })
    }

    fn spawn_identity_change_subscriber(
        inner: Arc<EngineInnerV2<SM>>,
        identity_codec: Arc<dyn CodecV2>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                if let Err(e) = identity_codec.discovery_credentials_changed().await {
                    warn!("Identity codec closed discovery credential change channel: {e}");
                    break;
                }
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::unwrap_used)]
                let mut sm = inner.state_manager.lock().unwrap();
                sm.on_discovery_credential_changed();
            }
        })
    }
}

impl<SM: DiscoveryEngineStateManager> EngineInnerV2<SM> {
    async fn update_scan(&self, request: ScanRequest) -> DiscoveryResult<()> {
        info!(
            "DiscoveryEngineV2: update_scan called with priority: {:?}, mediums: {:?}",
            request.priority, request.mediums
        );
        self.medium_manager
            .update_scan(request.priority, request.mediums)
            .await
            .map_err(DiscoveryError::MediumRequestFailure)
    }
}

#[async_trait]
impl<SM: DiscoveryEngineStateManager> DiscoveryEngineV2 for DiscoveryEngineV2Impl<SM> {
    async fn set_priority(&self, priority: DiscoveryEnginePriorityV2) -> DiscoveryResult<()> {
        info!("DiscoveryEngineV2: set_priority called with priority: {priority:?}");
        let action = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let mut sm = self.inner.state_manager.lock().unwrap();
            sm.set_priority(priority)
        }?;

        if let Some(request) = action {
            self.inner.update_scan(request).await?;
        }
        Ok(())
    }

    fn discovered_device_info_list(
        &self,
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfoV2>> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        let sm = self.inner.state_manager.lock().unwrap();
        sm.subscribe_to_device_report()
    }
}

#[async_trait]
impl<SM: DiscoveryEngineStateManager> WakeupScan for DiscoveryEngineV2Impl<SM> {
    fn wakeup_scan_state(&self) -> watch::Receiver<WakeupScanState> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        let sm = self.inner.state_manager.lock().unwrap();
        sm.subscribe_to_wakeup_scan_state()
    }

    async fn enable_wakeup_scan(&self) {
        info!("DiscoveryEngineV2: enable_wakeup_scan called");
        let action = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let mut sm = self.inner.state_manager.lock().unwrap();
            sm.enable_wakeup_scan()
        };

        match action {
            Ok(Some(request)) => {
                if let Err(e) = self.inner.update_scan(request).await {
                    warn!("Failed to update scan on enable_wakeup_scan: {e}");
                }
            }
            Ok(None) => {}
            Err(e) => warn!("Error enabling wakeup scan: {e}"),
        }
    }

    async fn disable_wakeup_scan(&self) {
        info!("DiscoveryEngineV2: disable_wakeup_scan called");
        let action = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let mut sm = self.inner.state_manager.lock().unwrap();
            sm.disable_wakeup_scan()
        };

        match action {
            Ok(Some(request)) => {
                if let Err(e) = self.inner.update_scan(request).await {
                    warn!("Failed to update scan on disable_wakeup_scan: {e}");
                }
            }
            Ok(None) => {}
            Err(e) => warn!("Error disabling wakeup scan: {e}"),
        }
    }
}
