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

//! Wi-Fi Aware (NAN) network setup and operation.
#![deny(missing_docs)]

/// Platform-specific implementations.
pub mod platform;

/// Virtual Wi-Fi Aware utilities module for simulation.
#[cfg(feature = "test-utils")]
pub mod virtual_aware;

use async_trait::async_trait;
use std::fmt::Debug;
use std::net::IpAddr;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::mpsc;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

#[cfg(not(feature = "jni"))]
uniffi::setup_scaffolding!();

/// Configuration for Wi-Fi Aware R4 pairing features.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiAwarePairingConfig {
    /// Whether pairing is enabled for this session.
    pub is_pairing_enabled: bool,
    /// Whether pairing match filters are supported.
    pub is_pairing_match_filter_supported: bool,
    /// Optional alias for the peer device.
    pub peer_device_alias: Option<String>,
}

/// Configuration for Wi-Fi Aware publishing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiAwarePublishConfig {
    /// The unique SSID-like name for this connection instance.
    pub service_name: String,
    /// Additional metadata shared during publishing (SSI).
    pub service_info: Vec<u8>,
    /// Optional port number for the service, advertised in the match filter during publish.
    // TODO: Discuss with Darren whether to replace `port` with a generic `match_filter: Option<Vec<u8>>`
    // to keep this crate pure as a generic medium abstraction decoupled from GMS Core wire protocols.
    pub port: Option<u16>,
    /// Optional password for pairing.
    pub password: Option<String>,
    /// Optional pairing configuration.
    pub pairing_config: Option<WifiAwarePairingConfig>,
}

/// Configuration for Wi-Fi Aware subscribing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiAwareSubscribeConfig {
    /// The unique SSID-like name for this connection instance.
    pub service_name: String,
    /// Optional additional metadata shared during discovery (SSI).
    pub service_info: Option<Vec<u8>>,
}

/// Configuration for establishing a NAN Data Path (NDP) connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiAwareConnectionConfig {
    /// Optional password for NDP encryption.
    pub password: Option<String>,
    /// The port number for the high-layer service.
    pub port: u16,
    /// Optional R4 pairing and security configuration.
    pub pairing_config: Option<WifiAwarePairingConfig>,
}

/// Represents a discovered Wi-Fi Aware peer.
/// Mirrors GMS Core's WifiAwarePeer object.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WifiAwarePeer {
    /// The metadata received from the peer (SSI).
    pub service_info: Vec<u8>,
    /// The port number provided by the peer.
    pub port: u16,
    /// Opaque identifier for the discovery session handle.
    pub discovery_session_id: i64,
    /// Opaque identifier for the peer hardware handle.
    pub peer_handle_id: i64,
    /// Unique session identifier bytes.
    pub session_id_bytes: Vec<u8>,
}

/// Network information for a Wi-Fi Aware connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiAwareNetworkInfo {
    /// The local IP address assigned to the NAN interface.
    pub local_ip_address: IpAddr,
    /// The peer's IP address on the NAN interface.
    pub peer_ip_address: IpAddr,
    /// The name of the network interface (e.g., "aware_n0").
    pub interface_name: String,
    /// The index of the network interface (scope ID).
    pub interface_index: u32,
    /// The port number of the connection.
    pub port: u16,
}

/// Handle representing an active, individual NAN Data Path (NDP) connection.
#[async_trait]
pub trait WifiAwareConnection: Send + Sync + Debug {
    /// Returns the connection configuration used to establish this link.
    fn connection_config(&self) -> &WifiAwareConnectionConfig;

    /// Returns the network metadata (IP addresses and interface ports) for this link.
    fn network_info(&self) -> &WifiAwareNetworkInfo;

    /// Disconnects this specific peer, consuming the handle to release resources.
    async fn disconnect(self: Box<Self>) -> Result<(), WifiAwareError>;
}

/// Handle for an active Wi-Fi Aware publish session.
/// This trait is returned by `start_publishing` and represents the lifecycle of
/// a publish session. It provides access to incoming connection requests.
#[async_trait]
pub trait WifiAwarePublishHandle: Send + Sync {
    /// Acquires the receiver for incoming Data Path (NDP) connection requests.
    fn incoming_connections(
        &mut self,
    ) -> Result<mpsc::Receiver<Box<dyn WifiAwareConnection>>, WifiAwareError>;

    /// Stops the publish session, consuming the handle to release resources.
    async fn stop_publishing(self: Box<Self>) -> Result<(), WifiAwareError>;
}

/// Handle for an active Wi-Fi Aware subscribe session.
/// This trait is returned by `start_subscribing` and represents the lifecycle of
/// a subscribe session. It provides access to discovered peers.
#[async_trait]
pub trait WifiAwareSubscribeHandle: Send + Sync {
    /// Acquires the receiver that yields continuously discovered peers.
    fn discovered_peers(&mut self) -> Result<mpsc::Receiver<WifiAwarePeer>, WifiAwareError>;

    /// Stops the subscribe session, consuming the handle to release resources.
    async fn stop_subscribing(self: Box<Self>) -> Result<(), WifiAwareError>;
}

/// The public interface for Wi-Fi Aware operations.
#[async_trait]
pub trait WifiAwareMedium: Send + Sync + Debug {
    // --- Responder (Publisher) side ---

    /// Starts making the device discoverable (NAN Publish).
    async fn start_publishing(
        &mut self,
        config: WifiAwarePublishConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn WifiAwarePublishHandle>, WifiAwareError>;

    // --- Initiator (Subscriber) side ---

    /// Starts discovery, returning a handle to receive discovered peers over time.
    async fn start_subscribing(
        &mut self,
        config: WifiAwareSubscribeConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn WifiAwareSubscribeHandle>, WifiAwareError>;

    /// Initiates a Data Path (NDP) to a specific discovered publisher peer.
    async fn connect_to_publisher(
        &mut self,
        peer: &WifiAwarePeer,
        config: WifiAwareConnectionConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn WifiAwareConnection>, WifiAwareError>;

    // --- Lifecycle ---

    /// Closes all sessions and releases hardware resources.
    async fn shutdown(&mut self) -> Result<(), WifiAwareError>;
}

/// Error type for Wi-Fi Aware operations.
#[derive(Error, Clone, Debug, PartialEq, Eq)]
pub enum WifiAwareError {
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
    #[error("Timed out")]
    Timeout,
}

/// Gets the Wi-Fi Aware medium on Android (JNI version).
#[cfg(all(target_os = "android", feature = "jni"))]
pub fn get() -> Result<Arc<AsyncMutex<dyn WifiAwareMedium>>, WifiAwareError> {
    Ok(Arc::new(AsyncMutex::new(platform::android_jni::JniWifiAware)))
}

/// Gets the Wi-Fi Aware medium on Android (UniFFI version).
#[cfg(all(target_os = "android", not(feature = "jni")))]
pub fn get() -> Result<Arc<AsyncMutex<dyn WifiAwareMedium>>, WifiAwareError> {
    if platform::android::WIFI_AWARE.get().is_none() {
        return Err(WifiAwareError::NotAvailable);
    }
    Ok(platform::android::WIFI_AWARE
        .get()
        .expect("Wi-Fi Aware FFI must be initialized on Android")
        .clone())
}

/// Returns a NotAvailable error for non-Android platforms.
#[cfg(not(target_os = "android"))]
pub fn get() -> Result<Arc<AsyncMutex<dyn WifiAwareMedium>>, WifiAwareError> {
    Err(WifiAwareError::NotAvailable)
}
