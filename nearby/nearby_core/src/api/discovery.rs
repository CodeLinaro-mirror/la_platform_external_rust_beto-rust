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
    AuthenticationPolicy, AuthenticationResult, ClientSession, DeviceInfo, DeviceToDeviceError,
    OptimizationProfile, OutOfBandDiscoveryPayload, ServiceId, VisibilityScope,
};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// Configuration for the discovery of a specific service.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct DiscoveryConfig {
    service_id: ServiceId,
    visibility_scope: VisibilityScope,
}
impl DiscoveryConfig {
    /// Creates a new `DiscoveryConfig` for the specified service.
    pub fn new(service_id: ServiceId, visibility_scope: VisibilityScope) -> Self {
        Self { service_id, visibility_scope }
    }

    /// The unique identifier for the service to discover.
    pub fn service_id(&self) -> ServiceId {
        self.service_id
    }

    /// Returns the maximum visibility scope.
    pub fn visibility_scope(&self) -> VisibilityScope {
        self.visibility_scope
    }
}

/// Configuration for a Nearby discovery session.
///
/// This struct specifies the parameters for an active discovery process,
/// including which service to look for and how to optimize the discovery.
#[derive(Debug, Clone, Default)]
pub struct SessionConfig {
    /// Whether concurrent sessions with multiple devices are expected.
    expect_concurrent_sessions: bool,
    /// Optional unsecured metadata to be broadcast during discovery.
    unsecured_metadata: Option<Vec<u8>>,
    /// Optional authentication policy to apply to established sessions.
    authentication_policy: Option<AuthenticationPolicy>,
}

impl SessionConfig {
    /// Creates a new `SessionConfig`.
    pub fn new(
        expect_concurrent_sessions: bool,
        unsecured_metadata: Option<Vec<u8>>,
        authentication_policy: Option<AuthenticationPolicy>,
    ) -> Self {
        Self { expect_concurrent_sessions, unsecured_metadata, authentication_policy }
    }

    /// Returns whether concurrent sessions are expected.
    pub fn expect_concurrent_sessions(&self) -> bool {
        self.expect_concurrent_sessions
    }

    /// Returns the unsecured metadata, if any.
    pub fn unsecured_metadata(&self) -> Option<&[u8]> {
        self.unsecured_metadata.as_deref()
    }

    /// Returns the authentication policy, if any.
    pub fn authentication_policy(&self) -> Option<AuthenticationPolicy> {
        self.authentication_policy.clone()
    }
}

/// A handler for managing a discovery session and receiving discovered devices.
#[async_trait]
pub trait DiscoveredDeviceHandler: Send + Sync {
    /// Returns a receiver of a list of `DiscoveredDevice`.
    fn discovered_devices(&self) -> watch::Receiver<Vec<Arc<dyn DiscoveredDevice>>>;

    /// Returns an out-of-band discovery payload for this discovery session.
    async fn get_out_of_band_discovery_payload(
        &self,
    ) -> Result<OutOfBandDiscoveryPayload, DeviceToDeviceError>;

    /// Notifies the discovery session that an out-of-band discovery payload from a target has been scanned/received.
    async fn on_out_of_band_discovery_payload(
        &self,
        data: OutOfBandDiscoveryPayload,
    ) -> Result<(), DeviceToDeviceError>;

    /// Stops the discovery operation.
    ///
    /// This method terminates the search for nearby devices and releases associated resources.
    async fn close(self: Box<Self>);
}

#[async_trait]
/// Represents a device discovered during a discovery session.
pub trait DiscoveredDevice: Send + Sync {
    /// Returns the device information.
    fn device_info(&self) -> &DeviceInfo;

    /// Optional service-specific information provided by the discovered service.
    fn service_specific_info(&self) -> Option<&[u8]>;

    /// Creates a new session with a nearby device.
    ///
    /// This method initiates a connection to the associated device and returns an authentication
    /// result. The authentication process may require user interaction (e.g., PIN comparison).
    ///
    /// Negotiating the medium is a heavyweight operation and may trigger radio medium
    /// and bandwidth upgrades or downgrades based on the optimization profile.
    ///
    /// # Arguments
    /// * `optimization_profile` - The optimization profile for the session.
    /// * `session_config` - The session configuration.
    /// * `cancellation_token` - A token to cancel the request.
    ///
    /// # Returns
    /// A [Result] containing the [AuthenticationResult] on success.
    async fn create_session(
        &self,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
        cancellation_token: CancellationToken,
    ) -> Result<AuthenticationResult<Box<dyn ClientSession>>, DeviceToDeviceError>;
}
