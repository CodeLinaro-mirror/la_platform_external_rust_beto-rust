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

use crate::api::{
    AuthenticationResult, DeviceInfo, DeviceToDeviceError, DiscoveredDevice,
    DiscoveredDeviceHandler, HighBandwidthClientSession, OptimizationProfile, ServiceId,
    SessionConfig, SmallMessageClientSession,
};
use crate::discovery::{DeviceUniqueId, DiscoveredDeviceRegistry, DiscoveryManagerV2};
#[cfg(feature = "session_v2")]
use crate::session::ClientSessionManager;
#[cfg(feature = "session_v1")]
use crate::session::SessionManagerV1;
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Implementation of [`DiscoveredDeviceHandler`] that manages the discovery session.
pub(crate) struct DiscoveredDeviceHandlerImpl {
    devices_receiver: watch::Receiver<Vec<Arc<dyn DiscoveredDevice>>>,
    update_task: JoinHandle<()>,
    discovery_manager: Arc<dyn DiscoveryManagerV2>,
    service_id: ServiceId,
}

impl DiscoveredDeviceHandlerImpl {
    /// Creates a new `DiscoveredDeviceHandlerImpl`.
    pub fn new(
        mut registry_receiver: watch::Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceRegistry>>,
        #[cfg(feature = "session_v1")] session_manager: Arc<dyn SessionManagerV1>,
        #[cfg(feature = "session_v2")] session_manager: Arc<dyn ClientSessionManager>,
        discovery_manager: Arc<dyn DiscoveryManagerV2>,
        service_id: ServiceId,
    ) -> Self {
        let (tx, rx) = watch::channel(Self::transform_registry(
            &registry_receiver.borrow(),
            &session_manager,
            service_id,
        ));

        let update_task = tokio::spawn({
            let session_manager = session_manager.clone();
            async move {
                loop {
                    let devices = {
                        let registry = registry_receiver.borrow_and_update();
                        Self::transform_registry(&registry, &session_manager, service_id)
                    };
                    tx.send_modify(|m| *m = devices);
                    if registry_receiver.changed().await.is_err() {
                        break;
                    }
                }
            }
        });

        Self { devices_receiver: rx, update_task, discovery_manager, service_id }
    }

    fn transform_registry(
        registry: &HashMap<DeviceUniqueId, DiscoveredDeviceRegistry>,
        #[cfg(feature = "session_v1")] session_manager: &Arc<dyn SessionManagerV1>,
        #[cfg(feature = "session_v2")] session_manager: &Arc<dyn ClientSessionManager>,
        service_id: ServiceId,
    ) -> Vec<Arc<dyn DiscoveredDevice>> {
        registry
            .values()
            .map(|r| {
                let device: Arc<dyn DiscoveredDevice> = Arc::new(DiscoveredDeviceImpl::new(
                    r.clone(),
                    session_manager.clone(),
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

    async fn close(self: Box<Self>) {
        self.update_task.abort();
        self.discovery_manager.stop_discovery(self.service_id).await;
    }
}

/// Implementation of [`DiscoveredDevice`] that represents a discovered nearby device.
pub(crate) struct DiscoveredDeviceImpl {
    registry: DiscoveredDeviceRegistry,
    #[cfg(feature = "session_v1")]
    session_manager: Arc<dyn SessionManagerV1>,
    #[cfg(feature = "session_v2")]
    session_manager: Arc<dyn ClientSessionManager>,
    service_id: ServiceId,
}

impl DiscoveredDeviceImpl {
    /// Creates a new `DiscoveredDeviceImpl`.
    pub fn new(
        registry: DiscoveredDeviceRegistry,
        #[cfg(feature = "session_v1")] session_manager: Arc<dyn SessionManagerV1>,
        #[cfg(feature = "session_v2")] session_manager: Arc<dyn ClientSessionManager>,
        service_id: ServiceId,
    ) -> Self {
        Self { registry, session_manager, service_id }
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

    async fn create_small_message_session(
        &self,
        session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn SmallMessageClientSession>>, DeviceToDeviceError> {
        self.session_manager
            .create_small_message_session(
                self.service_id,
                self.registry.device_unique_id.clone(),
                self.registry.identity_handle.clone(),
                session_config,
            )
            .await
    }

    async fn create_high_bandwidth_session(
        &self,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn HighBandwidthClientSession>>, DeviceToDeviceError>
    {
        self.session_manager
            .create_high_bandwidth_session(
                self.service_id,
                self.registry.device_unique_id.clone(),
                self.registry.identity_handle.clone(),
                optimization_profile,
                session_config,
            )
            .await
    }
}
