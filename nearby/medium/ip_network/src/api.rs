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

//! IP Network APIs.

use async_trait::async_trait;
use std::fmt::Debug;
use thiserror::Error;
use tokio::sync::watch;

/// Represents the state of the network.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NetworkState {
    /// The network connection is unavailable.
    Unavailable,
    /// A network request has been initiated and is waiting for IP network
    Waiting,
    /// A network is available and ready for use.
    Available {
        /// Information about the available network.
        network: NetworkInfo,
    },
}

/// The transport type for the network.
#[derive(Clone, PartialEq, Debug, Eq)]
pub enum NetworkTransport {
    /// Bluetooth transport.
    Bluetooth {
        /// Bluetooth options.
        options: BluetoothOptions,
    },
}

/// Options for Bluetooth L2CAP server network transport.
#[derive(Clone, PartialEq, Debug, Eq)]
pub struct BluetoothL2capServerOptions {
    /// Whether to enable IP header compression.
    pub header_compression: bool,
}

/// Options for Bluetooth L2CAP client network transport.
#[derive(Clone, PartialEq, Debug, Eq)]
pub struct BluetoothL2capClientOptions {
    /// The Protocol/Service Multiplexer (PSM) value for L2CAP.
    pub psm: u16,
    /// The Bluetooth MAC address of the remote device.
    pub remote_address: String,
    /// Whether to enable IP header compression.
    pub header_compression: bool,
}

/// Options for Bluetooth network transport.
#[derive(Clone, PartialEq, Debug, Eq)]
pub enum BluetoothOptions {
    /// L2CAP Server role options.
    L2capServer(BluetoothL2capServerOptions),
    /// L2CAP Client role options.
    L2capClient(BluetoothL2capClientOptions),
}

/// Represents a network request.
#[derive(Clone, PartialEq, Debug, Eq)]
pub struct NetworkRequest {
    /// The transport type and options for the network request.
    pub transport: NetworkTransport,
}

/// Represents the capabilities of a network.
#[derive(Clone, Default, PartialEq, Debug, Eq)]
pub struct NetworkCapabilities {
    /// The PSM value for an L2CAP server network.
    pub psm: u16,
}

/// Information about a network connection.
#[derive(Clone, Default, PartialEq, Debug, Eq)]
pub struct NetworkInfo {
    /// The raw network handle from the platform. This can be used for platform-specific operations
    /// like mdns discovery on a specific network interface.
    pub handle: u64,
    /// The name of the network interface.
    pub interface_name: String,
    /// The list of the local IP addresses associated with the network interface.
    pub addresses: Vec<String>,
}

/// Errors that can occur during network operations.
#[derive(Error, Debug, Clone, Eq, PartialEq)]
pub enum NetworkError {
    /// The network request was invalid.
    #[error("Invalid network request: {0}")]
    InvalidRequest(String),
    /// The network operation failed.
    #[error("Network operation failed.")]
    OperationFailed(String),
}

/// A trait representing a handle to control a network request.
#[cfg_attr(feature = "testing", ::mockall::automock)]
#[async_trait]
pub trait NetworkHandle: Send + Sync + Debug {
    /// Subscribes to network state changes.
    fn state(&mut self) -> Result<watch::Receiver<NetworkState>, NetworkError>;

    /// Gets the network capabilities if available.
    fn get_capabilities(&self) -> Option<NetworkCapabilities>;

    /// Gets the network info if available.
    fn get_network_info(&self) -> Option<NetworkInfo>;

    /// Binds a socket file descriptor to the network handle.
    /// The socket must not be connected before calling this.
    fn bind_socket(&self, fd: i32) -> Result<(), NetworkError>;

    /// Stops the network request.
    async fn stop(self: Box<Self>) -> Result<(), NetworkError>;
}

/// The main trait for interacting with IP network operations.
#[cfg_attr(feature = "testing", ::mockall::automock)]
#[async_trait]
pub trait NetworkApi: Send + Sync {
    /// Gets a platform-specific `NetworkApi` implementation.
    fn get() -> Result<Self, NetworkLibError>
    where
        Self: Sized;

    /// Requests a network connection.
    async fn request_network(
        &self,
        request: NetworkRequest,
    ) -> Result<Box<dyn NetworkHandle>, NetworkError>;
}

/// Errors that can occur when using the IP Network library.
#[derive(Error, Debug, Eq, PartialEq)]
pub enum NetworkLibError {
    /// Reported when IP Network functionality is not supported by the current platform or configuration.
    #[error("IP Network is not supported.")]
    NetworkUnsupported,
    /// Reported when a bad type conversion is attempted.
    #[error("Failed to convert type {0}")]
    BadTypeConversion(String),
    /// Wrapper around OS-level errors.
    #[error("OS error {0}")]
    System(String),
    /// Reported when a bug occurs inside the library.
    #[error("Internal error {0}")]
    Internal(String),
}
