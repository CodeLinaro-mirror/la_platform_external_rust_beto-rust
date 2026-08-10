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
//! This module defines the traits and data structures for the medium layer, which
//! is responsible for managing all physical communication mediums (e.g., BLE,
//! Wi-Fi).
pub mod adhoc_network;
#[cfg(target_os = "android")]
pub mod android_ge_provider;
pub mod ble_network;
mod manager;
/// Native NFC provider module.
pub mod native_nfc_provider;
pub mod nfc;
pub mod utils;

use crate::AlreadySubscribed;
use async_trait::async_trait;
use ble::api::identifier::Identifier;
use identity_codec::types::AdvertisementFormat;
use log::info;
use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Instant;
use thiserror::Error;
use tokio::io;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;
use unified_protocol_common::UdpSocket;

pub type MediumManagerImpl = manager::MediumManagerImpl;
pub type ContentTypeHint = identity_codec::types::ContentTypeHint;
pub use ble::api::identifier::Identifier as BleIdentifier;

/// Manages all physical communication mediums (e.g., BLE, Wi-Fi).
#[async_trait]
#[cfg_attr(test, mockall::automock)]
pub trait MediumManager: Send + Sync {
    /// Updates the ongoing broadcasts across various mediums.
    async fn update_broadcast(
        &self,
        priority: BroadcastPriority,
        requests: Vec<BroadcastMediumRequest>,
    ) -> Result<(), MediumError>;
    /// Starts or stops connection servers for different connection types.
    ///
    /// # Arguments
    ///
    /// * `server_configs` -  A map of `ConnectionServerId` to `(CommunicationProtocol, ConnectionServerType)`
    /// specifying which servers to start. Any servers that were previously started but are not in this
    ///   map will be stopped.
    ///
    /// # Returns
    ///
    /// A map of `ConnectionServerId` to `ConnectionServerInfo` for the servers that were
    /// successfully started.
    async fn update_connection_server(
        &self,
        server_configs: HashMap<ConnectionServerId, ConnectionServerType>,
    ) -> Result<HashMap<ConnectionServerId, ConnectionServerInfo>, MediumError>;
    /// All broadcast mediums supported by the device.
    fn supported_broadcast_mediums(&self) -> &[BroadcastMedium];
    /// All connection server types supported by the device.
    fn supported_connection_server_types(&self) -> &[ConnectionServerType];
    /// Updates the ongoing scans across various mediums.
    async fn update_scan(
        &self,
        priority: MediumScanPriority,
        mediums: HashSet<ScanMedium>,
        fixed_identity_hashes: Option<Vec<identity_codec::api::FixedIdentityHash>>,
    ) -> Result<(), MediumError>;
    /// Returns the next scan event.
    async fn scan_event(&self) -> Option<ScanEvent>;
    /// All discovery mediums supported by the device.
    fn supported_discovery_mediums(&self) -> &[ScanMedium];

    /// Returns true if Wi-Fi Aware R4 is supported by the platform.
    fn is_wifi_aware_supported(&self) -> bool;

