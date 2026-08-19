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
use std::sync::Arc;
use thiserror::Error;

/// Callback interface for receiving discovered peers.
#[uniffi::export(with_foreign)]
pub trait WifiAwareDiscoveredPeersCallback: Send + Sync + 'static {
    /// Called when a peer is discovered.
    fn on_peer_discovered(&self, peer: WifiAwarePeerFfi);
    /// Called when a discovery error occurs.
    fn on_error(&self, error: WifiAwareErrorFfi);
}

/// Callback interface for receiving incoming connections.
#[uniffi::export(with_foreign)]
pub trait WifiAwareIncomingConnectionsCallback: Send + Sync + 'static {
    /// Called when an incoming connection request is received.
    fn on_incoming_connection(&self, peer_handle_id: i64);
    /// Called when a connection error occurs.
    fn on_error(&self, error: WifiAwareErrorFfi);
}

/// A foreign interface for Wi-Fi Aware operations.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait WifiAwareFfi: Send + Sync + 'static + std::fmt::Debug {
    /// Starts a publish session.
    async fn start_publishing(
        &self,
        config: WifiAwarePublishConfigFfi,
        callback: Arc<dyn WifiAwareIncomingConnectionsCallback>,
    ) -> Result<(), WifiAwareErrorFfi>;
    /// Stops the publish session.
    async fn stop_publishing(&self, service_name: String) -> Result<(), WifiAwareErrorFfi>;
    /// Accepts an incoming connection (NDP).
    async fn accept_connection(
        &self,
        peer_handle_id: i64,
    ) -> Result<WifiAwareNetworkInfoFfi, WifiAwareErrorFfi>;
    /// Stops accepting connections.
    async fn stop_accepting_connections(&self) -> Result<(), WifiAwareErrorFfi>;
    /// Starts a subscribe session.
    async fn start_subscribing(
        &self,
        config: WifiAwareSubscribeConfigFfi,
        callback: Arc<dyn WifiAwareDiscoveredPeersCallback>,
    ) -> Result<(), WifiAwareErrorFfi>;
    /// Stops the subscribe session.
    async fn stop_subscribing(&self, service_name: String) -> Result<(), WifiAwareErrorFfi>;
    /// Initiates a connection (NDP).
    async fn initiate_connection(
        &self,
        peer: WifiAwarePeerFfi,
        config: WifiAwareConnectionConfigFfi,
    ) -> Result<WifiAwareNetworkInfoFfi, WifiAwareErrorFfi>;
    /// Stops the connection.
    async fn stop_connection(&self, peer_handle_id: i64) -> Result<(), WifiAwareErrorFfi>;
    /// Shuts down all sessions.
    async fn shutdown(&self) -> Result<(), WifiAwareErrorFfi>;
}

/// Configuration for Wi-Fi Aware R4 pairing features in FFI.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct WifiAwarePairingConfigFfi {
    /// Whether pairing is enabled.
    pub is_pairing_enabled: bool,
    /// Whether match filters are supported.
    pub is_pairing_match_filter_supported: bool,
    /// Peer device alias.
    pub peer_device_alias: Option<String>,
}

/// Publish discovery configuration for FFI.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct WifiAwarePublishConfigFfi {
    /// Instance-level service name (SSID-like).
    pub service_name: String,
    /// Service info metadata.
    pub service_info: Vec<u8>,
    /// Optional port number.
    pub port: Option<u16>,
    /// Optional password for pairing.
    pub password: Option<String>,
    /// Optional pairing configuration.
    pub pairing_config: Option<WifiAwarePairingConfigFfi>,
}

/// Subscribe discovery configuration for FFI.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct WifiAwareSubscribeConfigFfi {
    /// Instance-level service name (SSID-like).
    pub service_name: String,
    /// Optional service info metadata for active subscribing.
    pub service_info: Option<Vec<u8>>,
}

/// Connection configuration for FFI.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct WifiAwareConnectionConfigFfi {
    /// Optional password.
    pub password: Option<String>,
    /// Port number.
    pub port: u16,
    /// Optional pairing config.
    pub pairing_config: Option<WifiAwarePairingConfigFfi>,
}

/// Peer info for FFI.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct WifiAwarePeerFfi {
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
    /// Port number.
    pub port: i32,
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
            port: u16::try_from(ffi.port).map_err(|_| crate::WifiAwareError::InvalidArgument)?,
        })
    }
}

impl From<crate::WifiAwarePairingConfig> for WifiAwarePairingConfigFfi {
    fn from(config: crate::WifiAwarePairingConfig) -> Self {
        Self {
            is_pairing_enabled: config.is_pairing_enabled,
            is_pairing_match_filter_supported: config.is_pairing_match_filter_supported,
            peer_device_alias: config.peer_device_alias,
        }
    }
}

impl From<WifiAwarePairingConfigFfi> for crate::WifiAwarePairingConfig {
    fn from(ffi: WifiAwarePairingConfigFfi) -> Self {
        Self {
            is_pairing_enabled: ffi.is_pairing_enabled,
            is_pairing_match_filter_supported: ffi.is_pairing_match_filter_supported,
            peer_device_alias: ffi.peer_device_alias,
        }
    }
}

impl From<crate::WifiAwarePublishConfig> for WifiAwarePublishConfigFfi {
    fn from(config: crate::WifiAwarePublishConfig) -> Self {
        Self {
            service_name: config.service_name,
            service_info: config.service_info,
            port: config.port,
            password: config.password,
            pairing_config: config.pairing_config.map(|c| c.into()),
        }
    }
}

impl From<crate::WifiAwareSubscribeConfig> for WifiAwareSubscribeConfigFfi {
    fn from(config: crate::WifiAwareSubscribeConfig) -> Self {
        Self { service_name: config.service_name, service_info: config.service_info }
    }
}

impl From<crate::WifiAwareConnectionConfig> for WifiAwareConnectionConfigFfi {
    fn from(config: crate::WifiAwareConnectionConfig) -> Self {
        Self {
            password: config.password,
            port: config.port,
            pairing_config: config.pairing_config.map(Into::into),
        }
    }
}

impl From<WifiAwarePeerFfi> for crate::WifiAwarePeer {
    fn from(ffi: WifiAwarePeerFfi) -> Self {
        Self {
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
            service_info: peer.service_info,
            port: peer.port,
            discovery_session_id: peer.discovery_session_id,
            peer_handle_id: peer.peer_handle_id,
            session_id_bytes: peer.session_id_bytes,
        }
    }
}
