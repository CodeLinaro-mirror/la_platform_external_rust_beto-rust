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

use async_trait::async_trait;
use std::fmt::Debug;
use std::net::IpAddr;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::mpsc;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

#[cfg(all(target_os = "android", not(feature = "jni")))]
uniffi::setup_scaffolding!();

/// Configuration for a Wi-Fi Aware session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiAwareConfig {
    /// Identifies the application (e.g., "NearbySharing").
    pub service_id: String,
    /// The unique SSID-like name for this connection instance.
    pub service_name: String,
    /// Additional metadata shared during discovery (SSI).
    pub service_info: Vec<u8>,
    /// Optional password for NDP encryption.
    pub password: Option<String>,
    /// The port number for the high-layer service.
    pub port: u16,
}

/// Represents a discovered Wi-Fi Aware peer.
/// Mirrors GMS Core's WifiAwarePeer object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiAwarePeer {
    /// The application service ID.
    pub service_id: String,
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
}

/// The public interface for Wi-Fi Aware operations.
#[async_trait]
pub trait WifiAwareMedium: Send + Sync + Debug {
    // --- Responder (Publisher) side ---

    /// Starts making the device discoverable (NAN Publish).
    async fn start_publishing(
        &mut self,
        config: WifiAwareConfig,
        cancellation_token: CancellationToken,
    ) -> Result<(), WifiAwareError>;

    /// Stops the current publish session.
    async fn stop_publishing(&mut self) -> Result<(), WifiAwareError>;

    /// Starts waiting for an incoming Data Path (NDP) request.
    /// May return a predicted address immediately to break signaling deadlocks.
    async fn start_accepting_connections(
        &mut self,
        config: WifiAwareConfig,
        cancellation_token: CancellationToken,
    ) -> Result<mpsc::Receiver<WifiAwareNetworkInfo>, WifiAwareError>;

    /// Completes the NDP establishment if start_accepting_connections returned early.
    async fn establish_nan_data_path(
        &mut self,
        config: WifiAwareConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiAwareNetworkInfo, WifiAwareError>;

    /// Stops accepting new NDP connections.
    async fn stop_accepting_connections(&mut self) -> Result<(), WifiAwareError>;

    // --- Initiator (Subscriber) side ---

    /// Starts discovery. Returns a WifiAwarePeer once the target instance is found.
    async fn start_subscribing(
        &mut self,
        config: WifiAwareConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiAwarePeer, WifiAwareError>;

    /// Stops the current subscription session.
    async fn stop_subscribing(&mut self) -> Result<(), WifiAwareError>;

    /// Initiates a Data Path (NDP) to the specific discovered peer.
    async fn initiate_connection(
        &mut self,
        peer: WifiAwarePeer,
        config: WifiAwareConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiAwareNetworkInfo, WifiAwareError>;

    /// Stops the active NDP connection.
    async fn stop_connection(&mut self) -> Result<(), WifiAwareError>;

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