    /// Initializes connection to a remote device.
    async fn connect(
        &self,
        connection_request: MediumConnectionRequest,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn PhysicalSocket>, MediumError>;

    /// Initializes connection to a remote device through BLE and returns it as a network.
    #[allow(dead_code)]
    async fn connect_as_network(
        &self,
        connection_request: MediumConnectionRequest,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn Network>, MediumError>;

    /// Returns the adhoc network manager.
    #[allow(dead_code)]
    fn adhoc_network_manager(&self) -> Arc<dyn adhoc_network::AdhocNetworkManager>;
    /// Returns a receiver for observing active server sockets.
    fn active_server_sockets(
        &self,
    ) -> Result<mpsc::Receiver<Box<dyn IncomingConnectionListener>>, AlreadySubscribed>;
    /// Retrieves the list of Wi-Fi mediums that are currently available.
    #[allow(unused)]
    async fn get_available_wifi_mediums(&self) -> Result<Vec<NetworkType>, MediumError>;
    /// Retrieves the list of available frequencies for the specified Wi-Fi type and role.
    #[allow(unused)]
    async fn get_available_wifi_frequencies(
        &self,
        network_type: NetworkType,
        network_role: Option<NetworkRole>,
    ) -> Result<Vec<u32>, MediumError>;
    /// Select an optimal Wi-Fi frequency given the local and remote device capabilities.
    #[allow(unused)]
    async fn select_optimal_wifi_frequency(
        &self,
        network_type: NetworkType,
        remote_frequencies: &[u32],
        remote_ap_frequency: Option<u32>,
    ) -> Result<u32, MediumError>;
    /// Get the frequency of the currently connected Wi-Fi access point.
    async fn get_connected_ap_frequency(&self) -> Result<Option<u32>, MediumError>;
}
/// The specific physical-layer medium to use for broadcasting.
#[derive(Debug, Eq, PartialEq, Copy, Clone, Hash, Ord, PartialOrd)]
pub enum BroadcastMedium {
    /// Legacy BLE advertising.
    BleLegacy,
    /// BLE extended advertising.
    BleExtended,
    /// mDNS (Multicast DNS) for Wi-Fi based discovery.
    Mdns,
    /// Wi-Fi Aware for direct device-to-device discovery.
    #[allow(unused)]
    WifiAware,
    /// USB (Universal Serial Bus).
    #[allow(unused)]
    Usb,
    /// NFC (Near Field Communication).
    #[allow(unused)]
    Nfc,
}
impl BroadcastMedium {
    /// Returns the corresponding advertisement format for the medium.
    pub fn advertisement_format(&self) -> AdvertisementFormat {
        match self {
            #[cfg(not(feature = "apple"))]
            BroadcastMedium::BleLegacy => AdvertisementFormat::V0,
            #[cfg(feature = "apple")]
            BroadcastMedium::BleLegacy => AdvertisementFormat::DctIos,
            _ => AdvertisementFormat::V1,
        }
    }
}
/// The priority level for a broadcast.
#[derive(Debug, Eq, PartialEq, Copy, Clone, Hash)]
pub enum BroadcastPriority {
    /// High priority, for critical, low-latency broadcasts.
    High,
    /// Low priority, for background or less time-sensitive broadcasts.
    Low,
}
/// A request to perform a broadcast in a specific medium.
#[derive(Debug, Eq, PartialEq, Clone, Hash)]
pub struct BroadcastMediumRequest {
    /// The medium to use for the broadcast.
    pub medium: BroadcastMedium,
    /// The raw byte content of the advertisement.
    pub content: Vec<u8>,
    /// A hint about the content of the advertisement.
    pub content_type_hint: ContentTypeHint,
    pub server_info: Option<ConnectionServerInfo>,
}
/// The generic service name used for Wi-Fi Aware publishing and subscribing.
pub const WIFI_AWARE_SERVICE_NAME: &str = "_up._udp";

// TODO: Derive password from identity by public method. Using a hardcoded passphrase
// is insecure and must be addressed before production use, especially for R4 pairing.
pub const WIFI_AWARE_PAIRING_PASSPHRASE: &str = "UP_AWARE_PASSPHRASE_123";

/// The type of connection server to create.
#[derive(Debug, Eq, PartialEq, Copy, Clone, Hash)]
pub enum ConnectionServerType {
    /// A BLE GATT server.
    #[allow(unused)]
    Gatt,
    /// A BLE L2CAP server.
    L2cap,
    /// A UDP server.
    Udp(ConnectionMedium),
    /// NFC.
    Nfc,
}

/// A unique identifier for a connection server.
///
/// This ID is generated by the broadcast engine and is used to track servers across API
/// boundaries.
#[derive(Debug, Eq, PartialEq, Copy, Clone, Hash)]
pub struct ConnectionServerId(pub u64);

/// Information required to establish a connection to a remote device.
#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub enum ConnectionInfo {
    /// BLE GATT connection details.
    BleGatt {
        identifier: Identifier,
    },
    /// BLE L2CAP connection details.
    BleL2cap {
        identifier: Identifier,
        psm: u16,
    },
    Udp {
        ip_addr: IpAddr,
        port: u16,
    },
    /// NFC connection details.
    #[allow(unused)]
    Nfc,
    /// Wi-Fi Aware connection details.
    #[allow(dead_code)]
    WifiAware {
        peer_handle: wifi_aware::WifiAwarePeer,
        port: u16,
    },
}

/// Information required to establish a connection to a remote device.
#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub enum MediumConnectionRequest {
    /// BLE GATT connection details.
    BleGatt { identifier: Identifier },
    /// BLE L2CAP connection details.
    BleL2cap { identifier: Identifier, psm: u16 },
    /// NFC connection details.
    #[allow(unused)]
    Nfc,
    /// Wi-Fi Aware connection details.
    #[allow(dead_code)]
    WifiAware { peer_handle: wifi_aware::WifiAwarePeer, port: u16 },
}

