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

/// Module for service dependencies in V2.
pub mod dependencies;
pub(crate) mod discovery_handler;
pub(crate) mod registration_handler;

use crate::api::{
    DeviceToDeviceError, DeviceToDeviceInteractionClient, DiscoveredDeviceHandler, DiscoveryConfig,
    RegisteredService, ServiceConfig,
};
use crate::discovery::DiscoveryManager;
use crate::service::discovery_handler::DiscoveredDeviceHandlerImpl;
use crate::service::registration_handler::RegisteredServiceImpl;
use crate::service_registration::ServiceRegistrationManager;
use crate::session::SessionManager;
use crate::system_state::SystemStateProvider;
use async_trait::async_trait;
use identity_manager::{
    api::{IdentityManager, SettingsChangesReceiver},
    types::{IdentityProviderConfig, Settings as LocalSettings},
};
use std::sync::Arc;

/// The central service for the new Device-to-Device API.
#[derive(Clone)]
pub struct BetoCoreService {
    discovery_manager: Arc<dyn DiscoveryManager>,
    registration_manager: Arc<dyn ServiceRegistrationManager>,
    session_manager: Arc<dyn SessionManager>,
    _system_state_provider: Arc<dyn SystemStateProvider>,
    identity_manager: Arc<dyn IdentityManager>,
}

impl BetoCoreService {
    /// Creates a new `BetoCoreServiceV2`.
    pub(crate) fn new(
        discovery_manager: Arc<dyn DiscoveryManager>,
        registration_manager: Arc<dyn ServiceRegistrationManager>,
        session_manager: Arc<dyn SessionManager>,
        system_state_provider: Arc<dyn SystemStateProvider>,
        identity_manager: Arc<dyn IdentityManager>,
    ) -> Self {
        Self {
            discovery_manager,
            registration_manager,
            session_manager,
            _system_state_provider: system_state_provider,
            identity_manager,
        }
    }
}

#[async_trait]
impl DeviceToDeviceInteractionClient for BetoCoreService {
    async fn register_service(
        &self,
        service_config: ServiceConfig,
    ) -> Result<Box<dyn RegisteredService>, DeviceToDeviceError> {
        let service_id = service_config.service_id();
        self.registration_manager
            .register_service(service_config)
            .await
            .map_err(|e| DeviceToDeviceError::ServiceRegistrationFailure(e.to_string()))?;

        let server_session_receiver = self.session_manager.register_server_listener(service_id);

        Ok(Box::new(RegisteredServiceImpl::new(
            service_id,
            self.registration_manager.clone(),
            server_session_receiver,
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
            self.session_manager.clone(),
            self.discovery_manager.clone(),
            service_id,
        )))
    }
}

#[async_trait]
impl crate::api::IdentityManagerClient for BetoCoreService {
    fn register_identity_provider(
        &self,
        provider: Box<dyn identity_provider::api::IdentityProvider>,
        config: IdentityProviderConfig,
    ) {
        self.identity_manager.register_identity_provider(provider, config);
    }

    async fn unregister_identity_provider(
        &self,
        provider_name: unified_protocol_common::ProviderName,
    ) {
        self.identity_manager.unregister_identity_provider(provider_name).await;
    }

    async fn set_settings(&self, settings: LocalSettings) -> Result<(), crate::BetoCoreError> {
        Ok(self.identity_manager.set_settings(settings).await?)
    }

    fn get_settings(&self) -> Result<LocalSettings, crate::BetoCoreError> {
        Ok(self.identity_manager.get_settings()?)
    }

    fn subscribe_to_settings_changes(&self) -> SettingsChangesReceiver {
        self.identity_manager.subscribe_to_settings_changes()
    }

    async fn forget_saved_device(&self, record_id: u64) -> Result<(), crate::BetoCoreError> {
        Ok(self.identity_manager.forget_saved_device(record_id).await?)
    }
}
