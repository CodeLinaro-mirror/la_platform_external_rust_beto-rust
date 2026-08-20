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

use crate::discovery::{
    DeviceUniqueId, DiscoveredDeviceInfo, DiscoveryEngine, DiscoveryEnginePriority, DiscoveryError,
    Result as DiscoveryResult,
};
use crate::medium::{MediumManager, MediumScanPriority, ScanEvent, ScanMedium};
use crate::service_registration::cache::ServiceIdCache;
use crate::service_registration::wakeup_scan::{WakeupScan, WakeupScanState};
use crate::system_state::ScreenState;
use async_trait::async_trait;
use identity_codec::api::Codec;
pub(crate) use identity_codec::api::{get_closest_time_slots, TIME_SLOT_DURATION_SECS};
use log::{info, warn};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use unified_protocol_common::ServiceId;

pub(crate) const MAX_FIXED_IDENTITY_HASHES: usize = 64;

/// Defines the internal state machine for the discovery engine V2.
#[cfg_attr(test, mockall::automock)]
#[allow(dead_code)]
pub(crate) trait DiscoveryEngineStateManager: Send + Sync + 'static {
    /// Sets or updates the overall discovery priority.
    fn set_priority(
        &mut self,
        priority: DiscoveryEnginePriority,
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
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>>;

    /// Returns a receiver for the current state of detected wakeup signals.
    fn subscribe_to_wakeup_scan_state(&self) -> watch::Receiver<WakeupScanState>;

    /// Enables scanning for wakeup signals.
    fn enable_wakeup_scan(&mut self) -> DiscoveryResult<Option<ScanRequest>>;

    /// Disables scanning for wakeup signals.
    fn disable_wakeup_scan(&mut self) -> DiscoveryResult<Option<ScanRequest>>;

    /// Called when the fixed identity hashes have changed.
    fn on_fixed_identity_hash_changed(
        &mut self,
        hashes: Vec<identity_codec::api::FixedIdentityHash>,
    ) -> DiscoveryResult<Option<ScanRequest>>;

    /// Returns a receiver for detected migration session IDs with connection info.
    fn subscribe_to_migration_session_id(
        &self,
    ) -> tokio::sync::broadcast::Receiver<([u8; 7], Option<crate::medium::ScannedConnectionInfo>)>;
}

#[derive(Debug, Default, Clone, Eq, PartialEq)]
pub(crate) struct ScanRequest {
    pub(crate) priority: MediumScanPriority,
    pub(crate) mediums: HashSet<ScanMedium>,
    pub(crate) fixed_identity_hashes: Option<Vec<identity_codec::api::FixedIdentityHash>>,
}

/// The internal implementation of the `DiscoveryEngineV2`.
pub(crate) struct DiscoveryEngineImpl<SM: DiscoveryEngineStateManager> {
    inner: Arc<EngineInner<SM>>,
    screen_event_handle: JoinHandle<()>,
    scan_event_handle: JoinHandle<()>,
    discovery_credential_change_handle: JoinHandle<()>,
    fixed_identity_hash_change_task_handle: JoinHandle<()>,
}

struct EngineInner<SM: DiscoveryEngineStateManager> {
    state_manager: Arc<Mutex<SM>>,
    medium_manager: Arc<dyn MediumManager>,
}

impl<SM: DiscoveryEngineStateManager> Drop for DiscoveryEngineImpl<SM> {
    fn drop(&mut self) {
        self.screen_event_handle.abort();
        self.scan_event_handle.abort();
        self.discovery_credential_change_handle.abort();
        self.fixed_identity_hash_change_task_handle.abort();
    }
}

