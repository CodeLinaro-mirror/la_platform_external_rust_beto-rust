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
pub mod sockets;
pub(crate) mod wifi;

use crate::medium::ble_network::BleNetwork;
use crate::medium::manager::broadcast::BroadcastState;
use crate::medium::manager::connection::ConnectionState;
use crate::medium::manager::scan::ScanState;
use crate::medium::manager::server::ServerState;
use crate::medium::manager::wifi::WifiMediumApi;
use crate::medium::{
    BroadcastMedium, BroadcastMediumRequest, BroadcastPriority, ConnectionServerId,
    ConnectionServerInfo, ConnectionServerType, IncomingConnectionListener,
    MediumConnectionRequest, MediumError, MediumManager, MediumScanPriority, Network, NetworkRole,
    NetworkType, PhysicalSocket, ScanEvent, ScanMedium,
};
use crate::AlreadySubscribed;
use ::ble::api::uuids::BleUuid;
use ::ble::api::BleApi;
use ::mdns::api::MdnsApi;
use ::wifi_aware::WifiAwareMedium;
use ::wifi_direct::WifiDirectMedium;
use ::wifi_utilities::{WifiMediumUtilities, WifiOperationMode};
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;
use unified_protocol_common::IOContext;

const INCOMING_SOCKET_BUFFER_SIZE: usize = 10;
/// The buffer size for the channel that sends scan events from the `BleScan` manager to the
/// `MediumManager`.
const SCAN_EVENT_BUFFER_SIZE: usize = 100;
/// The service data UUID Unified Protocol uses for BLE.
pub(super) const UP_BLE_SERVICE_DATA_UUID: BleUuid = BleUuid::Uuid16([0xfc, 0x3e]);

/// The duration in milliseconds to wait before considering a BLE device to be lost.
pub(super) const BLE_RESULT_LOST_TIMEOUT_MILLIS: u64 = 10 * 1000;

pub(super) const UP_MDNS_SERVICE_TYPE: &str = "_betocoreup._udp.";
pub(super) const TXT_KEY_BROADCAST_PACKET: &str = "bp";
const TXT_KEY_PORT: &str = "port";

