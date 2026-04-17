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

//! This module defines the core trait for service registration.

pub(crate) mod engine;
pub(crate) mod instant_on_lost;
pub(crate) mod manager;
pub(crate) mod scheme_encoder;
pub(crate) mod server_config;
pub(crate) mod state_manager;

use crate::api::{AuthenticationPolicy, QrCodeData, ServiceConfig, ServiceId, VisibilityScope};
use crate::broadcast::wakeup_scan;
use async_trait::async_trait;
use identity_codec::api_v2::ServiceSpecificInfo;
use std::collections::{HashMap, HashSet};
use thiserror::Error;
use tokio::sync::{oneshot, watch};

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActiveServiceConfig {
    pub(crate) visibility_scope: VisibilityScope,
    pub(crate) authorization_policy: AuthenticationPolicy,
    pub(crate) unsecured_metadata: Option<Vec<u8>>,
}

/// Manages service registration for the new API (V2).
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub(crate) trait ServiceRegistrationManagerV2: Send + Sync {
    /// Registers a service with the specified configuration.
    ///
    /// This makes the current device discoverable to others looking for the specified service ID.
    async fn register_service(&self, config: ServiceConfig)
        -> Result<(), ServiceRegistrationError>;

    /// Unregisters a service and stops advertising.
    async fn unregister_service(&self, service_id: ServiceId);

    /// Makes the service visible publicly temporarily for 10 minutes.
    ///
    /// This is typically used when the user explicitly triggers a "make me discoverable"
    /// action. Returns a receiver that fires when the temporary visibility expires.
    async fn request_temporary_public_visibility(
        &self,
        service_id: ServiceId,
    ) -> Result<oneshot::Receiver<()>, ServiceRegistrationError>;

    /// Cancels a previous request for temporary public visibility.
    async fn cancel_temporary_public_visibility(&self, service_id: ServiceId);

    /// Generates a QR code payload for this service.
    fn get_qr_code_payload(
        &self,
        service_id: ServiceId,
    ) -> Result<QrCodeData, ServiceRegistrationError>;

    /// Notifies the service that a QR code from a client has been scanned locally.
    fn on_qr_code_payload(&self, service_id: ServiceId, data: QrCodeData);

    /// Sets unsecured metadata to be sent to clients before authentication.
    fn set_unsecured_metadata(&self, service_id: ServiceId, data: Option<Vec<u8>>);

    /// Provides a watch receiver that reports a set of service IDs for which a public wake-up
    /// advertisement has been observed.
    fn on_wakeup_observed(&self) -> watch::Receiver<HashSet<ServiceId>>;
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServiceInfo {
    pub(crate) service_id: ServiceId,
    pub(crate) service_specific_info: Option<ServiceSpecificInfo>,
}

/// Defines the internal interface for a broadcast engine for the new API (V2).
#[cfg_attr(test, mockall::automock)]
#[async_trait]
#[allow(dead_code)]
pub(crate) trait BroadcastEngineV2: Send + Sync {
    /// Sets the full set of registered services. The engine is responsible for
    /// encoding different groups of requests into advertisement sections.
    async fn set_requests(
        &self,
        request: HashMap<VisibilityScope, Vec<ServiceInfo>>,
    ) -> crate::broadcast::Result<()>;

    /// Called when the wakeup state changes, allowing the engine to rotate salt/identity
    /// or adjust advertisement parameters for matching services.
    async fn on_wake_up_state_changed(&self, state: wakeup_scan::WakeupScanState);
}

/// Errors that can occur during service registration.
#[derive(Debug, Error)]
#[allow(dead_code)]
pub(crate) enum ServiceRegistrationError {
    /// The service ID is already registered.
    #[error("Service ID already registered: {0:?}")]
    AlreadyRegistered(ServiceId),
    /// The service ID was not found.
    #[error("Service ID not found: {0:?}")]
    NotFound(ServiceId),
    /// An internal error occurred.
    #[error("Internal error: {0}")]
    Internal(String),
}

#[allow(unused, unused_results, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[cfg(test)]
mod tests;