impl<SM: DiscoveryEngineStateManager> DiscoveryEngineImpl<SM> {
    pub(crate) fn new(
        state_manager: SM,
        identity_codec: Arc<dyn Codec>,
        medium_manager: Arc<dyn MediumManager>,
        screen_state_watcher: watch::Receiver<ScreenState>,
        registered_service_ids_listener: watch::Receiver<HashSet<ServiceId>>,
        cache: Arc<dyn ServiceIdCache>,
    ) -> Self {
        let inner = Arc::new(EngineInner {
            state_manager: Arc::new(Mutex::new(state_manager)),
            medium_manager,
        });

        let screen_event_handle =
            Self::spawn_screen_state_subscriber(inner.clone(), screen_state_watcher);
        let scan_event_handle = Self::spawn_scan_event_subscriber(inner.clone());
        let discovery_credential_change_handle =
            Self::spawn_identity_change_subscriber(inner.clone(), identity_codec.clone());
        let fixed_identity_hash_change_task_handle = Self::spawn_fixed_identity_hash_change_task(
            inner.clone(),
            identity_codec,
            registered_service_ids_listener,
            cache,
        );

        Self {
            inner,
            screen_event_handle,
            scan_event_handle,
            discovery_credential_change_handle,
            fixed_identity_hash_change_task_handle,
        }
    }

    fn spawn_fixed_identity_hash_change_task(
        inner: Arc<EngineInner<SM>>,
        identity_codec: Arc<dyn Codec>,
        mut registered_service_ids_listener: watch::Receiver<HashSet<ServiceId>>,
        cache: Arc<dyn ServiceIdCache>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(tokio::time::Duration::from_secs(TIME_SLOT_DURATION_SECS));
            let mut receiver = identity_codec.subscribe_to_discovery_credentials_changes();

            loop {
                tokio::select! {
                    res = registered_service_ids_listener.changed() => {
                        if res.is_err() {
                            warn!("Registered service IDs listener closed.");
                            break;
                        }
                        let _ = registered_service_ids_listener.borrow_and_update();
                    }
                    cred_res = receiver.changed() => {
                        if cred_res.is_err() {
                            warn!("Discovery credentials change channel closed.");
                            break;
                        }
                        info!("DiscoveryEngineV2: credential change received -> recalculating fixed identity hashes");
                    }
                    _ = interval.tick() => {
                        info!("Time slot interval ticked.");
                    }
                }
                let service_ids = {
                    let registered_set = registered_service_ids_listener.borrow();
                    cache.sort_by_recency(&registered_set)
                };
                let now_secs = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                let time_slots = get_closest_time_slots(now_secs);

                let mut hashes = identity_codec.get_fixed_identity_hashes(service_ids, time_slots);

                if hashes.len() > MAX_FIXED_IDENTITY_HASHES {
                    warn!(
                        "Exceeded {} Fixed Identity Hashes limit (got {}), truncating to {}",
                        MAX_FIXED_IDENTITY_HASHES,
                        hashes.len(),
                        MAX_FIXED_IDENTITY_HASHES
                    );
                    hashes.truncate(MAX_FIXED_IDENTITY_HASHES);
                }

                let action = {
                    #[allow(clippy::expect_used)]
                    let mut sm =
                        inner.state_manager.lock().expect("Discovery StateManager lock poisoned");
                    sm.on_fixed_identity_hash_changed(hashes)
                };
                if let Ok(Some(request)) = action {
                    if let Err(e) = inner.update_scan(request).await {
                        warn!("Failed to update scan on wakeup hash changed: {e}");
                    }
                }
            }
        })
    }

    fn spawn_screen_state_subscriber(
        inner: Arc<EngineInner<SM>>,
        mut screen_state_watcher: watch::Receiver<ScreenState>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let screen_state = *screen_state_watcher.borrow_and_update();
                info!("DiscoveryEngineV2: Screen state changed to {screen_state:?}");

                let action = {
                    #[allow(clippy::expect_used)]
                    let mut sm =
                        inner.state_manager.lock().expect("Discovery StateManager lock poisoned");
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

    fn spawn_scan_event_subscriber(inner: Arc<EngineInner<SM>>) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(event) = inner.medium_manager.scan_event().await {
                #[allow(clippy::expect_used)]
                let mut sm =
                    inner.state_manager.lock().expect("Discovery StateManager lock poisoned");
                sm.on_scan_event(event);
            }
        })
    }

    fn spawn_identity_change_subscriber(
        inner: Arc<EngineInner<SM>>,
        identity_codec: Arc<dyn Codec>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut receiver = identity_codec.subscribe_to_discovery_credentials_changes();
            loop {
                if let Err(e) = receiver.changed().await {
                    warn!("Identity codec closed discovery credential change channel: {e}");
                    break;
                }
                info!("DiscoveryEngineV2: credential change received -> calling on_discovery_credential_changed()");
                #[allow(clippy::expect_used)]
                let mut sm =
                    inner.state_manager.lock().expect("Discovery StateManager lock poisoned");
                sm.on_discovery_credential_changed();
                info!("DiscoveryEngineV2: on_discovery_credential_changed() finished");
            }
        })
    }
}