/// Manages all physical communication mediums (e.g., BLE, Wi-Fi).
pub struct MediumManagerImpl {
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
    wifi_aware_api: Option<Arc<AsyncMutex<dyn WifiAwareMedium>>>,
    #[allow(dead_code)]
    mdns_api: Option<Arc<dyn MdnsApi>>,
    #[allow(dead_code)]
    nfc_provider: Option<Arc<dyn crate::medium::nfc::NfcProvider>>,
    _io_context: IOContext,
    adhoc_network_manager: Arc<dyn crate::medium::adhoc_network::AdhocNetworkManager>,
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
        server_configs: HashMap<ConnectionServerId, ConnectionServerType>,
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
        fixed_identity_hashes: Option<Vec<identity_codec::api::FixedIdentityHash>>,
    ) -> Result<(), MediumError> {
        self.scan_state.update_scan(priority, mediums, fixed_identity_hashes).await
    }

    /// Returns the next scan event.
    async fn scan_event(&self) -> Option<ScanEvent> {
        self.scan_state.scan_event().await
    }

    /// Returns a slice of the supported discovery mediums.
    fn supported_discovery_mediums(&self) -> &[ScanMedium] {
        self.scan_state.supported_discovery_mediums()
    }

    fn is_wifi_aware_supported(&self) -> bool {
        self.wifi_aware_api.is_some()
    }

    async fn connect(
        &self,
        connection_request: MediumConnectionRequest,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn PhysicalSocket>, MediumError> {
        self.connection_state.connect(connection_request, cancellation_token).await
    }

    async fn connect_as_network(
        &self,
        connection_request: MediumConnectionRequest,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn Network>, MediumError> {
        let socket = self.connect(connection_request, cancellation_token).await?;
        let ble_net = BleNetwork::new(socket, NetworkRole::Client)
            .await
            .map_err(|e| MediumError::ConnectionFailed(e.to_string()))?;
        Ok(Box::new(ble_net))
    }

    fn adhoc_network_manager(&self) -> Arc<dyn crate::medium::adhoc_network::AdhocNetworkManager> {
        self.adhoc_network_manager.clone()
    }

    /// Returns a receiver for monitoring active server sockets.
    ///
    /// This method allows the caller to subscribe to updates about active server sockets
    /// that are ready to accept connections.
    fn active_server_sockets(
        &self,
    ) -> Result<mpsc::Receiver<Box<dyn IncomingConnectionListener>>, AlreadySubscribed> {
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

    /// Select an optimal Wi-Fi frequency given the host and client device capabilities.
    ///
    /// This function should only be called by the client device.
    ///
    /// # Arguments
    ///
    /// * `network_type` - the type of the network (ex. Wi-Fi Direct, Wi-Fi Aware)
    /// * `host_frequencies` - the frequencies available on the host device
    /// * `host_ap_frequency` - the frequency (in MHz) of the connected AP for the
    ///                         host device, or `None` if no AP is connected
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
        host_frequencies: &[u32],
        host_ap_frequency: Option<u32>,
    ) -> Result<u32, MediumError> {
        let wifi_utils = self.get_wifi_utils().await?;
        if !wifi_utils.is_wifi_enabled() {
            log::error!("Unable to select optimal frequency since Wifi is not enabled");
            return Err(MediumError::InvalidState);
        }
        let scan_frequencies = wifi_utils.get_scan_frequencies().ok();

        // Function should only be called by the device in the client role
        let network_role = Some(NetworkRole::Client);
        let client_frequencies =
            self.get_available_wifi_frequencies(network_type, network_role).await?;
        let client_ap_frequency = self.get_connected_ap_frequency().await?;
        WifiMediumApi::select_optimal_wifi_frequency(
            &client_frequencies,
            host_frequencies,
            client_ap_frequency,
            host_ap_frequency,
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
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        ble_api: Arc<dyn BleApi>,
        mdns_api: Option<Arc<dyn MdnsApi>>,
        wifi_direct_api: Option<Arc<AsyncMutex<dyn WifiDirectMedium>>>,
        wifi_aware_api: Option<Arc<AsyncMutex<dyn WifiAwareMedium>>>,
        wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>>,
        nfc_provider: Option<Arc<dyn crate::medium::nfc::NfcProvider>>,
        io_context: IOContext,
    ) -> Self {
        let wifi_medium = wifi_direct_api.as_ref().map(|api| {
            Arc::new(AsyncMutex::new(WifiMediumApi::new(api.clone(), wifi_utilities_api.clone())))
        });

        let (incoming_connection_sender, incoming_connection_receiver) =
            mpsc::channel(INCOMING_SOCKET_BUFFER_SIZE);

        let adhoc_network_manager =
            Arc::new(crate::medium::adhoc_network::AdhocNetworkManagerImpl::new(
                io_context.clone(),
                wifi_direct_api.clone(),
                wifi_aware_api.clone(),
                wifi_utilities_api.clone(),
                incoming_connection_sender.clone(),
            ));
        adhoc_network_manager.set_weak_self(Arc::downgrade(&adhoc_network_manager));

        let is_wifi_aware_supported = wifi_aware_api.is_some();
        let broadcast_state = BroadcastState::new(
            ble_api.clone(),
            mdns_api.clone(),
            adhoc_network_manager.clone(),
            is_wifi_aware_supported,
        );
        let scan_state = ScanState::new(
            ble_api.clone(),
            mdns_api.clone(),
            adhoc_network_manager.clone(),
            is_wifi_aware_supported,
        );
        Self {
            server_state: ServerState::new(
                ble_api.clone(),
                io_context.clone(),
                incoming_connection_sender,
                incoming_connection_receiver,
                is_wifi_aware_supported,
            ),
            broadcast_state,
            scan_state,
            connection_state: ConnectionState::new(ble_api, nfc_provider.clone()),
            wifi_medium_api: wifi_medium,
            wifi_aware_api,
            mdns_api,
            nfc_provider,
            _io_context: io_context,
            adhoc_network_manager,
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
