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

//! This module serves as the entry point for managing all physical communication
//! mediums, such as BLE, Wi-Fi, etc.
//!
//! It provides a unified interface, `MediumManager`, for interacting with
//! different mediums. The `MediumManagerImpl` is the concrete implementation of
//! this interface.
//!
//! The `MediumManager` is responsible for:
//! - Broadcasting advertisements.
//! - Scanning for nearby devices.
//! - Establishing connections.
//! - Managing connection servers.
//!
//! It delegates the medium-specific logic to the corresponding state managers,
//! such as `BroadcastState`, `ScanState`, and `ConnectionState`.

mod broadcast;
mod connection;
mod scan;
mod server;
mod sockets;
mod wifi;

use crate::connection::CommunicationProtocol;
#[allow(unused_imports)]
use crate::discovery::DeviceUniqueId;
use crate::medium::manager::broadcast::BroadcastState;
use crate::medium::manager::connection::ConnectionState;
use crate::medium::manager::scan::ScanState;
use crate::medium::manager::server::ServerState;
use crate::medium::manager::wifi::WifiMediumApi;
#[allow(unused_imports)]
use crate::medium::{
    BroadcastMedium, BroadcastMediumRequest, BroadcastPriority, BroadcastingActiveSockets,
    BroadcastingNetwork, ConnectionInfo, ConnectionServerId, ConnectionServerInfo,
    ConnectionServerType, MediumConnectionRequest, MediumError, MediumManager, MediumScanPriority,
    Network, NetworkClientConfig, NetworkHostConfig, NetworkInfo, NetworkRole, NetworkType,
    PhysicalSocket, ScanEvent, ScanMedium,
};
use crate::{AlreadySubscribed, UserResolvableError};
use ::ble::api::uuids::BleUuid;
use ::ble::api::BleApi;
use ::ip_network::api::NetworkApi;
use ::mdns::api::MdnsApi;
use ::wifi_direct::{
    WifiDirectGroupConfig, WifiDirectGroupCreateResult, WifiDirectGroupJoinRequest,
    WifiDirectGroupToken, WifiDirectMedium,
};
use ::wifi_utilities::{WifiMediumUtilities, WifiOperationMode};
use async_trait::async_trait;
#[allow(unused_imports)]
use log::info;
#[allow(unused_imports)]
use mdns::api::{
    MdnsDiscoveryError, MdnsDiscoveryHandle, MdnsDiscoveryRequest, MdnsRegistrationError,
    MdnsRegistrationHandle, MdnsRegistrationRequest,
};
#[allow(unused_imports)]
use std::collections::{hash_map::DefaultHasher, HashMap, HashSet};
#[allow(unused_imports)]
use std::hash::{Hash, Hasher};
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;

const INCOMING_SOCKET_BUFFER_SIZE: usize = 10;
/// The buffer size for the channel that sends scan events from the `BleScan` manager to the
/// `MediumManager`.
const SCAN_EVENT_BUFFER_SIZE: usize = 100;
/// The service data UUID for Nearby Presence.
pub(super) const NP_BLE_SERVICE_DATA_UUID: BleUuid = BleUuid::Uuid16([0xfc, 0xf1]);
/// The service data UUID for Nearby Connections.
pub(super) const NC_BLE_SERVICE_DATA_UUID: BleUuid = BleUuid::Uuid16([0xfe, 0xf3]);

/// The duration in milliseconds to wait before considering a BLE device to be lost.
pub(super) const BLE_RESULT_LOST_TIMEOUT_MILLIS: u64 = 10 * 1000;

pub(super) const UP_MDNS_SERVICE_TYPE: &str = "_betocoreup._udp.";
pub(super) const TXT_KEY_BROADCAST_PACKET: &str = "bp";
const TXT_KEY_PORT: &str = "port";

// Struct to wrap the WifiDirectGroup from the wifi_direct crate
#[derive(Debug)]
#[allow(dead_code)]
struct WifiDirectGroupHandle {
    group: WifiDirectGroupCreateResult,
    wifi_medium_api: Arc<AsyncMutex<WifiMediumApi>>,
}

#[async_trait]
impl Network for WifiDirectGroupHandle {
    fn network_info(&self) -> NetworkInfo {
        NetworkInfo {
            network_type: NetworkType::WifiDirect,
            network_role: NetworkRole::Host,
            ip_address: self.group.owner_ip_addr,
        }
    }

    async fn teardown(&mut self) {
        let api = self.wifi_medium_api.lock().await;
        if let Err(e) = api.remove_wifi_direct_connection(self.group.group_token).await {
            log::error!("Failed to remove WifiDirect group: {e:?}");
        }
    }
}

