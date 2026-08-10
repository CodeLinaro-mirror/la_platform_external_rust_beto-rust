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

use crate::analytics::{get_logger, AnalyticsEvent};
use crate::api::{
    AuthenticationResult, ClientSession, DeviceInfo, DeviceToDeviceError, DiscoveredDevice,
    DiscoveredDeviceHandler, OptimizationProfile, OutOfBandDiscoveryPayload, ServiceId,
    SessionConfig,
};
use crate::discovery::{DeviceUniqueId, DiscoveredDeviceRegistry, DiscoveryManager};
use crate::session::SessionManager;
use async_trait::async_trait;
use log::info;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Implementation of [`DiscoveredDeviceHandler`] that manages the discovery session.
pub(crate) struct DiscoveredDeviceHandlerImpl {
    devices_receiver: watch::Receiver<Vec<Arc<dyn DiscoveredDevice>>>,
    update_task: JoinHandle<()>,
    discovery_manager: Arc<dyn DiscoveryManager>,
    service_id: ServiceId,
}

impl DiscoveredDeviceHandlerImpl {
    /// Creates a new `DiscoveredDeviceHandlerImpl`.
    pub fn new(
        mut registry_receiver: watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceRegistry>>,
        session_manager_v2: Arc<dyn SessionManager>,
        discovery_manager: Arc<dyn DiscoveryManager>,
        service_id: ServiceId,
    ) -> Self {
        let initial_registry = registry_receiver.borrow();
        Self::log_discovery_events(&initial_registry, service_id);
        let (tx, rx) = watch::channel(Self::transform_registry(
            &initial_registry,
            &session_manager_v2,
            service_id,
        ));
        drop(initial_registry);

        let update_task = tokio::spawn({
            let session_manager_v2_clone = session_manager_v2.clone();
            async move {
                loop {
                    let devices = {
                        let registry = registry_receiver.borrow_and_update();
                        info!(
                            "DiscoveredDeviceHandlerImpl: update_task received {} registry entries for service {:?}",
                            registry.len(),
                            service_id
                        );
                        Self::log_discovery_events(&registry, service_id);
                        Self::transform_registry(&registry, &session_manager_v2_clone, service_id)
                    };
                    info!(
                        "DiscoveredDeviceHandlerImpl: sending {} transformed DiscoveredDevice items to FFI receiver",
                        devices.len()
                    );
                    tx.send_modify(|m| *m = devices);
                    if registry_receiver.changed().await.is_err() {
                        break;
                    }
                }
            }
        });

        Self { devices_receiver: rx, update_task, discovery_manager, service_id }
    }

    fn log_discovery_events(
        registry: &HashMap<DeviceUniqueId, DiscoveredDeviceRegistry>,
        service_id: ServiceId,
    ) {
        for r in registry.values() {
            get_logger().log(AnalyticsEvent::OnDeviceDiscovered {
                service_id: service_id.as_u128().into(),
                device_id: r.device.id(),
                medium: r.medium,
            });
        }
    }

    fn transform_registry(
        registry: &HashMap<DeviceUniqueId, DiscoveredDeviceRegistry>,
        session_manager_v2: &Arc<dyn SessionManager>,
        service_id: ServiceId,
    ) -> Vec<Arc<dyn DiscoveredDevice>> {
        let mut registry_values: Vec<&DiscoveredDeviceRegistry> = registry.values().collect();
        registry_values.sort_by_key(|r| (std::cmp::Reverse(r.discovery_time), r.device.id()));

        registry_values
            .into_iter()
            .map(|r| {
                let device: Arc<dyn DiscoveredDevice> = Arc::new(DiscoveredDeviceImpl::new(
                    r.clone(),
                    session_manager_v2.clone(),
                    service_id,
                ));
                device
            })
            .collect()
    }
}

#[async_trait]
impl DiscoveredDeviceHandler for DiscoveredDeviceHandlerImpl {
    fn discovered_devices(&self) -> watch::Receiver<Vec<Arc<dyn DiscoveredDevice>>> {
        self.devices_receiver.clone()
    }

    async fn get_out_of_band_discovery_payload(
        &self,
    ) -> Result<OutOfBandDiscoveryPayload, DeviceToDeviceError> {
        self.discovery_manager
            .get_out_of_band_discovery_payload(self.service_id)
            .await
            .map_err(|e| DeviceToDeviceError::DiscoveryFailure(e.to_string()))
    }

    async fn on_out_of_band_discovery_payload(
        &self,
        data: OutOfBandDiscoveryPayload,
    ) -> Result<(), DeviceToDeviceError> {
        self.discovery_manager
            .on_out_of_band_discovery_payload(self.service_id, data)
            .await
            .map_err(|e| DeviceToDeviceError::DiscoveryFailure(e.to_string()))
    }

    async fn close(self: Box<Self>) {
        self.update_task.abort();
        self.discovery_manager.stop_discovery(self.service_id).await;
    }
}

/// Implementation of [`DiscoveredDevice`] that represents a discovered nearby device.
pub(crate) struct DiscoveredDeviceImpl {
    registry: DiscoveredDeviceRegistry,
    session_manager_v2: Arc<dyn SessionManager>,
    service_id: ServiceId,
}

impl DiscoveredDeviceImpl {
    /// Creates a new `DiscoveredDeviceImpl`.
    pub fn new(
        registry: DiscoveredDeviceRegistry,
        session_manager_v2: Arc<dyn SessionManager>,
        service_id: ServiceId,
    ) -> Self {
        Self { registry, session_manager_v2, service_id }
    }
}

#[async_trait]
impl DiscoveredDevice for DiscoveredDeviceImpl {
    fn device_info(&self) -> &DeviceInfo {
        &self.registry.device
    }

    fn service_specific_info(&self) -> Option<&[u8]> {
        self.registry.service_specific_info.as_deref()
    }

    async fn create_session(
        &self,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
        cancellation_token: CancellationToken,
    ) -> Result<AuthenticationResult<Box<dyn ClientSession>>, DeviceToDeviceError> {
        self.session_manager_v2
            .create_session(
                self.service_id,
                self.registry.device_unique_id.clone(),
                self.registry.identity_handle.clone(),
                optimization_profile,
                session_config,
                cancellation_token,
            )
            .await
            .map_err(|e| DeviceToDeviceError::ConnectionFailure(e.to_string()))
    }
}
