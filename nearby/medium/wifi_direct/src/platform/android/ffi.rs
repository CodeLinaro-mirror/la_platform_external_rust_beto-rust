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
//
// limitations under the License.
//
//

use async_trait::async_trait;
use thiserror::Error;

/// A foreign interface for Wi-Fi Direct operations, providing
/// an abstraction over the platform-specific WiFi-Direct APIs. This trait is implemented
/// on the Kotlin side and passed to the Rust core through `setup_dependencies`.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait WifiDirectFfi: Send + Sync + 'static + std::fmt::Debug {
    /// Creates a new Wi-Fi Direct group with the given configuration.
    async fn create_group(
        &self,
        config: WifiDirectGroupConfigFfi,
    ) -> Result<WifiDirectGroupCreateResultFfi, WifiDirectErrorFfi>;

    /// Connects to an existing Wi-Fi Direct group owned by the provided `group_owner`.
    async fn connect_to_group(
        &self,
        group_owner: WifiDirectGroupJoinRequestFfi,
    ) -> Result<WifiDirectClientNetworkInfoFfi, WifiDirectErrorFfi>;

    /// Removes a Wi-Fi Direct group that is currently active.
    async fn remove_group(&self, group_token: u32) -> Result<(), WifiDirectErrorFfi>;
}

/// Configuration parameters to create a new Wi-Fi Direct group.
#[derive(uniffi::Record, Clone, Debug, Eq, Hash, PartialEq)]
pub struct WifiDirectGroupConfigFfi {
    /// The SSID of the group.
    pub ssid: String,

    /// The passphrase of the group.
    pub passphrase: String,

    /// The frequency in MHz to create the group on.
    /// If not specified, WifiP2pManager will auto-select the frequency.
    pub channel: Option<u16>,
}

/// Information about a Wi-Fi Direct group that was created using `create_group`.
#[derive(uniffi::Record, Clone, Debug, Eq, Hash, PartialEq)]
pub struct WifiDirectGroupCreateResultFfi {
    /// The SSID of the group.
    pub ssid: String,

    /// The passphrase of the group.
    pub passphrase: String,

    /// The frequency in MHz the group is operating on.
    pub frequency_mhz: u16,

    /// The IP address of the group owner.
    pub owner_ip_addr: String,

    /// The scope ID of the network interface.
    pub scope_id: u16,

    /// Token identifying the group that was created.
    pub group_token: u32,

    /// The local device's technical name.
    pub local_device_name: Option<String>,
}

/// Information about an existing Wi-Fi Direct group
/// that should be joined using `connect_to_group`.
#[derive(uniffi::Record, Clone, Debug, Eq, Hash, PartialEq)]
pub struct WifiDirectGroupJoinRequestFfi {
    /// The SSID of the group.
    pub ssid: String,

    /// The passphrase of the group.
    pub passphrase: String,

    /// The frequency in MHz the group is operating on.
    pub frequency_mhz: u16,

    /// The target device's advertised name.
    pub target_device_name: Option<String>,
}

/// Network information retrieved on the client side.
#[derive(uniffi::Record, Clone, Debug, Eq, Hash, PartialEq)]
pub struct WifiDirectClientNetworkInfoFfi {
    /// Interface on which the P2P group is operating.
    pub interface_name: String,

    /// IPv6 address of the P2P network interface.
    pub interface_ip_addr: String,

    /// The scope ID of the interface.
    pub scope_id: u16,

    /// Token identifying the group that was joined.
    pub group_token: u32,
}

/// Error type for Wi-Fi Direct operations.
#[derive(uniffi::Error, Error, Debug, Eq, PartialEq)]
pub enum WifiDirectErrorFfi {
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

/// Convert from Crate Error to FFI Error
impl From<crate::WifiDirectError> for WifiDirectErrorFfi {
    fn from(error: crate::WifiDirectError) -> Self {
        match error {
            crate::WifiDirectError::InvalidArgument => WifiDirectErrorFfi::InvalidArgument,
            crate::WifiDirectError::NotAvailable => WifiDirectErrorFfi::NotAvailable,
            crate::WifiDirectError::OperationCancelled => WifiDirectErrorFfi::OperationCancelled,
            crate::WifiDirectError::OperationFailed => WifiDirectErrorFfi::OperationFailed,
        }
    }
}
