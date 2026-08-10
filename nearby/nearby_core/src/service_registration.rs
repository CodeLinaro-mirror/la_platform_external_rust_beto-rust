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

pub(crate) mod cache;
pub(crate) mod engine;
pub(crate) mod instant_on_lost;
pub(crate) mod manager;
pub(crate) mod scheme_encoder;
pub(crate) mod server_config;
pub(crate) mod state_manager;

use crate::api::{
    AuthenticationPolicy, OutOfBandDiscoveryPayload, ServiceConfig, ServiceId, VisibilityScope,
};
use crate::medium::MediumError;
use async_trait::async_trait;
use identity_codec::api::ServiceSpecificInfo;
use identity_codec::errors::{DecodingWithVisibilityError, EncodingWithVisibilityError};
use identity_manager::types::IdentityHandle;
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

/// A specialized `Result` type for broadcast operations.
pub type Result<T> = std::result::Result<T, ServiceRegistrationError>;

/// Manages service registration for the new API (V2).
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub(crate) trait ServiceRegistrationManager: Send + Sync {
    /// Registers a service with the specified configuration.
    ///
    /// This makes the current device discoverable to others looking for the specified service ID.
    async fn register_service(&self, config: ServiceConfig) -> Result<()>;

    /// Unregisters a service and stops advertising.
    async fn unregister_service(&self, service_id: ServiceId);

    /// Makes the service visible publicly temporarily for 10 minutes.
    ///
    /// This is typically used when the user explicitly triggers a "make me discoverable"
    /// action. Returns a receiver that fires when the temporary visibility expires.
    async fn request_temporary_public_visibility(
        &self,
        service_id: ServiceId,
    ) -> Result<oneshot::Receiver<()>>;

    /// Cancels a previous request for temporary public visibility.
    async fn cancel_temporary_public_visibility(&self, service_id: ServiceId);

    /// Generates an out-of-band discovery payload for this active registration.
    async fn get_out_of_band_discovery_payload(
        &self,
        service_id: ServiceId,
    ) -> Result<OutOfBandDiscoveryPayload>;

    /// Notifies the service that an out-of-band discovery payload from a client has been received locally.
    async fn on_out_of_band_discovery_payload(
        &self,
        service_id: ServiceId,
        data: OutOfBandDiscoveryPayload,
    ) -> Result<()>;

    /// Sets unsecured metadata to be sent to clients before authentication.
    fn set_unsecured_metadata(&self, service_id: ServiceId, data: Option<Vec<u8>>);

    /// Provides a watch receiver that reports a set of service IDs for which a public wake-up
    /// advertisement has been observed.
    fn on_wakeup_observed(&self) -> watch::Receiver<HashSet<ServiceId>>;

    /// Records that a service ID was used (e.g., connected or registered).
    fn record_service_use(&self, service_id: ServiceId);
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServiceInfo {
    pub(crate) service_id: ServiceId,
    pub(crate) service_specific_info: Option<ServiceSpecificInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TemporaryCredentialInfo {
    pub(crate) handles: Vec<IdentityHandle>,
    pub(crate) service_specific_info: Option<ServiceSpecificInfo>,
}

/// Defines the internal interface for a broadcast engine for the new API (V2).
#[cfg_attr(test, mockall::automock)]
#[async_trait]
#[allow(dead_code)]
pub(crate) trait BroadcastEngine: Send + Sync {
    /// Sets the full set of registered services. The engine is responsible for
    /// encoding different groups of requests into advertisement sections.
    async fn set_requests(
        &self,
        request: HashMap<VisibilityScope, Vec<ServiceInfo>>,
        temp_credentials: HashMap<ServiceId, TemporaryCredentialInfo>,
    ) -> Result<()>;

    /// Called when the wakeup state changes, allowing the engine to rotate salt/identity
    /// or adjust advertisement parameters for matching services.
    async fn on_wake_up_state_changed(&self, state: wakeup_scan::WakeupScanState);

    /// Broadcasts a 7-byte migration session ID for the specified duration, returning PSM if available.
    async fn broadcast_migration_session_id(
        &self,
        session_id: [u8; 7],
        duration: std::time::Duration,
    ) -> Result<Option<u16>>;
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
    /// An error occurred while updating the broadcast mediums.
    #[error("Failed to update the broadcast mediums: {0}")]
    BroadcastMediumUpdateFailure(MediumError),
    /// An error occurred while configuring the connection server.
    #[error("Failed to config the connection server: {0}")]
    ServerConfigFailure(MediumError),
    /// An error occurred while encoding the advertisement bytes.
    #[error("Failed to create advertisement bytes: {0}")]
    IdentityCodec(#[from] EncodingWithVisibilityError),
    /// An error occurred during Out-Of-Band payload decoding.
    #[error("Failed to decode Out-Of-Band payload: {0}")]
    DecodingIdentityCodec(#[from] DecodingWithVisibilityError),
    /// The OOB payload is not valid UTF-8.
    #[error("OOB payload is not valid UTF-8")]
    InvalidUtf8Payload,
}

#[allow(unused, unused_results, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[cfg(test)]
mod tests;
pub(crate) mod wakeup_scan;
