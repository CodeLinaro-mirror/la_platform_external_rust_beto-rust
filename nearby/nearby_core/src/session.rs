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

//! This module defines the core trait for managing sessions.

pub(crate) mod client_sessions;
mod data_link;
pub(crate) mod server_session;
pub(crate) mod session_manager;
pub(crate) mod session_manager_v1;
pub(crate) mod transport;

use crate::api::{
    AuthenticationResult, DeviceToDeviceError, HighBandwidthClientSession, OptimizationProfile,
    ServerAuthenticationResult, ServiceId as ServiceIdV2, SessionConfig, SmallMessageClientSession,
};
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::medium::MediumManager;
use async_trait::async_trait;
use std::sync::Arc;

/// Manages sessions for the new API (V2).
#[allow(dead_code)]
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub(crate) trait SessionManagerV1: Send + Sync {
    /// Initiates a new small-message session.
    async fn create_small_message_session(
        &self,
        service_id: ServiceIdV2,
        device_unique_id: DeviceUniqueId,
        identity_handle: Option<IdentityHandle>,
        session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn SmallMessageClientSession>>, DeviceToDeviceError>;

    /// Initiates a new high-bandwidth session.
    async fn create_high_bandwidth_session(
        &self,
        service_id: ServiceIdV2,
        device_unique_id: DeviceUniqueId,
        identity_handle: Option<IdentityHandle>,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn HighBandwidthClientSession>>, DeviceToDeviceError>;

    /// Retrieves the next incoming session for a registered service.
    async fn next_server_session(
        &self,
        service_id: ServiceIdV2,
    ) -> Option<ServerAuthenticationResult>;
}

/// Manages outgoing client sessions and handles secure authentication.
#[allow(dead_code)]
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub(crate) trait ClientSessionManager: Send + Sync {
    /// Initiates a new small-message session.
    async fn create_small_message_session(
        &self,
        service_id: ServiceIdV2,
        device_unique_id: DeviceUniqueId,
        identity_handle: Option<IdentityHandle>,
        session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn SmallMessageClientSession>>, DeviceToDeviceError>;

    /// Initiates a new high-bandwidth session.
    async fn create_high_bandwidth_session(
        &self,
        service_id: ServiceIdV2,
        device_unique_id: DeviceUniqueId,
        identity_handle: Option<IdentityHandle>,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn HighBandwidthClientSession>>, DeviceToDeviceError>;

    // TODO: expose outgoing device link status so that discovery engine can decide when to stop discovery.
}

/// Manages incoming server sessions and handles socket listeners.
#[allow(dead_code)]
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub(crate) trait ServerSessionManager: Send + Sync {
    /// Retrieves the next incoming session for a registered service.
    async fn next_server_session(
        &self,
        service_id: ServiceIdV2,
    ) -> Option<ServerAuthenticationResult>;

    /// Listens to the medium manager's server socket to setup new transports and DeviceConnections.
    async fn listen_server_sockets(&self);

    // TODO: expose incoming device link status so that broadcast engine can decide when to stop broadcasting.
}

#[allow(dead_code)]
pub(crate) fn create_session_manager(
    _medium_manager: Arc<dyn MediumManager>,
) -> (Arc<dyn ClientSessionManager>, Arc<dyn ServerSessionManager>) {
    todo!()
}
