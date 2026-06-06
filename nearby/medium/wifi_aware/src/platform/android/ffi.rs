// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//

//! FFI for Wi-Fi Aware.

use async_trait::async_trait;
use thiserror::Error;

/// A foreign interface for Wi-Fi Aware operations.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait WifiAwareFfi: Send + Sync + 'static + std::fmt::Debug {
    /// Starts a publish session.
    async fn start_publishing(&self, config: WifiAwareConfigFfi) -> Result<(), WifiAwareErrorFfi>;
    /// Stops the publish session.
    async fn stop_publishing(&self) -> Result<(), WifiAwareErrorFfi>;
    /// Waits for an incoming connection (NDP).
    async fn start_accepting_connections(
        &self,
        config: WifiAwareConfigFfi,
    ) -> Result<WifiAwareNetworkInfoFfi, WifiAwareErrorFfi>;
    /// Completes the NDP establishment if start_accepting_connections returned early.
    async fn establish_nan_data_path(
        &self,
        config: WifiAwareConfigFfi,
    ) -> Result<WifiAwareNetworkInfoFfi, WifiAwareErrorFfi>;
    /// Stops accepting connections.
    async fn stop_accepting_connections(&self) -> Result<(), WifiAwareErrorFfi>;
    /// Starts a subscribe session.
    async fn start_subscribing(
        &self,
        config: WifiAwareConfigFfi,
    ) -> Result<WifiAwarePeerFfi, WifiAwareErrorFfi>;
    /// Stops the subscribe session.
    async fn stop_subscribing(&self) -> Result<(), WifiAwareErrorFfi>;
    /// Initiates a connection (NDP).
    async fn initiate_connection(
        &self,
        peer: WifiAwarePeerFfi,
        config: WifiAwareConfigFfi,
    ) -> Result<WifiAwareNetworkInfoFfi, WifiAwareErrorFfi>;
    /// Stops the connection.
    async fn stop_connection(&self) -> Result<(), WifiAwareErrorFfi>;
    /// Shuts down all sessions.
    async fn shutdown(&self) -> Result<(), WifiAwareErrorFfi>;
}

/// Configuration for FFI.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct WifiAwareConfigFfi {
    /// App-level service ID.
    pub service_id: String,
    /// Instance-level service name (SSID-like).
    pub service_name: String,
    /// Service info metadata.
    pub service_info: Vec<u8>,
    /// Optional password.
    pub password: Option<String>,
    /// Port number.
    pub port: u16,
}

/// Peer info for FFI.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct WifiAwarePeerFfi {
    /// Service ID.
    pub service_id: String,
    /// Service info.
    pub service_info: Vec<u8>,
    /// Port number.
    pub port: u16,
    /// Discovery session ID.
    pub discovery_session_id: i64,
    /// Peer handle ID.
    pub peer_handle_id: i64,
    /// Session ID bytes.
    pub session_id_bytes: Vec<u8>,
}

/// Network info for FFI.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct WifiAwareNetworkInfoFfi {
    /// Local IP address.
    pub local_ip_address: String,
    /// Peer IP address.
    pub peer_ip_address: String,
    /// Interface name.
    pub interface_name: String,
    /// Interface index (scope ID).
    pub interface_index: u32,
}

/// Error type for Wi-Fi Aware operations.
#[derive(uniffi::Error, Error, Debug, Eq, PartialEq)]
pub enum WifiAwareErrorFfi {
    /// The operation was cancelled.
    #[error("Operation cancelled")]
    OperationCancelled,
    /// The operation failed.
    #[error("Operation failed")]
    OperationFailed,
    /// The operation or resource is not available.
    #[error("Operation or resource is not available.")]
    NotAvailable,
    /// Invalid argument was provided.
    #[error("Invalid argument was provided")]
    InvalidArgument,
    /// Timed out waiting for peer or network.
    #[error("Timed out waiting for peer or network")]
    Timeout,
}

impl From<WifiAwareErrorFfi> for crate::WifiAwareError {
    fn from(error: WifiAwareErrorFfi) -> Self {
        match error {
            WifiAwareErrorFfi::InvalidArgument => crate::WifiAwareError::InvalidArgument,
            WifiAwareErrorFfi::NotAvailable => crate::WifiAwareError::NotAvailable,
            WifiAwareErrorFfi::OperationCancelled => crate::WifiAwareError::OperationCancelled,
            WifiAwareErrorFfi::OperationFailed => crate::WifiAwareError::OperationFailed,
            WifiAwareErrorFfi::Timeout => crate::WifiAwareError::Timeout,
        }
    }
}

impl TryFrom<WifiAwareNetworkInfoFfi> for crate::WifiAwareNetworkInfo {
    type Error = crate::WifiAwareError;

    fn try_from(ffi: WifiAwareNetworkInfoFfi) -> Result<Self, Self::Error> {
        use std::str::FromStr;
        Ok(Self {
            local_ip_address: std::net::IpAddr::from_str(&ffi.local_ip_address)
                .map_err(|_| crate::WifiAwareError::InvalidArgument)?,
            peer_ip_address: std::net::IpAddr::from_str(&ffi.peer_ip_address)
                .map_err(|_| crate::WifiAwareError::InvalidArgument)?,
            interface_name: ffi.interface_name,
            interface_index: ffi.interface_index,
        })
    }
}

impl From<crate::WifiAwareConfig> for WifiAwareConfigFfi {
    fn from(config: crate::WifiAwareConfig) -> Self {
        Self {
            service_id: config.service_id,
            service_name: config.service_name,
            service_info: config.service_info,
            password: config.password,
            port: config.port,
        }
    }
}

impl From<WifiAwarePeerFfi> for crate::WifiAwarePeer {
    fn from(ffi: WifiAwarePeerFfi) -> Self {
        Self {
            service_id: ffi.service_id,
            service_info: ffi.service_info,
            port: ffi.port,
            discovery_session_id: ffi.discovery_session_id,
            peer_handle_id: ffi.peer_handle_id,
            session_id_bytes: ffi.session_id_bytes,
        }
    }
}

impl From<crate::WifiAwarePeer> for WifiAwarePeerFfi {
    fn from(peer: crate::WifiAwarePeer) -> Self {
        Self {
            service_id: peer.service_id,
            service_info: peer.service_info,
            port: peer.port,
            discovery_session_id: peer.discovery_session_id,
            peer_handle_id: peer.peer_handle_id,
            session_id_bytes: peer.session_id_bytes,
        }
    }
}