// Struct to wrap the WifiDirectGroup for the client side
#[derive(Debug)]
#[allow(dead_code)]
struct WifiDirectClientHandle {
    group: WifiDirectGroupJoinRequest,
    wifi_medium_api: Arc<AsyncMutex<WifiMediumApi>>,
    local_ip_addr: IpAddr,
    group_token: WifiDirectGroupToken,
}

#[async_trait]
impl Network for WifiDirectClientHandle {
    fn network_info(&self) -> NetworkInfo {
        NetworkInfo {
            network_type: NetworkType::WifiDirect,
            network_role: NetworkRole::Client,
            ip_address: self.local_ip_addr,
        }
    }

    async fn teardown(&mut self) {
        let api = self.wifi_medium_api.lock().await;
        // TODO: Use the correct group token.
        if let Err(e) = api.remove_wifi_direct_connection(self.group_token).await {
            log::error!("Failed to disconnect from WifiDirect group: {e:?}");
        }
    }
}

/// Manages all physical communication mediums (e.g., BLE, Wi-Fi).
pub(crate) struct MediumManagerImpl {
    /// Manages the connection server state for all mediums.
    server_state: ServerState,
    /// Manages the state and operations for broadcasting across various mediums (e.g., BLE, mDNS).
    broadcast_state: BroadcastState,
    /// Manages the state and operations for scanning across various mediums (e.g., BLE).
    scan_state: ScanState,
    /// Manages the connection state for all mediums.
    connection_state: ConnectionState,
    wifi_medium_api: Option<Arc<AsyncMutex<WifiMediumApi>>>,
    #[allow(dead_code)]
    network_api: Option<Arc<dyn NetworkApi>>,
    #[allow(dead_code)]
    mdns_api: Option<Arc<dyn MdnsApi>>,
}

#[async_trait]
impl MediumManager for MediumManagerImpl {
    /// Updates the ongoing broadcasts across various mediums.
    async fn update_broadcast(
        &self,
        priority: BroadcastPriority,
        requests: Vec<BroadcastMediumRequest>,
    ) -> Result<(), MediumError> {
        self.broadcast_state.update_broadcast(priority, requests).await
    }
    async fn update_connection_server(
        &self,
        server_configs: HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>,
    ) -> Result<HashMap<ConnectionServerId, ConnectionServerInfo>, MediumError> {
        self.server_state.update_connection_server(server_configs).await
    }

    fn supported_broadcast_mediums(&self) -> &[BroadcastMedium] {
        self.broadcast_state.supported_broadcast_mediums()
    }

    fn supported_connection_server_types(&self) -> &[ConnectionServerType] {
        self.server_state.supported_connection_server_types()
    }

    /// Updates the ongoing scans across various mediums.
    ///
    /// This function delegates the update operation to the `ble_scan` manager.
    async fn update_scan(
        &self,
        priority: MediumScanPriority,
        mediums: HashSet<ScanMedium>,
    ) -> Result<(), MediumError> {
        self.scan_state.update_scan(priority, mediums).await
    }

    /// Returns the next scan event.
    async fn scan_event(&self) -> Option<ScanEvent> {
        self.scan_state.scan_event().await
    }

    /// Returns a slice of the supported discovery mediums.
    fn supported_discovery_mediums(&self) -> &[ScanMedium] {
        self.scan_state.supported_discovery_mediums()
    }

    #[allow(unused)]
    fn user_resolvable_error(&self) -> watch::Receiver<Arc<HashSet<UserResolvableError>>> {
        todo!()
    }

