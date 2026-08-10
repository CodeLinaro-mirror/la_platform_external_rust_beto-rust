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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! This module defines the core trait for managing sessions.

#![allow(unused)]

mod connection_info_monitor;
mod data_link;
pub(crate) mod device_session;
mod session_manager;
pub(crate) mod transport;

use crate::api::{
    AuthenticationResult, ClientSession, DeviceToDeviceError, OptimizationProfile,
    ServerAuthenticationResult, ServiceId as ServiceIdV2, SessionConfig,
};
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::session::v0_3::data_link::{DataLinkError, DataLinkFactory};
use crate::session::v0_3::device_session::DeviceSessionFactory;
use async_trait::async_trait;
use std::collections::HashMap;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use transport::TransportError;
use unified_protocol_common::IOContext;

/// Manages both client and server sessions and handles secure authentication and socket listeners.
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

struct ProdDeviceSessionFactory;
impl DeviceSessionFactory for ProdDeviceSessionFactory {
    fn create_device_session(
        &self,
        _device_id: &DeviceUniqueId,
        _medium_manager: std::sync::Arc<dyn crate::medium::MediumManager>,
        _data_link_factory: std::sync::Arc<dyn DataLinkFactory>,
        _transport_factory: std::sync::Arc<dyn crate::session::v0_3::transport::TransportFactory>,
        _connection_info_listener: watch::Receiver<Vec<crate::medium::ConnectionInfo>>,
    ) -> std::sync::Arc<dyn device_session::DeviceSession> {
        unimplemented!()
    }
}

#[allow(dead_code)]
pub(crate) fn create_session_manager(
    _medium_manager: std::sync::Arc<dyn crate::medium::MediumManager>,
    _broadcast_engine: std::sync::Arc<dyn crate::service_registration::BroadcastEngine>,
    _discovery_engine: std::sync::Arc<dyn crate::discovery::DiscoveryEngine>,
    _connection_info_listener: watch::Receiver<
        HashMap<DeviceUniqueId, Vec<crate::medium::ConnectionInfo>>,
    >,
    _active_service_configs: watch::Receiver<
        HashMap<crate::api::ServiceId, crate::service_registration::ActiveServiceConfig>,
    >,
    _codec: std::sync::Arc<dyn identity_codec::api::Codec>,
    _io_context: IOContext,
) -> std::sync::Arc<dyn SessionManager> {
    todo!()
}

/// Error returned by session operations.
#[derive(thiserror::Error, Debug, Clone)]
pub(crate) enum SessionError {
    /// Authentication failed.
    #[error("authentication failure: {0}")]
    AuthenticationFailed(String),
    /// Error originating from the L4 transport layer (e.g., unknown control message).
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

impl From<SessionError> for DeviceToDeviceError {
    fn from(error: SessionError) -> Self {
        match error {
            SessionError::AuthenticationFailed(msg) => {
                DeviceToDeviceError::ConnectionFailure(format!("Auth failed: {msg}"))
            }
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

#[allow(unused, unused_results, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
#[cfg(test)]
mod tests;