impl<SM: DiscoveryEngineStateManager> EngineInner<SM> {
    async fn update_scan(&self, request: ScanRequest) -> DiscoveryResult<()> {
        info!(
            "DiscoveryEngineV2: update_scan called with priority: {:?}, mediums: {:?}, fixed_identity_hashes: {:?}",
            request.priority, request.mediums, request.fixed_identity_hashes
        );
        self.medium_manager
            .update_scan(request.priority, request.mediums, request.fixed_identity_hashes)
            .await
            .map_err(DiscoveryError::MediumRequestFailure)
    }
}

#[async_trait]
impl<SM: DiscoveryEngineStateManager> DiscoveryEngine for DiscoveryEngineImpl<SM> {
    async fn set_priority(&self, priority: DiscoveryEnginePriority) -> DiscoveryResult<()> {
        info!("DiscoveryEngineV2: set_priority called with priority: {priority:?}");
        let action = {
            #[allow(clippy::expect_used)]
            let mut sm =
                self.inner.state_manager.lock().expect("Discovery StateManager lock poisoned");
            sm.set_priority(priority)
        }?;

        if let Some(request) = action {
            self.inner.update_scan(request).await?;
        }
        Ok(())
    }

    fn discovered_device_info_list(
        &self,
    ) -> watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>> {
        #[allow(clippy::expect_used)]
        let sm = self.inner.state_manager.lock().expect("Discovery StateManager lock poisoned");
        sm.subscribe_to_device_report()
    }

    async fn detect_session_id(
        &self,
        session_id: [u8; 7],
        timeout: std::time::Duration,
    ) -> DiscoveryResult<Option<crate::medium::BleIdentifier>> {
        info!("DiscoveryEngineV2: detect_session_id called for session_id: {session_id:?} with timeout: {timeout:?}");
        let mut rx = {
            #[allow(clippy::expect_used)]
            let sm = self.inner.state_manager.lock().expect("Discovery StateManager lock poisoned");
            sm.subscribe_to_migration_session_id()
        };

        let detect_fut = async {
            loop {
                match rx.recv().await {
                    Ok((detected_id, conn_info)) => {
                        if detected_id == session_id {
                            return conn_info;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break None,
                }
            }
        };

        match tokio::time::timeout(timeout, detect_fut).await {
            Ok(Some(crate::medium::ScannedConnectionInfo::Ble { identifier })) => {
                Ok(Some(identifier))
            }
            _ => Ok(None),
        }
    }
}

#[async_trait]
impl<SM: DiscoveryEngineStateManager> WakeupScan for DiscoveryEngineImpl<SM> {
    fn wakeup_scan_state(&self) -> watch::Receiver<WakeupScanState> {
        #[allow(clippy::expect_used)]
        let sm = self.inner.state_manager.lock().expect("Discovery StateManager lock poisoned");
        sm.subscribe_to_wakeup_scan_state()
    }

    async fn enable_wakeup_scan(&self) {
        info!("DiscoveryEngineV2: enable_wakeup_scan called");
        let action = {
            #[allow(clippy::expect_used)]
            let mut sm =
                self.inner.state_manager.lock().expect("Discovery StateManager lock poisoned");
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
            #[allow(clippy::expect_used)]
            let mut sm =
                self.inner.state_manager.lock().expect("Discovery StateManager lock poisoned");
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
