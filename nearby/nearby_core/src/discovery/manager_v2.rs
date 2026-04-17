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
//

//! This module implements the `DiscoveryManagerV2`, which orchestrates device discovery
//! for the new V2 API.

use crate::api::{DeviceInfo, DiscoveryConfig, ServiceId};
use crate::discovery::wakeup::WakeupAdv;
use crate::discovery::{
    DeviceUniqueId, DiscoveredDeviceInfoV2, DiscoveredDeviceRegistry, DiscoveryEnginePriorityV2,
    DiscoveryEngineV2, DiscoveryManagerV2,
};
use async_trait::async_trait;
use log::{info, warn};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use tokio::sync::{watch, Mutex as AsyncMutex, RwLock};
use tokio::task::JoinHandle;

/// Implementation of the [`DiscoveryManagerV2`] trait.
#[allow(dead_code)]
pub(crate) struct DiscoveryManagerV2Impl {
    inner: Arc<ManagerInnerV2>,
    /// A handle to the background task that listens for device discovery changes.
    device_discovery_observing_task: JoinHandle<()>,
}

impl DiscoveryManagerV2Impl {
    /// Creates a new `DiscoveryManagerV2Impl`.
    pub(crate) fn new(engine: Arc<dyn DiscoveryEngineV2>, wake_up_adv: Arc<dyn WakeupAdv>) -> Self {
        let inner = Arc::new(ManagerInnerV2 {
            engine,
            wake_up_adv,
            sessions: Default::default(),
            global_lock: Default::default(),
        });

        let device_discovery_observing_task = Self::subscribe_to_discovery_events(inner.clone());

        Self { inner, device_discovery_observing_task }
    }

    fn subscribe_to_discovery_events(inner: Arc<ManagerInnerV2>) -> JoinHandle<()> {
        let mut discovery_info_receiver = inner.engine.discovered_device_info_list();
        tokio::spawn(async move {
            loop {
                {
                    let _lock = inner.global_lock.lock().await;

                    let sessions = inner.sessions.read().await;
                    let info_list = discovery_info_receiver.borrow_and_update();

                    for session in sessions.values() {
                        let mut registry = HashMap::new();
                        for (device_unique_id, info) in info_list.iter() {
                            if let Some(entry) = session.match_device(device_unique_id, info) {
                                let _ = registry.insert(device_unique_id.clone(), entry);
                            }
                        }
                        if session.sender.send(registry).is_err() {
                            warn!(
                                "Failed to send discovery update for service {:?}",
                                session.config.service_id()
                            );
                        }
                    }
                }

                if discovery_info_receiver.changed().await.is_err() {
                    break;
                }
            }
        })
    }
}

impl Drop for DiscoveryManagerV2Impl {
    fn drop(&mut self) {
        self.device_discovery_observing_task.abort();
    }
}

#[async_trait]
impl DiscoveryManagerV2 for DiscoveryManagerV2Impl {
    async fn start_discovery(
        &self,
        config: DiscoveryConfig,
    ) -> crate::discovery::Result<watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceRegistry>>>
    {
        info!("DiscoveryManagerV2: start_discovery for service {:?}", config.service_id());
        let _lock = self.inner.global_lock.lock().await;

        {
            let mut sessions = self.inner.sessions.write().await;
            if sessions.contains_key(&config.service_id()) {
                return Err(crate::discovery::DiscoveryError::ExistingServiceId {
                    service_id: config.service_id(),
                });
            }

            let (tx, rx) = watch::channel(HashMap::new());
            let session = Arc::new(DiscoverySession { config, sender: tx });

            let _ = sessions.insert(config.service_id(), session);
            self.inner.update_engine_and_wake_up_locked(&sessions).await?;
            Ok(rx)
        }
    }

    async fn stop_discovery(&self, service_id: ServiceId) {
        info!("DiscoveryManagerV2: stop_discovery for service {service_id:?}");
        let _lock = self.inner.global_lock.lock().await;

        {
            let mut sessions = self.inner.sessions.write().await;
            let _ = sessions.remove(&service_id);

            if let Err(e) = self.inner.update_engine_and_wake_up_locked(&sessions).await {
                warn!("Failed to update engine and wake up after stopping discovery: {e:?}");
            }
        }
    }
}

struct ManagerInnerV2 {
    engine: Arc<dyn DiscoveryEngineV2>,
    wake_up_adv: Arc<dyn WakeupAdv>,
    sessions: RwLock<HashMap<ServiceId, Arc<DiscoverySession>>>,
    global_lock: AsyncMutex<()>,
}

impl ManagerInnerV2 {
    async fn update_engine_and_wake_up_locked(
        &self,
        sessions: &HashMap<ServiceId, Arc<DiscoverySession>>,
    ) -> crate::discovery::Result<()> {
        let (requests, max_priority) = {
            let requests: HashMap<_, _> = sessions
                .values()
                .map(|session| (session.config.service_id(), session.config.visibility_scope()))
                .collect();

            let priority = if sessions.is_empty() {
                DiscoveryEnginePriorityV2::Off
            } else {
                // For now, always use Active if any discovery is running.
                // In the future, we might want to allow configuring priority in DiscoveryConfig.
                DiscoveryEnginePriorityV2::Active
            };
            (requests, priority)
        };

        self.engine.set_priority(max_priority).await?;
        self.wake_up_adv.set_wakeup_adv(requests).await;
        Ok(())
    }
}

struct DiscoverySession {
    config: DiscoveryConfig,
    sender: watch::Sender<HashMap<DeviceUniqueId, DiscoveredDeviceRegistry>>,
}

impl DiscoverySession {
    fn match_device(
        &self,
        device_unique_id: &DeviceUniqueId,
        info: &DiscoveredDeviceInfoV2,
    ) -> Option<DiscoveredDeviceRegistry> {
        let properties = info.device_properties.as_ref()?;

        // Match visibility scope
        let matched_scope = properties
            .identity_handle_map
            .keys()
            .find(|&&scope| self.config.visibility_scope() >= scope)?;

        // Match service ID
        let service_specific_info =
            properties.service_id_specific_info_mapping.get(&self.config.service_id())?;

        let identity_handle = properties.identity_handle_map.get(matched_scope).cloned().flatten();

        let mut hasher = DefaultHasher::new();
        device_unique_id.hash(&mut hasher);
        self.config.service_id().hash(&mut hasher);
        let id = hasher.finish();

        Some(DiscoveredDeviceRegistry {
            device: DeviceInfo::new(
                id,
                properties.device_name.clone(),
                properties.is_device_name_truncated,
                properties.device_image_url.clone(),
                properties.form_factor,
            ),
            device_unique_id: device_unique_id.clone(),
            identity_handle,
            service_specific_info: service_specific_info.clone(),
        })
    }
}