impl ConnectionInfo {
    /// Returns the connection medium for this connection info.
    pub fn medium(&self) -> ConnectionMedium {
        match self {
            ConnectionInfo::BleGatt { .. } => ConnectionMedium::BleGatt,
            ConnectionInfo::BleL2cap { .. } => ConnectionMedium::BleL2cap,
            ConnectionInfo::Udp { .. } => ConnectionMedium::WifiLan,
            ConnectionInfo::Nfc => ConnectionMedium::Nfc,
            ConnectionInfo::WifiAware { .. } => ConnectionMedium::WifiAware,
        }
    }
}

/// Information about a running connection server.
#[derive(Debug, Eq, PartialEq, Clone, Hash)]
pub enum ConnectionServerInfo {
    /// BLE GATT server details.
    Gatt,
    /// BLE L2CAP server details.
    L2cap { psm: u16 },
    /// Udp server details.
    Udp { server_port: u16 },
    /// NFC server details.
    #[allow(unused)]
    Nfc,
}

/// The priority level for a medium scan.
#[derive(Debug, Eq, PartialEq, Copy, Clone, Hash, Default)]
pub enum MediumScanPriority {
    /// Passive scanning, which doesn't send scan requests.
    #[default]
    Passive,
    /// Active scanning, which sends scan requests to get more advertisement data.
    Active,
}

/// A unique identifier for a scan session.
#[derive(Debug, Eq, PartialEq, Copy, Clone, Hash)]
pub struct ScanId(pub u64);

/// Information about a discovered device that can be used to initiate a connection.
#[allow(unused)]
#[derive(Debug, Eq, PartialEq, Clone, Hash)]
pub enum ScannedConnectionInfo {
    /// BLE connection information.
    Ble {
        identifier: Identifier,
    },
    MdnsUdp {
        ip_addr: IpAddr,
        port: u16,
    },
    WifiAware {
        peer_handle: wifi_aware::WifiAwarePeer,
        port: u16,
    },
}
/// The result of a discovery scan on a medium.
#[derive(Debug, Eq, PartialEq, Clone)]
pub struct ScanResult {
    /// The raw advertising data from the discovered device.
    pub advertising_content: Arc<Vec<u8>>,
    /// The type hint provided by medium manager.
    pub content_type_hint: ContentTypeHint,
    /// Connection information extracted from the scan, if available.
    pub scanned_connection_info: Option<ScannedConnectionInfo>,
    /// The medium on which the advertisement was discovered.
    pub medium: ScanMedium,
    /// The timestamp when this scan advertisement was received.
    pub discovery_time: Instant,
}
/// The specific physical-layer medium on which a device was discovered.
#[derive(Debug, Eq, PartialEq, Copy, Clone, Hash)]
pub enum ScanMedium {
    /// Bluetooth Low Energy.
    Ble,
    /// mDNS (Multicast DNS).
    Mdns,
    /// Wi-Fi Aware
    #[allow(unused)]
    WifiAware,
}
/// Received Signal Strength Indication (RSSI) from a discovered device.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Rssi {
    /// RSSI for a BLE device.
    Ble(i16),
    /// RSSI for a Wi-Fi device.
    #[allow(unused)]
    Wifi(i8),
}
/// An event generated by a discovery scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanEvent {
    /// A device was discovered.
    Discovered { id: ScanId, result: ScanResult },
    /// The RSSI of a discovered device has changed.
    Rssi { id: ScanId, rssi: Rssi },
    /// A previously discovered device has been lost.
    Lost { id: ScanId },
}
/// The specific medium used for a connection.
#[derive(Debug, Eq, PartialEq, Copy, Clone, Hash, Default)]
pub enum ConnectionMedium {
    /// BLE GATT.
    BleGatt,
    /// BLE L2CAP.
    #[default]
    BleL2cap,
    /// WiFi Direct.
    WifiDirect { network_role: NetworkRole },
    /// WiFi Aware.
    WifiAware,
    /// WiFi Hotspot.
    #[allow(dead_code)]
    WifiHotspot,
    /// WiFi LAN
    WifiLan,
    /// NFC
    Nfc,
}

