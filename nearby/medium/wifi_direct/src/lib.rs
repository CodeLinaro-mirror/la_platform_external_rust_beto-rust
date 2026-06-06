// Copyright 2025 Google LLC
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
// limitations under the License.
//
//

//! Wi-Fi Direct network setup and operation.
/// Module to provide Wi-Fi Direct implementation.
pub mod platform;

use async_trait::async_trait;
use std::fmt::Debug;
use std::net::IpAddr;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

#[cfg(all(target_os = "android", not(feature = "jni")))]
uniffi::setup_scaffolding!();

/// The public interface for Wi-Fi Direct operations.
/// This trait provides methods to create a Wi-Fi Direct group and connect to an existing group.
#[async_trait]
pub trait WifiDirectMedium: Send + Sync + Debug {
    /// Creates a Wi-Fi Direct group, making this device the group owner.
    ///
    /// # Arguments
    ///
    /// * `config` - The configuration for the group to be created.
    /// * `cancellation_token` - Token that can be used to cancel the ongoing operation.
    ///
    /// # Returns
    ///
    /// A `Result` containing the `WifiDirectGroupCreateResult` on success.
    async fn create_group(
        &mut self,
        config: WifiDirectGroupConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectGroupCreateResult, WifiDirectError>;

    /// Connects to an existing Wi-Fi Direct group.
    ///
    /// # Arguments
    ///
    /// * `group` - The information about the group owner to connect to.
    /// * `cancellation_token` - Token that can be used to cancel the ongoing operation.
    ///
    /// # Returns
    ///
    /// A 'Result' containing the `WifiDirectClientNetworkInfo` retrieved for this client.
    async fn connect_to_group(
        &mut self,
        group: WifiDirectGroupJoinRequest,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectClientNetworkInfo, WifiDirectError>;

    /// Removes a Wi-Fi Direct group that is currently active.
    ///
    /// If this device is the group owner, this will tear down the group.
    /// If this device is a group client, this will disconnect from the group.
    ///
    /// # Arguments
    ///
    /// * `group_token` - Token representing the group to be removed.
    ///
    /// # Returns
    ///
    /// A 'Result' containing () on success.
    async fn remove_group(
        &mut self,
        group_token: WifiDirectGroupToken,
    ) -> Result<(), WifiDirectError>;
}

/// Token representing a Wi-Fi Direct group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WifiDirectGroupToken(pub u32);

/// Configuration parameters to create a new Wi-Fi Direct group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiDirectGroupConfig {
    /// The SSID of the group.
    pub ssid: String,

    /// The passphrase of the group.
    pub passphrase: String,

    /// The frequency in MHz to create the group on.
    /// If not specified, the underlying implementation will auto-select a frequency.
    pub channel: Option<u16>,
}

/// Information about a Wi-Fi Direct group that was created using `create_group`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiDirectGroupCreateResult {
    /// The SSID of the group.
    pub ssid: String,

    /// The passphrase of the group.
    pub passphrase: String,

    /// The frequency in MHz the group is operating on.
    pub frequency_mhz: u16,

    /// The IP address of the group owner.
    pub owner_ip_addr: IpAddr,

    /// Token identifying the group that was created.
    pub group_token: WifiDirectGroupToken,
}

/// Information about an existing Wi-Fi Direct group
/// that should be joined using `connect_to_group`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiDirectGroupJoinRequest {
    /// The SSID of the group.
    pub ssid: String,

    /// The passphrase of the group.
    pub passphrase: String,

    /// The frequency in MHz the group is operating on.
    pub frequency_mhz: u16,
}

/// Network information retrieved on the client side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiDirectClientNetworkInfo {
    /// Interface on which the P2P group is operating.
    pub interface_name: String,

    /// IPv4 address of the P2P network interface.
    pub interface_ip_addr: IpAddr,

    /// Token identifying the group that was joined.
    pub group_token: WifiDirectGroupToken,
}

/// Error type for Wi-Fi Direct operations.
#[derive(Error, Clone, Debug, PartialEq, Eq)]
pub enum WifiDirectError {
    /// The operation was cancelled.
    #[error("Operation cancelled")]
    OperationCancelled,

    /// The operation failed.
    #[error("Operation failed")]
    OperationFailed,

    /// The operation or resource is not available.
    #[error("Operation or resource is not available.")]
    NotAvailable,

    /// Invalid argument was provided
    #[error("Invalid argument was provided")]
    InvalidArgument,
}

/// Gets the Wi-Fi Direct medium.
pub fn get() -> Result<Arc<AsyncMutex<dyn WifiDirectMedium>>, WifiDirectError> {
    cfg_if::cfg_if! {
        if #[cfg(feature = "jni")] {
            Ok(Arc::new(AsyncMutex::new(platform::android_jni::JniWifiDirect)))
        } else if #[cfg(target_os = "android")] {
            if platform::android::WIFI_DIRECT.get().is_none() {
                return Err(WifiDirectError::NotAvailable);
            }
            #[allow(clippy::expect_used)]
            Ok(platform::android::WIFI_DIRECT
                .get()
                .expect("W-Fi Direct FFI must be initialized on Android")
                .clone())
        } else {
            Err(WifiDirectError::NotAvailable)
        }
    }
}
