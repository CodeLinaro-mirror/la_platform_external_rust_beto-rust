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

//! Implementation of the BetoCoreService for the new V2 API.

/// Module for service dependencies in V2.
pub mod dependencies;
pub(crate) mod discovery_handler;
pub(crate) mod registration_handler;

use crate::api::{
    DeviceToDeviceError, DeviceToDeviceInteractionClient, DiscoveredDeviceHandler, DiscoveryConfig,
    RegisteredService, ServiceConfig,
};
use crate::discovery::DiscoveryManagerV2;
use crate::service_registration::ServiceRegistrationManagerV2;
use crate::service_v2::discovery_handler::DiscoveredDeviceHandlerImpl;
use crate::service_v2::registration_handler::RegisteredServiceImpl;
#[cfg(feature = "session_v1")]
use crate::session::SessionManagerV1;
#[cfg(feature = "session_v2")]
use crate::session::{ClientSessionManager, ServerSessionManager};
use crate::system_state::SystemStateProvider;
use async_trait::async_trait;
use std::sync::Arc;

/// The central service for the new Device-to-Device API (V2).
#[derive(Clone)]
pub struct BetoCoreServiceV2 {
    discovery_manager: Arc<dyn DiscoveryManagerV2>,
    registration_manager: Arc<dyn ServiceRegistrationManagerV2>,
    #[cfg(feature = "session_v1")]
    session_manager: Arc<dyn SessionManagerV1>,
    #[cfg(feature = "session_v2")]
    client_session_manager: Arc<dyn ClientSessionManager>,
    #[cfg(feature = "session_v2")]
    server_session_manager: Arc<dyn ServerSessionManager>,
    _system_state_provider: Arc<dyn SystemStateProvider>,
}

impl BetoCoreServiceV2 {
    /// Creates a new `BetoCoreServiceV2`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        discovery_manager: Arc<dyn DiscoveryManagerV2>,
        registration_manager: Arc<dyn ServiceRegistrationManagerV2>,
        #[cfg(feature = "session_v1")] session_manager: Arc<dyn SessionManagerV1>,
        #[cfg(feature = "session_v2")] client_session_manager: Arc<dyn ClientSessionManager>,
        #[cfg(feature = "session_v2")] server_session_manager: Arc<dyn ServerSessionManager>,
        system_state_provider: Arc<dyn SystemStateProvider>,
    ) -> Self {
        Self {
            discovery_manager,
            registration_manager,
            #[cfg(feature = "session_v1")]
            session_manager,
            #[cfg(feature = "session_v2")]
            client_session_manager,
            #[cfg(feature = "session_v2")]
            server_session_manager,
            _system_state_provider: system_state_provider,
        }
    }
}

#[async_trait]
impl DeviceToDeviceInteractionClient for BetoCoreServiceV2 {
    async fn register_service(
        &self,
        service_config: ServiceConfig,
    ) -> Result<Box<dyn RegisteredService>, DeviceToDeviceError> {
        let service_id = service_config.service_id();
        self.registration_manager
            .register_service(service_config)
            .await
            .map_err(|e| DeviceToDeviceError::ServiceRegistrationFailure(e.to_string()))?;

        Ok(Box::new(RegisteredServiceImpl::new(
            service_id,
            self.registration_manager.clone(),
            #[cfg(feature = "session_v1")]
            self.session_manager.clone(),
            #[cfg(feature = "session_v2")]
            self.server_session_manager.clone(),
        )))
    }

    async fn start_discovery(
        &self,
        discovery_config: DiscoveryConfig,
    ) -> Result<Box<dyn DiscoveredDeviceHandler>, DeviceToDeviceError> {
        let service_id = discovery_config.service_id();
        let registry_receiver = self
            .discovery_manager
            .start_discovery(discovery_config)
            .await
            .map_err(|e| DeviceToDeviceError::DiscoveryFailure(e.to_string()))?;

        Ok(Box::new(DiscoveredDeviceHandlerImpl::new(
            registry_receiver,
            #[cfg(feature = "session_v1")]
            self.session_manager.clone(),
            #[cfg(feature = "session_v2")]
            self.client_session_manager.clone(),
            self.discovery_manager.clone(),
            service_id,
        )))
    }
}