    async fn connect(
        &self,
        connection_request: MediumConnectionRequest,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn PhysicalSocket>, MediumError> {
        self.connection_state.connect(connection_request, cancellation_token).await
    }

    async fn host_network(
        &self,
        config: NetworkHostConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn Network>, MediumError> {
        let network: Box<dyn Network> = match config {
            NetworkHostConfig::WifiDirect { ssid, password, frequency } => {
                if let Some(wifi_medium_api_mutex) = &self.wifi_medium_api {
                    let config = WifiDirectGroupConfig {
                        ssid,
                        passphrase: password,
                        channel: frequency.map(|f| f as u16),
                    };

                    let api = wifi_medium_api_mutex.lock().await;
                    let mut wifi_direct = api.wifi_direct_api.lock().await;

                    let group = tokio::select! {
                        _ = cancellation_token.cancelled() => {
                            return Err(MediumError::InternalError("host_network WifiDirect cancelled".to_string()));
                        }

                        res = wifi_direct.create_group(config, cancellation_token.clone()) => {
                            res.map_err(|e| MediumError::InternalError(format!("Failed to create WifiDirect group: {e:?}")))?
                        }
                    };
                    let group_handle = WifiDirectGroupHandle {
                        group,
                        wifi_medium_api: wifi_medium_api_mutex.clone(),
                    };

                    Box::new(group_handle)
                } else {
                    return Err(MediumError::UnsupportedMedium(
                        super::ConnectionMedium::WifiDirect { network_role: NetworkRole::Host },
                    ));
                }
            }
        };

        Ok(network)
    }

    /// Joins an existing adhoc Wi-Fi network.
    async fn join_network(
        &self,
        config: NetworkClientConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn Network>, MediumError> {
        match config {
            NetworkClientConfig::WifiDirect { ssid, password, frequency } => {
                if let Some(wifi_medium_api_mutex) = &self.wifi_medium_api {
                    // ... tentative group logic ...
                    let tentative_group = WifiDirectGroupJoinRequest {
                        ssid,
                        passphrase: password,
                        frequency_mhz: frequency as u16,
                    };

                    let api = wifi_medium_api_mutex.lock().await;
                    let mut wifi_direct = api.wifi_direct_api.lock().await;
                    let client_network_info = tokio::select! {
                        _ = cancellation_token.cancelled() => {
                            return Err(MediumError::InternalError("join_network WifiDirect cancelled".to_string()));
                        }
                        res = wifi_direct.connect_to_group(tentative_group.clone(), cancellation_token.clone()) => {
                            res.map_err(|e| MediumError::InternalError(format!("Failed to join WifiDirect group: {e:?}")))?
                        }
                    };

                    let client_handle = WifiDirectClientHandle {
                        group: tentative_group,
                        wifi_medium_api: wifi_medium_api_mutex.clone(),
                        local_ip_addr: client_network_info.interface_ip_addr,
                        group_token: client_network_info.group_token,
                    };
                    Ok(Box::new(client_handle))
                } else {
                    Err(MediumError::UnsupportedMedium(super::ConnectionMedium::WifiDirect {
                        network_role: NetworkRole::Client,
                    }))
                }
            }
        }
    }

    /// Returns a receiver for monitoring broadcasting networks.
    ///
    /// This method allows the caller to subscribe to updates about active broadcasting networks.
    fn broadcasting_networks(
        &self,
    ) -> Result<mpsc::Receiver<BroadcastingNetwork>, AlreadySubscribed> {
        self.server_state.broadcasting_networks()
    }

    /// Returns a receiver for monitoring active server sockets.
    ///
    /// This method allows the caller to subscribe to updates about active server sockets
    /// that are ready to accept connections.
    fn active_server_sockets(
        &self,
    ) -> Result<mpsc::Receiver<BroadcastingActiveSockets>, AlreadySubscribed> {
        self.server_state.active_server_sockets()
    }

    /// Retrieves the list of Wi-Fi mediums that are currently available.
    ///
    /// # Returns
    ///
    /// A `Result` containing the `vec` of available Wi-Fi mediums. Will return
    /// `MediumError::InvalidState` if Wi-Fi is not enabled.
    async fn get_available_wifi_mediums(&self) -> Result<Vec<NetworkType>, MediumError> {
        let wifi_utils = self.get_wifi_utils().await?;
        if !wifi_utils.is_wifi_enabled() {
            log::error!("Unable to get available mediums since Wifi is not enabled");
            return Err(MediumError::InvalidState);
        }

        let mut available_mediums = Vec::new();
        if wifi_utils.is_p2p_supported().await {
            available_mediums.push(NetworkType::WifiDirect);
        }
        if wifi_utils.is_aware_supported().await {
            available_mediums.push(NetworkType::WifiAware);
        }
        Ok(available_mediums)
    }

    /// Retrieves the list of available frequencies for the specified Wi-Fi type and role.
    ///
    /// # Arguments
    ///
    /// * `network_type` - the type of the network (ex. Wi-Fi Direct, Wi-Fi Aware)
    /// * `network_role` - the role in the network (ex. Host, Client). Required for
    ///                    Wi-Fi Direct, but should be set to `None` for Wi-Fi Aware.
    ///
    /// # Returns
    ///
    /// A `Result` containing the `vec` of available frequencies. Will return
    /// `MediumError::InvalidState` if Wi-Fi is not enabled.
    #[allow(unused)]
    async fn get_available_wifi_frequencies(
        &self,
        network_type: NetworkType,
        network_role: Option<NetworkRole>,
    ) -> Result<Vec<u32>, MediumError> {
        let wifi_utils = self.get_wifi_utils().await?;
        if !wifi_utils.is_wifi_enabled() {
            log::error!("Unable to get available frequencies since Wifi is not enabled");
            return Err(MediumError::InvalidState);
        }

        let operation_mode = match (network_type, network_role) {
            (NetworkType::WifiDirect, Some(NetworkRole::Client)) => {
                WifiOperationMode::WifiDirectGroupClient
            }
            (NetworkType::WifiDirect, Some(NetworkRole::Host)) => {
                WifiOperationMode::WifiDirectGroupOwner
            }
            (NetworkType::WifiAware, _) => WifiOperationMode::WifiAware,
            _ => return Err(MediumError::InvalidArgument),
        };

        wifi_utils.get_available_frequencies(operation_mode).map_err(Into::into)
    }

    /// Select an optimal Wi-Fi frequency given the local and remote device capabilities.
    ///
    /// For Wi-Fi Direct, this function should only be called by the group owner device.
    ///
    /// # Arguments
    ///
    /// * `network_type` - the type of the network (ex. Wi-Fi Direct, Wi-Fi Aware)
    /// * `remote_frequencies` - the frequencies available on the remote device
    /// * `remote_ap_frequency` - the frequency (in MHz) of the connected AP for the
    ///                           remote device, or `None` if no AP is connected
    ///
    /// # Returns
    ///
    /// A `Result` containing the optimal Wi-Fi frequency if available. Will return
    /// `MediumError::InvalidState` if Wi-Fi is not enabled, or if an optimal
    /// frequency could not be found.
    #[allow(unused)]
    async fn select_optimal_wifi_frequency(
        &self,
        network_type: NetworkType,
        remote_frequencies: &[u32],
        remote_ap_frequency: Option<u32>,
    ) -> Result<u32, MediumError> {
        let wifi_utils = self.get_wifi_utils().await?;
        if !wifi_utils.is_wifi_enabled() {
            log::error!("Unable to select optimal frequency since Wifi is not enabled");
            return Err(MediumError::InvalidState);
        }
        let scan_frequencies = wifi_utils.get_scan_frequencies().ok();

        // Function should only be called by the device in the host role
        let network_role = Some(NetworkRole::Host);
        let local_frequencies =
            self.get_available_wifi_frequencies(network_type, network_role).await?;
        let local_ap_frequency = self.get_connected_ap_frequency().await?;
        WifiMediumApi::select_optimal_wifi_frequency(
            &local_frequencies,
            remote_frequencies,
            local_ap_frequency,
            remote_ap_frequency,
            scan_frequencies,
        )
    }

    /// Get the frequency of the currently connected Wi-Fi access point.
    ///
    /// # Returns
    ///
    /// A `Result` containing the frequency of the connected AP, or `None`
    /// if no access point is connected.
    async fn get_connected_ap_frequency(&self) -> Result<Option<u32>, MediumError> {
        let wifi_utils = self.get_wifi_utils().await?;
        if !wifi_utils.is_wifi_enabled() {
            log::error!("Unable to get the AP frequency since Wifi is not enabled");
            return Err(MediumError::InvalidState);
        }
        wifi_utils.get_connected_ap_frequency().map_err(Into::into)
    }
}

impl MediumManagerImpl {
    pub(crate) fn new(
        ble_api: Arc<dyn BleApi>,
        mdns_api: Option<Arc<dyn MdnsApi>>,
        wifi_direct_api: Option<Arc<AsyncMutex<dyn WifiDirectMedium>>>,
        wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>>,
        network_api: Option<Arc<dyn NetworkApi>>,
    ) -> Self {
        let broadcast_state = BroadcastState::new(ble_api.clone(), mdns_api.clone());
        let wifi_medium = wifi_direct_api.as_ref().map(|api| {
            Arc::new(AsyncMutex::new(WifiMediumApi::new(api.clone(), wifi_utilities_api.clone())))
        });

        Self {
            server_state: ServerState::new(ble_api.clone(), network_api.clone()),
            broadcast_state,
            scan_state: ScanState::new(ble_api.clone(), mdns_api.clone()),
            connection_state: ConnectionState::new(ble_api),
            wifi_medium_api: wifi_medium,
            network_api,
            mdns_api,
        }
    }

    /// Helper function to retrieve the `wifi_utils` object if available.
    async fn get_wifi_utils(&self) -> Result<Arc<dyn WifiMediumUtilities>, MediumError> {
        if let Some(api_mutex) = &self.wifi_medium_api {
            let api = api_mutex.lock().await;
            if let Some(utils) = &api.wifi_utilities_api {
                return Ok(utils.clone());
            }
        }
        log::error!("Unable to retrieve wifi_utils");
        Err(MediumError::InvalidState)
    }
}
