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

use crate::api::{DeviceInfo, DiscoveryConfig, OutOfBandDiscoveryPayload, ServiceId};
use crate::discovery::wakeup::WakeupAdv;
use crate::discovery::{
    DeviceUniqueId, DiscoveredDeviceInfo, DiscoveredDeviceRegistry, DiscoveryCredentialScope,
    DiscoveryEngine, DiscoveryEnginePriority, DiscoveryManager,
};
use async_trait::async_trait;
use identity_codec::api::Codec;
use log::{error, info, warn};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use tokio::sync::{watch, Mutex as AsyncMutex, RwLock};
use tokio::task::JoinHandle;

/// Implementation of the [`DiscoveryManager`] trait.
#[allow(dead_code)]
pub(crate) struct DiscoveryManagerImpl {
    inner: Arc<ManagerInner>,
    /// A handle to the background task that listens for device discovery changes.
    device_discovery_observing_task: JoinHandle<()>,
}

impl DiscoveryManagerImpl {
    /// Creates a new `DiscoveryManagerV2Impl`.
    pub(crate) fn new(
        engine: Arc<dyn DiscoveryEngine>,
        wake_up_adv: Arc<dyn WakeupAdv>,
        codec: Arc<dyn Codec>,
    ) -> Self {
        let inner = Arc::new(ManagerInner {
            engine,
            wake_up_adv,
            codec,
            sessions: Default::default(),
            global_lock: Default::default(),
        });

        let device_discovery_observing_task = Self::subscribe_to_discovery_events(inner.clone());

        Self { inner, device_discovery_observing_task }
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(
        engine: Arc<dyn DiscoveryEngine>,
        wake_up_adv: Arc<dyn WakeupAdv>,
    ) -> Self {
        Self::new(engine, wake_up_adv, Arc::new(identity_codec::api::MockCodec::new()))
    }

    fn subscribe_to_discovery_events(inner: Arc<ManagerInner>) -> JoinHandle<()> {
        let mut discovery_info_receiver = inner.engine.discovered_device_info_list();
        tokio::spawn(async move {
            loop {
                {
                    let _lock = inner.global_lock.lock().await;

                    let sessions = inner.sessions.read().await;
                    let info_list = discovery_info_receiver.borrow_and_update();
                    info!(
                        "DiscoveryManagerV2: received device_state update with {} devices. Matching against {} active sessions...",
                        info_list.len(),
                        sessions.len()
                    );

                    for session in sessions.values() {
                        let mut registry = HashMap::new();
                        for (device_unique_id, info) in info_list.iter() {
                            if let Some(entry) = session.match_device(device_unique_id, info) {
                                let _ = registry.insert(device_unique_id.clone(), entry.clone());
                            }
                        }
                        info!(
                            "DiscoveryManagerV2: sending {} matched devices to session for service {:?}",
                            registry.len(),
                            session.config.service_id()
                        );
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

impl Drop for DiscoveryManagerImpl {
    fn drop(&mut self) {
        self.device_discovery_observing_task.abort();
    }
}

#[async_trait]
impl DiscoveryManager for DiscoveryManagerImpl {
    async fn start_discovery(
        &self,
        config: DiscoveryConfig,
    ) -> crate::discovery::Result<watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceRegistry>>>
    {
        info!("DiscoveryManagerV2: start_discovery for service {:?}", config.service_id());
        let _lock = self.inner.global_lock.lock().await;

        let service_id = config.service_id();
        let visibility_scope = config.visibility_scope();
        let rx = {
            let mut sessions = self.inner.sessions.write().await;
            if sessions.contains_key(&service_id) {
                return Err(crate::discovery::DiscoveryError::ExistingServiceId { service_id });
            }

            let registry = self
                .inner
                .engine
                .discovered_device_info_list()
                .borrow()
                .iter()
                .filter_map(|(device_unique_id, info)| {
                    match_device_with_config(&config, device_unique_id, info)
                        .map(|entry| (device_unique_id.clone(), entry))
                })
                .collect::<HashMap<_, _>>();

            let (tx, rx) = watch::channel(registry);
            let session = Arc::new(DiscoverySession { config, sender: tx });

            let _ = sessions.insert(service_id, session);
            rx
        };

        crate::analytics::get_logger().log(crate::analytics::AnalyticsEvent::DiscoveryStarted {
            service_id: service_id.as_u128().into(),
            visibility_scope,
        });

        if let Err(e) = self.inner.update_engine_and_wake_up_locked().await {
            let mut sessions = self.inner.sessions.write().await;
            let _ = sessions.remove(&service_id);
            error!("DiscoveryManagerV2: failed to update engine and wake up for service {service_id:?}: {e:?}");
            crate::analytics::get_logger().log(
                crate::analytics::AnalyticsEvent::DiscoveryStopped {
                    service_id: service_id.as_u128().into(),
                    error: Some((&e).into()),
                },
            );
            return Err(e);
        }

        Ok(rx)
    }

    async fn stop_discovery(&self, service_id: ServiceId) {
        info!("DiscoveryManagerV2: stop_discovery for service {service_id:?}");
        let _lock = self.inner.global_lock.lock().await;

        let _removed = {
            let mut sessions = self.inner.sessions.write().await;
            sessions.remove(&service_id)
        };

        if _removed.is_some() {
            crate::analytics::get_logger().log(
                crate::analytics::AnalyticsEvent::DiscoveryStopped {
                    service_id: service_id.as_u128().into(),
                    error: None,
                },
            );
        }

        if let Err(e) = self.inner.update_engine_and_wake_up_locked().await {
            warn!("Failed to update engine and wake up after stopping discovery: {e:?}");
        }
    }

    async fn get_out_of_band_discovery_payload(
        &self,
        service_id: crate::api::ServiceId,
    ) -> crate::discovery::Result<OutOfBandDiscoveryPayload> {
        // Verify discovery session exists
        {
            let sessions = self.inner.sessions.read().await;
            if !sessions.contains_key(&service_id) {
                return Err(crate::discovery::DiscoveryError::NotFound(service_id));
            }
        }

        // TODO: Raise visibility to Contact temporarily.
        let (payload_str, _handle) = self.inner.codec.encode_oob_payload()?;
        Ok(OutOfBandDiscoveryPayload::new(payload_str.into_bytes(), std::time::SystemTime::now()))
    }

    async fn on_out_of_band_discovery_payload(
        &self,
        service_id: crate::api::ServiceId,
        data: OutOfBandDiscoveryPayload,
    ) -> crate::discovery::Result<()> {
        // Verify discovery session exists
        {
            let sessions = self.inner.sessions.read().await;
            if !sessions.contains_key(&service_id) {
                return Err(crate::discovery::DiscoveryError::NotFound(service_id));
            }
        }

        let payload_str = std::str::from_utf8(data.payload())
            .map_err(|_| crate::discovery::DiscoveryError::InvalidUtf8Payload)?;
        let _ = self.inner.codec.decode_oob_payload(payload_str)?;
        Ok(())
    }
}

struct ManagerInner {
    engine: Arc<dyn DiscoveryEngine>,
    wake_up_adv: Arc<dyn WakeupAdv>,
    codec: Arc<dyn Codec>,
    sessions: RwLock<HashMap<ServiceId, Arc<DiscoverySession>>>,
    global_lock: AsyncMutex<()>,
}

impl ManagerInner {
    async fn update_engine_and_wake_up_locked(&self) -> crate::discovery::Result<()> {
        let (requests, max_priority) = {
            let sessions = self.sessions.read().await;
            let requests: HashMap<_, _> = sessions
                .values()
                .map(|session| (session.config.service_id(), session.config.visibility_scope()))
                .collect();

            let priority = if sessions.is_empty() {
                DiscoveryEnginePriority::Off
            } else {
                // For now, always use Active if any discovery is running.
                // In the future, we might want to allow configuring priority in DiscoveryConfig.
                DiscoveryEnginePriority::Active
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
        info: &DiscoveredDeviceInfo,
    ) -> Option<DiscoveredDeviceRegistry> {
        match_device_with_config(&self.config, device_unique_id, info)
    }
}

fn match_device_with_config(
    config: &DiscoveryConfig,
    device_unique_id: &DeviceUniqueId,
    info: &DiscoveredDeviceInfo,
) -> Option<DiscoveredDeviceRegistry> {
    let properties = info.device_properties.as_ref()?;

    // Match scope: either config visibility allows it, or the handle is temporary
    let (scope, handle) = properties
        .identity_handle_map
        .iter()
        .filter(|(&scope, _)| {
            config.visibility_scope() >= scope.to_visibility_scope()
                || scope == DiscoveryCredentialScope::Temporary
        })
        .min_by_key(|(&scope, _)| scope.to_visibility_scope())
        .map(|(&scope, handle_opt)| (scope.to_visibility_scope(), handle_opt.clone()))?;

    let (matched_scope, identity_handle) = (scope, handle);

    // Match service ID
    let service_specific_info =
        properties.service_id_specific_info_mapping.get(&config.service_id())?;

    let mut hasher = DefaultHasher::new();
    device_unique_id.hash(&mut hasher);
    config.service_id().hash(&mut hasher);
    let id = hasher.finish();

    Some(DiscoveredDeviceRegistry {
        device: DeviceInfo::new(
            id,
            properties.device_name.clone(),
            properties.is_device_name_truncated,
            properties.device_image_url.clone(),
            properties.device_type,
            matched_scope,
        ),
        device_unique_id: device_unique_id.clone(),
        identity_handle,
        service_specific_info: service_specific_info.clone(),
        discovery_time: info.discovery_time,
        medium: info.discovery_medium,
    })
}
