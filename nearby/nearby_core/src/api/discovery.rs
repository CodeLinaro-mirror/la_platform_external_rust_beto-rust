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
    AuthenticationPolicy, AuthenticationResult, DeviceInfo, DeviceToDeviceError,
    HighBandwidthClientSession, OptimizationProfile, ServiceId, SmallMessageClientSession,
    VisibilityScope,
};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::watch;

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
        self.authentication_policy
    }
}

/// A handler for managing a discovery session and receiving discovered devices.
#[async_trait]
pub trait DiscoveredDeviceHandler: Send + Sync {
    /// Returns a receiver of a list of `DiscoveredDevice`.
    fn discovered_devices(&self) -> watch::Receiver<Vec<Arc<dyn DiscoveredDevice>>>;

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
    async fn create_small_message_session(
        &self,
        session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn SmallMessageClientSession>>, DeviceToDeviceError>;

    /// Creates a session with the discovered device for high bandwidth communication (HTTP/3).
    /// Discovery must be active/running when this method is called to successfully establish the
    /// connection.
    ///
    /// Negotiating a high-bandwidth medium is a heavyweight operation and may trigger radio medium
    /// and bandwidth upgrades. This can add setup time if a high-bandwidth medium is not already
    /// available.
    ///
    ///
    /// High-bandwidth sessions can be expensive in terms of power and should only be held when high
    /// throughput is needed.
    /// If the app sets {expectConcurrentSessions} to true the system will also handle negotiating
    /// the highest possible bandwidth between multiple other devices and may migrate the session
    /// between mediums to support as many devices as possible.
    async fn create_high_bandwidth_session(
        &self,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn HighBandwidthClientSession>>, DeviceToDeviceError>;
}