impl ConnectionMedium {
    #[allow(dead_code)]
    pub(crate) fn is_high_speed(&self) -> bool {
        match self {
            ConnectionMedium::BleGatt => false,
            ConnectionMedium::BleL2cap => false,
            ConnectionMedium::WifiDirect { .. } => true,
            ConnectionMedium::WifiAware => true,
            ConnectionMedium::WifiHotspot => true,
            ConnectionMedium::WifiLan => true,
            ConnectionMedium::Nfc => false,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn is_adhoc_wifi(&self) -> bool {
        matches!(
            self,
            ConnectionMedium::WifiDirect { .. }
                | ConnectionMedium::WifiAware
                | ConnectionMedium::WifiHotspot
        )
    }
}

/// Represents capabilities of a local device for a specific medium.
#[derive(Debug, PartialEq, Eq, Clone)]
#[allow(dead_code)] // TODO: Remove when BWM is fully used
pub enum MediumCapability {
    WifiDirect {
        /// Supported Wi-Fi Direct channel frequencies in MHz.
        usable_channels: Vec<u32>,
        /// Frequency of the AP the device is currently connected to, if any.
        current_ap_frequency: Option<u32>,
    },
    WifiAware {
        /// Supported Wi-Fi Aware channel frequencies in MHz.
        usable_channels: Vec<u32>,
    }, // TODO: Add other mediums like Hotspot, USB, WebRTC
}
/// The type of the Adhoc network
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NetworkType {
    WifiDirect,
    WifiAware,
    #[allow(unused)]
    L2cap,
    #[allow(unused)]
    Gatt,
    #[allow(unused)]
    WifiInfra,
}
/// The role of the device in the network
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum NetworkRole {
    Host,
    Client,
}
/// The Adhoc network related information
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkInfo {
    pub(crate) network_type: NetworkType,
    pub(crate) network_role: NetworkRole,
    pub(crate) ip_address: IpAddr,
    pub(crate) scope_id: Option<u32>,
}

impl NetworkInfo {
    pub(crate) fn get_socket_address(&self, port: u16) -> SocketAddr {
        match self.ip_address {
            IpAddr::V4(ipv4) => SocketAddr::new(IpAddr::V4(ipv4), port),
            IpAddr::V6(ipv6) => SocketAddr::V6(std::net::SocketAddrV6::new(
                ipv6,
                port,
                0,
                self.scope_id.unwrap_or(0),
            )),
        }
    }
}

/// Represents a network created on a medium.
#[async_trait]
pub trait Network: Send + Sync + Debug {
    fn network_info(&self) -> NetworkInfo;
    #[allow(unused)]
    fn create_udp_socket(&self, port: u16) -> io::Result<Arc<dyn UdpSocket>>;
    /// Returns the bound socket if this network bound a socket early during setup.
    fn take_bound_socket(&mut self) -> Option<Arc<dyn UdpSocket>> {
        None
    }
    /// Waits for connection if this network requires lazy connection establishment (e.g. Wi-Fi Aware host).
    async fn wait_for_connection(&mut self) -> Result<(), MediumError> {
        Ok(())
    }

    /// Returns the peer's socket address if this is a point-to-point network and it is known.
    #[allow(unused)]
    fn peer_socket_address(&self) -> Option<SocketAddr> {
        None
    }

    /// Tears down the network.
    async fn teardown(&mut self);
}

/// Active server sockets exposed through broadcast or adhoc networks.
#[async_trait]
pub trait IncomingConnectionListener: Send + Sync {
    fn take_server_socket(&mut self) -> Option<ServerSocket>;
    #[allow(unused)]
    fn medium(&self) -> ConnectionMedium;
    fn active_state(&self) -> watch::Receiver<bool>;
    async fn stop(&mut self);
}

pub struct DefaultIncomingConnectionListener {
    pub server_socket: Option<ServerSocket>,
    #[allow(unused)]
    pub medium: ConnectionMedium,
    pub active_state: watch::Receiver<bool>,
}

#[async_trait]
impl IncomingConnectionListener for DefaultIncomingConnectionListener {
    fn take_server_socket(&mut self) -> Option<ServerSocket> {
        self.server_socket.take()
    }
    fn medium(&self) -> ConnectionMedium {
        self.medium
    }
    fn active_state(&self) -> watch::Receiver<bool> {
        self.active_state.clone()
    }
    async fn stop(&mut self) {
        let _ = self.server_socket.take();
    }
}
/// A one-to-many socket listener.
#[derive(Debug)]
pub enum ServerSocket {
    Udp(Arc<dyn UdpSocket>),
    Custom(mpsc::Receiver<Box<dyn PhysicalSocket>>),
}
/// A newtype wrapper for an asynchronous reader.
///
/// This struct holds a boxed `AsyncRead` trait object, providing a concrete type for
/// reading from a `PhysicalSocket`. It allows for asynchronous data reading from the
/// underlying socket.
#[derive(Clone)]
pub struct MediumReader(pub Arc<AsyncMutex<Box<dyn AsyncRead + Unpin + Send + Sync + 'static>>>);
/// A newtype wrapper for an asynchronous writer.
///
/// This struct holds a boxed `AsyncWrite` trait object, providing a concrete type for
/// writing to a `PhysicalSocket`. It allows for asynchronous data writing to the
/// underlying socket.
#[derive(Clone)]
pub struct MediumWriter(pub Arc<AsyncMutex<Box<dyn AsyncWrite + Unpin + Send + Sync + 'static>>>);
/// An abstraction over a physical, bidirectional communication socket.
///
/// This trait provides an asynchronous interface for interacting with a socket,
/// abstracting over the underlying communication medium (e.g., BLE, Wi-Fi).
/// It allows for reading and writing data asynchronously.
///
/// The socket is automatically closed when it is dropped.
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub trait PhysicalSocket: Send + Sync {
    /// Returns the `ConnectionMedium` of the socket.
    #[allow(dead_code)]
    fn medium(&self) -> ConnectionMedium;
    /// Returns an asynchronous `Reader` for the socket.
    fn reader(&self) -> MediumReader;
    /// Returns an asynchronous `Writer` for the socket.
    fn writer(&self) -> MediumWriter;
}
#[async_trait]
pub trait MediumManagerExt {
    #[allow(dead_code)]
    async fn get_local_medium_capabilities(&self) -> Vec<MediumCapability>;
}
#[async_trait]
impl MediumManagerExt for Arc<dyn MediumManager> {
    #[allow(dead_code)]
    async fn get_local_medium_capabilities(&self) -> Vec<MediumCapability> {
        let mut capabilities = Vec::new();
        match self.get_available_wifi_mediums().await {
            Ok(mediums) => {
                info!("[BWM_API] Available WiFi mediums: {mediums:?}");
                if mediums.contains(&NetworkType::WifiDirect) {
                    let usable_channels = self
                        .get_available_wifi_frequencies(
                            NetworkType::WifiDirect,
                            Some(NetworkRole::Host),
                        )
                        .await
                        .unwrap_or_default();
                    info!(
                        "[BWM_API] Available WiFi Direct frequencies (Host): {usable_channels:?}"
                    );
                    let current_ap_frequency =
                        self.get_connected_ap_frequency().await.unwrap_or_default();
                    info!("[BWM_API] Current AP frequency: {current_ap_frequency:?}");
                    capabilities.push(MediumCapability::WifiDirect {
                        usable_channels,
                        current_ap_frequency,
                    });
                }
                if mediums.contains(&NetworkType::WifiAware) {
                    let usable_channels = self
                        .get_available_wifi_frequencies(
                            NetworkType::WifiAware,
                            Some(NetworkRole::Host),
                        )
                        .await
                        .unwrap_or_default();
                    info!("[BWM_API] Available WiFi Aware frequencies (Host): {usable_channels:?}");
                    capabilities.push(MediumCapability::WifiAware { usable_channels });
                }
            }
            Err(e) => {
                info!("[BWM_API] Failed to get available WiFi mediums: {e:?}");
            }
        }
        capabilities
    }
}
/// Represents errors that can occur during medium operations.
#[derive(Error, Debug, Eq, PartialEq, Clone)]
#[allow(dead_code)] // TODO: Remove when BWM is fully used
pub enum MediumError {
    /// The requested broadcast medium is not supported.
    #[error("Requests unsupported medium.")]
    UnsupportedBroadcastMedium,
    /// The requested server type is not supported.
    #[error("Requests unsupported server type.")]
    UnsupportedConnectionServerType,
    /// Failed to start a connection server.
    #[error("Failed to start a connection server: {0:?}")]
    ServerStartFailure(ConnectionServerType),
    /// Failed to start broadcast over all mediums.
    #[error("Failed to start broadcast over all mediums")]
    BroadcastStart,
    /// Failed to start a scan.
    #[error("Failed to start scan")]
    ScanStart,
    /// The requested medium is not supported for this operation.
    #[error("Medium not supported: {0:?}")]
    UnsupportedMedium(ConnectionMedium),
    /// Operation failed due to invalid state.
    #[error("Invalid state for operation")]
    InvalidState,
    /// Connection attempt failed.
    #[error("Connection failed: {0}")]
    ConnectionFailed(String),
    /// Operation was cancelled.
    #[error("Operation cancelled")]
    OperationCancelled,
    /// Internal medium error.
    #[error("Internal error: {0}")]
    InternalError(String),
    /// Failed to start mDNS discovery.
    #[error("Failed to start mDNS discovery")]
    MdnsDiscoveryFailed,
    /// Failed to start mDNS registration.
    #[error("Failed to start mDNS registration")]
    MdnsRegistrationFailed,
    /// The provided arguments are invalid.
    #[error("The provided arguments are invalid")]
    InvalidArgument,
}
#[allow(
    unused,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    unused_results
)]
#[cfg(test)]
pub(crate) mod tests;
