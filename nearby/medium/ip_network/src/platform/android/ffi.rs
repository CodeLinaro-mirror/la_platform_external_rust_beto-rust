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
use std::sync::Arc;

/// The transport type for the network.
#[derive(uniffi::Enum, Clone, PartialEq, Debug, Eq)]
pub enum NetworkTransportFfi {
    /// Bluetooth transport.
    Bluetooth {
        /// Bluetooth options.
        options: BluetoothOptionsFfi,
    },
}

/// Options for Bluetooth L2CAP server network transport.
#[derive(uniffi::Record, Clone, PartialEq, Debug, Eq)]
pub struct BluetoothL2capServerOptionsFfi {
    /// Whether to enable IP header compression.
    pub header_compression: bool,
}

/// Options for Bluetooth L2CAP client network transport.
#[derive(uniffi::Record, Clone, PartialEq, Debug, Eq)]
pub struct BluetoothL2capClientOptionsFfi {
    /// The Protocol/Service Multiplexer (PSM) value for L2CAP.
    pub psm: u16,
    /// The Bluetooth MAC address of the remote device.
    pub remote_address: String,
    /// Whether to enable IP header compression.
    pub header_compression: bool,
}

/// Options for Bluetooth network transport.
#[derive(uniffi::Enum, Clone, PartialEq, Debug, Eq)]
pub enum BluetoothOptionsFfi {
    /// L2CAP Server role options.
    L2capServer {
        /// Options specific to the L2CAP server role.
        options: BluetoothL2capServerOptionsFfi,
    },
    /// L2CAP Client role options.
    L2capClient {
        /// Options specific to the L2CAP client role.
        options: BluetoothL2capClientOptionsFfi,
    },
}

/// Represents a network request.
#[derive(uniffi::Record, Clone, PartialEq, Debug, Eq)]
pub struct NetworkRequestFfi {
    /// The transport type and options for the network request.
    pub transport: NetworkTransportFfi,
}

/// Represents the capabilities of a network.
#[derive(uniffi::Record, Clone, Default, PartialEq, Debug, Eq)]
pub struct NetworkCapabilitiesFfi {
    /// The PSM value for an L2CAP server network.
    pub psm: u16,
}

/// Information about a network connection.
#[derive(uniffi::Record, Clone, Default, PartialEq, Debug, Eq)]
pub struct NetworkInfoFfi {
    /// The raw network handle from the platform. This can be used for platform-specific operations
    /// like mdns discovery on a specific network interface.
    pub handle: u64,
    /// The name of the network interface.
    pub interface_name: String,
    /// The list of the local IP addresses associated with the network interface.
    pub addresses: Vec<String>,
}

/// Represents the state of the network for FFI.
#[derive(uniffi::Enum, Clone, Debug, Eq, PartialEq)]
pub enum NetworkStateFfi {
    /// The network connection is unavailable.
    Unavailable {
        /// Information about the network that became unavailable.
        network: NetworkInfoFfi,
    },
    /// A network request has been initiated and is waiting for IP network
    Waiting {
        /// Capabilities of the network being waited for.
        capabilities: NetworkCapabilitiesFfi,
    },
    /// A network is available and ready for use.
    Available {
        /// Information about the available network.
        network: NetworkInfoFfi,
    },
}

/// Represents a network event.
#[derive(uniffi::Enum, Clone, Debug, Eq, PartialEq)]
pub enum NetworkEventFfi {
    /// The network is unavailable.
    OnUnavailable,
    /// A network is available and ready for use.
    OnAvailable {
        /// Information about the available network.
        network: NetworkInfoFfi,
    },
    /// A network connection has been lost and is torn down.
    OnLost {
        /// Information about the lost network.
        network: NetworkInfoFfi,
    },
}

/// Interface for receiving network events.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait NetworkEventReceiverFfi: Send + Sync + std::fmt::Debug {
    /// Get the initial state of the network when the receiver was created.
    fn get_initial_state(&self) -> NetworkStateFfi;

    /// Method to receive the next network event.
    async fn event(&self) -> Option<NetworkEventFfi>;

    /// Method to stop receiving events and clean up.
    fn stop(&self);

    /// Method to bind a socket file descriptor.
    fn bind_socket(&self, fd: i32) -> Result<(), NetworkErrorFfi>;
}

/// Interface for network operations.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait NetworkFfi: Send + Sync + std::fmt::Debug {
    /// Method to request a network connection.
    fn request_network(
        &self,
        request: NetworkRequestFfi,
    ) -> Result<Arc<dyn NetworkEventReceiverFfi>, NetworkErrorFfi>;
}

/// Errors that can occur during network operations.
#[derive(uniffi::Enum, thiserror::Error, Debug)]
pub enum NetworkErrorFfi {
    /// The network request was invalid.
    #[error("Invalid network request: {0}")]
    InvalidRequest(String),
    /// The network operation failed.
    #[error("Network operation failed.")]
    OperationFailed(String),
}
