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

#[cfg(feature = "v0_3")]
#[allow(dead_code)]
pub(crate) mod v0_3;

#[cfg(feature = "v0_3")]
#[allow(unused_imports)]
pub(crate) use v0_3::{create_session_manager, SessionError, SessionManager};

#[cfg(not(feature = "v0_3"))]
mod client_sessions;
#[cfg(not(feature = "v0_3"))]
mod connection_info_monitor;
#[cfg(not(feature = "v0_3"))]
pub(crate) mod data_link;
#[cfg(not(feature = "v0_3"))]
mod device_session;
#[cfg(not(feature = "v0_3"))]
mod pin_compare_handler;
#[cfg(not(feature = "v0_3"))]
mod server_session;
#[cfg(not(feature = "v0_3"))]
pub(crate) mod session_manager;
#[cfg(not(feature = "v0_3"))]
mod transport;

#[cfg(not(feature = "v0_3"))]
use crate::api::{
    AuthenticationResult, ClientSession, DeviceToDeviceError, OptimizationProfile,
    ServerAuthenticationResult, ServiceId as ServiceIdV2, SessionConfig,
};
#[cfg(not(feature = "v0_3"))]
use crate::discovery::{DeviceUniqueId, IdentityHandle};
#[cfg(not(feature = "v0_3"))]
use async_trait::async_trait;
#[cfg(not(feature = "v0_3"))]
use data_link::DataLinkError;
#[cfg(not(feature = "v0_3"))]
use identity_manager::api::Authentication;
#[cfg(not(feature = "v0_3"))]
use tokio_util::sync::CancellationToken;
#[cfg(not(feature = "v0_3"))]
use transport::TransportError;
#[cfg(not(feature = "v0_3"))]
use unified_protocol_common::IOContext;

/// Manages both client and server sessions and handles secure authentication and socket listeners.
#[cfg(not(feature = "v0_3"))]
#[allow(dead_code)]
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub(crate) trait SessionManager: Send + Sync {
    /// Initiates a new client session.
    async fn create_session(
        &self,
        service_id: ServiceIdV2,
        device_unique_id: DeviceUniqueId,
        identity_handle: Option<IdentityHandle>,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
        cancellation_token: CancellationToken,
    ) -> Result<AuthenticationResult<Box<dyn ClientSession>>, SessionError>;

    /// Registers a listener for incoming server sessions and returns a receiver.
    fn register_server_listener(
        &self,
        service_id: ServiceIdV2,
    ) -> tokio::sync::mpsc::Receiver<ServerAuthenticationResult>;
}

#[cfg(not(feature = "v0_3"))]
#[allow(dead_code)]
pub(crate) fn create_session_manager(
    medium_manager: std::sync::Arc<dyn crate::medium::MediumManager>,
    connection_info_listener: tokio::sync::watch::Receiver<
        std::collections::HashMap<DeviceUniqueId, Vec<crate::medium::ConnectionInfo>>,
    >,
    active_service_configs: tokio::sync::watch::Receiver<
        std::collections::HashMap<
            crate::api::ServiceId,
            crate::service_registration::ActiveServiceConfig,
        >,
    >,
    identity_authenticator: std::sync::Arc<dyn Authentication>,
    io_context: IOContext,
) -> std::sync::Arc<dyn SessionManager> {
    let transport_factory = Box::new(crate::session::transport::TransportFactoryImpl::new(
        active_service_configs,
        identity_authenticator,
    ));
    let session_manager = crate::session::session_manager::SessionManagerImpl::new(
        transport_factory,
        medium_manager,
        connection_info_listener,
        io_context,
    );
    std::sync::Arc::new(session_manager)
}

/// Error returned by session operations.
#[cfg(not(feature = "v0_3"))]
#[derive(thiserror::Error, Debug, Clone)]
pub(crate) enum SessionError {
    /// Error originating from the L4 transport layer (e.g., authentication failure, unknown control message).
    #[error("transport error: {0}")]
    Transport(#[from] TransportError),
    /// Error originating from the L2 data link layer (e.g., physical connection failure, resource busy).
    #[error("data link error: {0}")]
    DataLink(#[from] DataLinkError),
    /// The session operation was cancelled by the caller.
    #[error("session cancelled")]
    Cancelled,
    /// Internal session failure.
    #[error("internal error: {0}")]
    Internal(String),
    /// The session creation was aborted because the underlying device session was torn down.
    #[error("session torn down")]
    SessionTornDown,
}

#[cfg(not(feature = "v0_3"))]
impl From<SessionError> for DeviceToDeviceError {
    fn from(error: SessionError) -> Self {
        match error {
            SessionError::Cancelled => DeviceToDeviceError::Cancelled,
            SessionError::Transport(e) => DeviceToDeviceError::ConnectionFailure(e.to_string()),
            SessionError::DataLink(e) => DeviceToDeviceError::ConnectionFailure(e.to_string()),
            SessionError::Internal(msg) => DeviceToDeviceError::ConnectionFailure(msg),
            SessionError::SessionTornDown => {
                DeviceToDeviceError::ConnectionFailure("session torn down".to_string())
            }
        }
    }
}

#[cfg(all(feature = "v0_3", test))]
#[allow(unused_imports)]
pub(crate) use v0_3::MockSessionManager;

#[cfg(not(feature = "v0_3"))]
#[allow(unused, unused_results, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
#[cfg(test)]
mod tests;
