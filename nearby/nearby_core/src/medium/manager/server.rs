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

//! Provides server-side functionality for various connection mediums, abstracting the
//! management of incoming connections and server lifecycle.

use crate::connection::CommunicationProtocol;
use crate::medium::manager::sockets::l2cap_socket::L2capSocket;

use crate::medium::manager::sockets::gatt_socket::{self, GattServerSocket};
use crate::medium::manager::INCOMING_SOCKET_BUFFER_SIZE;
#[allow(unused_imports)]
use crate::medium::{
    BroadcastingActiveSockets, BroadcastingNetwork, ConnectionMedium, ConnectionServerId,
    ConnectionServerInfo, ConnectionServerType, MediumError, Network, NetworkInfo, NetworkRole,
    NetworkType, PhysicalSocket, ServerSocket,
};
use crate::AlreadySubscribed;
#[allow(unused_imports)]
use async_trait::async_trait;
use ble::api::identifier::Identifier;
use ble::api::{
    BleApi, GattCharacteristic, GattCharacteristicPermissions, GattCharacteristicProperties,
    GattServer, GattServerEvent, GattService, L2capConnection, L2capServer,
};
#[allow(unused_imports)]
use ip_network::api::{
    BluetoothL2capServerOptions, BluetoothOptions, NetworkApi, NetworkError, NetworkHandle,
    NetworkRequest, NetworkState, NetworkTransport,
};
use log::{error, info, warn};
use std::collections::HashMap;
use std::mem;
#[allow(unused_imports)]
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};
use tokio::task;
use tokio::task::JoinHandle;
use unified_protocol_common::get_network_io;

/// Map of client identifiers to their GattServerSocket and event sender.
type ClientSocketsMap =
    HashMap<Identifier, (Arc<GattServerSocket>, mpsc::UnboundedSender<GattServerEvent>)>;

/// Manages the lifecycle and incoming connections for various connection servers
/// (e.g., L2CAP, TCP).
pub(super) struct ServerState {
    l2cap_server_state: AsyncMutex<L2capServerState>,
    gatt_server_state: AsyncMutex<GattServerState>,
    tcp_server_state: AsyncMutex<TcpServerState>,
    udp_server_state: AsyncMutex<UdpServerState>,

    incoming_active_socket_receiver: Mutex<Option<mpsc::Receiver<BroadcastingActiveSockets>>>,
    incoming_active_network_receiver: Mutex<Option<mpsc::Receiver<BroadcastingNetwork>>>,
}

impl ServerState {
    /// Creates a new `ServerState` instance.
    pub(super) fn new(ble_api: Arc<dyn BleApi>, _network_api: Option<Arc<dyn NetworkApi>>) -> Self {
        let (incoming_active_socket_sender, incoming_active_socket_receiver) =
            mpsc::channel(INCOMING_SOCKET_BUFFER_SIZE);
        let (_incoming_active_network_sender, incoming_active_network_receiver) =
            mpsc::channel(INCOMING_SOCKET_BUFFER_SIZE);

        let l2cap_server_state =
            L2capServerState::new(ble_api.clone(), incoming_active_socket_sender.clone());
        let gatt_server_state =
            GattServerState::new(ble_api.clone(), incoming_active_socket_sender.clone());

        Self {
            l2cap_server_state: AsyncMutex::new(l2cap_server_state),
            gatt_server_state: AsyncMutex::new(gatt_server_state),
            tcp_server_state: AsyncMutex::new(TcpServerState::new(
                incoming_active_socket_sender.clone(),
            )),
            udp_server_state: AsyncMutex::new(UdpServerState::new(
                incoming_active_socket_sender.clone(),
            )),

            incoming_active_socket_receiver: Mutex::new(Some(incoming_active_socket_receiver)),
            incoming_active_network_receiver: Mutex::new(Some(incoming_active_network_receiver)),
        }
    }

    /// Updates the set of active connection servers. Starts new servers for the given
    /// `server_configs` and stops any servers that are no longer in the set.
    ///
    /// Returns a map of `ConnectionServerId` to `ConnectionServerInfo` for successfully
    /// started servers.
    pub(super) async fn update_connection_server(
        &self,
        server_configs: HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>,
    ) -> Result<HashMap<ConnectionServerId, ConnectionServerInfo>, MediumError> {
        // First, validate that the current platform supports all requested server types.
        let supported_server_types = self.supported_connection_server_types();
        if server_configs
            .values()
            .any(|(_, server_type)| !supported_server_types.contains(server_type))
        {
            return Err(MediumError::UnsupportedConnectionServerType);
        }

        // Handle L2CAP server requests.
        // Filter for L2CAP server requests and update the L2CAP server state.
        let l2cap_server_ids =
            Self::get_server_configs_by_type(&server_configs, ConnectionServerType::L2cap);
        let id_psm_map =
            self.l2cap_server_state.lock().await.update(l2cap_server_ids.clone()).await;
        if !l2cap_server_ids.is_empty() && id_psm_map.is_empty() {
            return Err(MediumError::ServerStartFailure(ConnectionServerType::L2cap));
        }
        // Map the resulting PSMs to `ConnectionServerInfo` objects.
        let mut server_info_map: HashMap<ConnectionServerId, ConnectionServerInfo> = id_psm_map
            .into_iter()
            .map(|(id, psm)| (id, ConnectionServerInfo::L2cap { psm }))
            .collect();

        // Handle GATT server requests.
        let gatt_server_ids =
            Self::get_server_configs_by_type(&server_configs, ConnectionServerType::Gatt);
        if let Ok(id_gatt_map) = self.gatt_server_state.lock().await.update(gatt_server_ids).await {
            server_info_map.extend(id_gatt_map.into_iter())
        }

        // Handle TCP server requests.
        let tcp_server_ids =
            Self::get_server_configs_by_type(&server_configs, ConnectionServerType::Tcp);
        if let Ok(id_tcp_socket_map) =
            self.tcp_server_state.lock().await.update(tcp_server_ids).await
        {
            server_info_map.extend(id_tcp_socket_map.into_iter())
        }
        // Handle UDP server requests.
        let udp_server_ids =
            Self::get_server_configs_by_type(&server_configs, ConnectionServerType::Udp);
        if let Ok(id_udp_socket_map) =
            self.udp_server_state.lock().await.update(udp_server_ids).await
        {
            server_info_map.extend(id_udp_socket_map.into_iter())
        }

        Ok(server_info_map)
    }

    /// Returns a slice of `ConnectionServerType`s supported by this `ServerState`.
    pub(super) fn supported_connection_server_types(&self) -> &[ConnectionServerType] {
        // TODO: Read from system state.
        &[
            ConnectionServerType::L2cap,
            ConnectionServerType::Gatt,
            ConnectionServerType::Tcp,
            ConnectionServerType::Udp,
        ]
    }

    pub(super) fn broadcasting_networks(
        &self,
    ) -> Result<mpsc::Receiver<BroadcastingNetwork>, AlreadySubscribed> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut receiver = self.incoming_active_network_receiver.lock().expect("Lock poisoned");
        receiver.take().ok_or(AlreadySubscribed {})
    }

    pub(super) fn active_server_sockets(
        &self,
    ) -> Result<mpsc::Receiver<BroadcastingActiveSockets>, AlreadySubscribed> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut receiver = self.incoming_active_socket_receiver.lock().expect("Lock poisoned");
        receiver.take().ok_or(AlreadySubscribed {})
    }

    fn get_server_configs_by_type(
        server_configs: &HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>,
        requested_server_type: ConnectionServerType,
    ) -> HashMap<ConnectionServerId, CommunicationProtocol> {
        server_configs
            .iter()
            .filter_map(|(k, (communication_protocol, server_type))| {
                if *server_type == requested_server_type {
                    Some((*k, *communication_protocol))
                } else {
                    None
                }
            })
            .collect()
    }

    /// Monitors for incoming L2CAP connections and forwards them as physical sockets.
    fn monitor_incoming_connections(
        mut incoming_connections: UnboundedReceiver<Box<dyn L2capConnection>>,
        incoming_socket_sender: mpsc::Sender<Box<dyn PhysicalSocket>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(connection) = incoming_connections.recv().await {
                let socket = Box::new(L2capSocket::new(connection));
                if incoming_socket_sender.send(socket).await.is_err() {
                    warn!("Failed to send incoming connection through channel");
                    break;
                }
            }
        })
    }
}

/// Holds information about an active GATT server.
#[allow(dead_code)]
struct GattServerInfo {
    /// The underlying `GattServer` instance.
    gatt_server: Arc<AsyncMutex<Box<dyn GattServer>>>,
    /// Task handle for the event loop monitoring client connections/events for this server.
    event_task: JoinHandle<()>,
    broadcast_state_sender: watch::Sender<bool>,
}

/// Manages the lifecycle of the GATT server.
pub(super) struct GattServerState {
    /// The BLE API interface.
    ble_api: Arc<dyn BleApi>,
    /// The active GATT servers.
    gatt_servers: HashMap<ConnectionServerId, GattServerInfo>,
    /// Active connections to clients, per server.
    client_sockets: Arc<AsyncMutex<HashMap<ConnectionServerId, ClientSocketsMap>>>,
    active_socket_sender: mpsc::Sender<BroadcastingActiveSockets>,
}

impl GattServerState {
    /// Creates a new `GattServerState` instance.
    fn new(
        ble_api: Arc<dyn BleApi>,
        active_socket_sender: mpsc::Sender<BroadcastingActiveSockets>,
    ) -> Self {
        Self {
            ble_api,
            gatt_servers: HashMap::new(),
            client_sockets: Arc::new(AsyncMutex::new(HashMap::new())),
            active_socket_sender,
        }
    }

    fn get_gatt_service() -> GattService {
        GattService {
            handle: None,
            is_primary: Some(true),
            uuid: gatt_socket::UP_SERVICE_UUID,
            characteristics: vec![
                GattCharacteristic {
                    handle: None,
                    service_handle: None,
                    uuid: gatt_socket::UP_CLIENT_TX_UUID,
                    properties: GattCharacteristicProperties::WRITE
                        | GattCharacteristicProperties::WRITE_WITHOUT_RESPONSE,
                    permissions: GattCharacteristicPermissions::WRITE,
                    descriptors: vec![],
                },
                GattCharacteristic {
                    handle: None,
                    service_handle: None,
                    uuid: gatt_socket::UP_CLIENT_RX_UUID,
                    properties: GattCharacteristicProperties::NOTIFY
                        | GattCharacteristicProperties::INDICATE,
                    permissions: GattCharacteristicPermissions::READ,
                    descriptors: vec![],
                },
            ],
        }
    }

    /// Starts new GATT servers for the given `server_ids` and stops any servers that are
    /// no longer in the set.
    pub(super) async fn update(
        &mut self,
        server_ids: HashMap<ConnectionServerId, CommunicationProtocol>,
    ) -> Result<HashMap<ConnectionServerId, ConnectionServerInfo>, MediumError> {
        for (&server_id, &communication_protocol) in server_ids.iter() {
            if !self.gatt_servers.contains_key(&server_id) {
                warn!("Starting GATT server for {server_id:?}");
                let ble_api = self.ble_api.clone();
                let service = Self::get_gatt_service();

                let gatt_server_start_task =
                    task::spawn_blocking(move || ble_api.start_gatt_server(service));

                match gatt_server_start_task.await {
                    Ok(Ok(gatt_server)) => {
                        info!("Successfully started GATT server for {server_id:?}");
                        let (broadcast_state_sender, broadcast_state) = watch::channel(true);
                        let gatt_server_arc = Arc::new(AsyncMutex::new(gatt_server));

                        let event_task = tokio::spawn(Self::handle_gatt_server_events(
                            server_id,
                            gatt_server_arc.clone(),
                            self.client_sockets.clone(),
                            self.active_socket_sender.clone(),
                            communication_protocol,
                            broadcast_state.clone(),
                        ));
                        let server_info = GattServerInfo {
                            gatt_server: gatt_server_arc,
                            broadcast_state_sender,
                            event_task,
                        };
                        let _ = self.gatt_servers.insert(server_id, server_info);
                        // TODO: Send active socket to channel - This is now handled inside the event loop.
                    }
                    Ok(Err(e)) => {
                        warn!("Failed to start GATT server for {server_id:?}: {e}");
                    }
                    Err(e) => {
                        warn!("Failed to start GATT server task for {server_id:?}: {e}");
                    }
                }
            }

            // GATT servers are not stopped here to maintain existing connections,
            // even if the broadcast that initiated them stops.
            // TODO: Implement a mechanism to clean up unused GATT servers.
        }
        // TODO: Return information about the started servers
        Ok(HashMap::new())
    }
    async fn handle_gatt_server_events(
        server_id: ConnectionServerId,
        gatt_server_arc: Arc<AsyncMutex<Box<dyn GattServer>>>,
        client_handlers: Arc<AsyncMutex<HashMap<ConnectionServerId, ClientSocketsMap>>>,
        active_socket_sender: mpsc::Sender<BroadcastingActiveSockets>,
        communication_protocol: CommunicationProtocol,
        broadcast_state: watch::Receiver<bool>,
    ) {
        let mut event_receiver = {
            let mut server_guard = gatt_server_arc.lock().await;
            match server_guard.event() {
                Ok(receiver) => receiver,
                Err(e) => {
                    error!("Failed to get event receiver from GATT server {server_id:?}: {e:?}");
                    return;
                }
            }
        };

        info!("GATT server event loop started for {server_id:?}");

        let (client_socket_sender, client_socket_receiver) =
            mpsc::channel::<Box<dyn PhysicalSocket>>(INCOMING_SOCKET_BUFFER_SIZE);

        // Send the receiver end out immediately
        let active_socket = BroadcastingActiveSockets {
            server_socket: ServerSocket::Custom(client_socket_receiver),
            medium: ConnectionMedium::BleGatt,
            broadcast_state, // Pass the receiver
            communication_protocol,
        };
        if active_socket_sender.send(active_socket).await.is_err() {
            warn!("Failed to send GATT ServerSocket to channel for server {server_id:?}");
            return;
        }

        while let Some(event_result) = event_receiver.recv().await {
            match event_result {
                Ok(event) => {
                    match event {
                        ble::api::GattServerEvent::ClientConnectionStateChanged { state } => {
                            info!(
                                "GATT Client {:?} connection state changed for server {:?}: {:?}",
                                state.client, server_id, state.state
                            );
                            let mut client_handlers_map = client_handlers.lock().await;
                            let server_clients =
                                client_handlers_map.entry(server_id).or_insert_with(HashMap::new);

                            if state.state == ble::api::GattConnectionState::Connected {
                                let (event_tx, event_rx) =
                                    mpsc::unbounded_channel::<GattServerEvent>();
                                match GattServerSocket::new(state.client, gatt_server_arc.clone(), event_rx) {
                                    Ok(socket) => {
                                        let _ = server_clients.insert(state.client, (socket.clone(), event_tx));
                                        // Send the new PhysicalSocket to the consumer
                                        if client_socket_sender.send(Box::new(socket)).await.is_err() {
                                            error!("Failed to send connected GATT socket to receiver for server {server_id:?}");
                                            let _ = server_clients.remove(&state.client);
                                        } else {
                                            info!("New GATT client {:?} connected and sent to receiver for server {:?}", state.client, server_id);
                                        }
                                    }
                                    Err(e) => error!("Failed to create GattServerSocket for client {:?} on server {:?}: {:?}", state.client, server_id, e),
                                }
                            } else if server_clients.remove(&state.client).is_some() {
                                info!(
                                    "GATT client {:?} disconnected from server {:?}",
                                    state.client, server_id
                                );
                            }
                        }
                        other_event => {
                            let client_id = match &other_event {
                                ble::api::GattServerEvent::CharacteristicWriteRequest {
                                    client,
                                    ..
                                } => Some(*client),
                                ble::api::GattServerEvent::CharacteristicReadRequest {
                                    client,
                                    ..
                                } => Some(*client),
                                ble::api::GattServerEvent::DescriptorReadRequest {
                                    client, ..
                                } => Some(*client),
                                ble::api::GattServerEvent::DescriptorWriteRequest {
                                    client,
                                    ..
                                } => Some(*client),
                                ble::api::GattServerEvent::MtuChanged { client, .. } => {
                                    Some(*client)
                                }
                                _ => None,
                            };
                            if let Some(client_id) = client_id {
                                let sender = {
                                    let client_handlers_map = client_handlers.lock().await;
                                    if let Some(server_clients) =
                                        client_handlers_map.get(&server_id)
                                    {
                                        server_clients.get(&client_id).map(|(_, tx)| tx.clone())
                                    } else {
                                        None
                                    }
                                }; // Lock released here

                                if let Some(event_tx) = sender {
                                    if let Err(e) = event_tx.send(other_event) {
                                        error!(
                                            "Failed to send event to GattServerSocket for client {client_id:?} on server {server_id:?}: {e:?}"
                                        );
                                    }
                                } else {
                                    warn!("Received GATT event for unknown client {client_id:?} on server {server_id:?}");
                                }
                            } else {
                                warn!(
                                    "Unhandled event type in GATT event forwarder: {other_event:?}"
                                );
                            }
                        }
                    }
                }
                Err(e) => {
                    error!("Error in GATT server event stream for server {server_id:?}: {e:?}")
                }
            }
        }
        info!("GATT server event loop ended for {server_id:?}");
    }
}

/// Manages the lifecycle of the L2CAP server.
///
/// This struct ensures that the L2CAP server is started only when needed and properly
/// stopped when it's no longer required, preventing resource leaks.
pub(super) struct L2capServerState {
    /// The BLE API interface.
    ble_api: Arc<dyn BleApi>,
    /// The active L2CAP servers.
    l2cap_servers: HashMap<ConnectionServerId, L2capServerInfo>,
    active_socket_sender: mpsc::Sender<BroadcastingActiveSockets>,
}

/// Holds information about an active L2CAP server.
struct L2capServerInfo {
    /// The underlying `L2capServer` instance.
    l2cap_server: Box<dyn L2capServer>,
    /// The task responsible for monitoring incoming connections for this server.
    incoming_connection_monitoring_task: JoinHandle<()>,
    /// The Protocol/Service Multiplexer (PSM) for this server.
    psm: u16,
    broadcast_state_sender: watch::Sender<bool>,
}

impl L2capServerState {
    /// Creates a new `L2capServerState` instance.
    fn new(
        ble_api: Arc<dyn BleApi>,
        active_socket_sender: mpsc::Sender<BroadcastingActiveSockets>,
    ) -> Self {
        Self { ble_api, l2cap_servers: HashMap::new(), active_socket_sender }
    }

    /// Starts new L2CAP servers for the given `server_ids` and stops any servers that are
    /// no longer in the set.
    ///
    /// Returns a map of `ConnectionServerId` to the PSM of each successfully started server.
    pub(super) async fn update(
        &mut self,
        server_ids: HashMap<ConnectionServerId, CommunicationProtocol>,
    ) -> HashMap<ConnectionServerId, u16> {
        for (&server_id, &communication_protocol) in server_ids.iter() {
            if !self.l2cap_servers.contains_key(&server_id) {
                let ble_api = self.ble_api.clone();
                let l2cap_server_start_task =
                    task::spawn_blocking(move || ble_api.start_l2cap_listening());
                let Ok(l2cap_server) = l2cap_server_start_task.await else {
                    warn!("Failed to start L2CAP server: {server_id:?}, join error.");
                    continue;
                };
                let Ok(mut l2cap_server) = l2cap_server else {
                    warn!("Failed to start L2CAP server: {server_id:?}");
                    continue;
                };
                let psm = l2cap_server.psm();
                #[allow(clippy::expect_used)]
                let incoming_connections =
                    l2cap_server.incoming_connections().expect("First subscription shouldn't fail");
                let (socket_sender, socket_receiver) = mpsc::channel(INCOMING_SOCKET_BUFFER_SIZE);
                let incoming_connection_monitoring_task =
                    ServerState::monitor_incoming_connections(incoming_connections, socket_sender);
                let server_socket = ServerSocket::Custom(socket_receiver);
                let broadcast_state_sender = watch::Sender::new(true);
                let active_socket = BroadcastingActiveSockets {
                    server_socket,
                    medium: ConnectionMedium::BleL2cap,
                    broadcast_state: broadcast_state_sender.subscribe(),
                    communication_protocol,
                };
                if self.active_socket_sender.send(active_socket).await.is_err() {
                    warn!("Failed to send active socket through channel");
                }

                let _ = self.l2cap_servers.insert(
                    server_id,
                    L2capServerInfo {
                        l2cap_server,
                        incoming_connection_monitoring_task,
                        psm,
                        broadcast_state_sender,
                    },
                );
            }
        }

        let ids_to_remove = self
            .l2cap_servers
            .keys()
            .filter(|k| !server_ids.contains_key(k))
            .copied()
            .collect::<Vec<_>>();
        for server_id in ids_to_remove {
            if let Some(server_info) = self.l2cap_servers.remove(&server_id) {
                server_info.l2cap_server.stop();
                server_info.incoming_connection_monitoring_task.abort();
                if server_info.broadcast_state_sender.send(false).is_err() {
                    warn!("Failed to send broadcast state through channel");
                }
            }
        }
        let mut result = HashMap::new();
        for (id, server_info) in self.l2cap_servers.iter() {
            let _ = result.insert(*id, server_info.psm);
        }
        result
    }
}

/// Manages the lifecycle and incoming connections for TCP servers.
///
/// This struct is responsible for starting and stopping TCP listeners, and for monitoring
/// incoming TCP connections, forwarding them as `PhysicalSocket` instances.
#[derive(Debug)]
pub(super) struct TcpServerState {
    active_listeners: HashMap<ConnectionServerId, TcpServerInfo>,
    incoming_active_socket_sender: mpsc::Sender<BroadcastingActiveSockets>,
}

#[derive(Debug)]
struct TcpServerInfo {
    port: u16,
    broadcast_state_sender: watch::Sender<bool>,
}

impl TcpServerState {
    pub(super) fn new(
        incoming_active_socket_sender: mpsc::Sender<BroadcastingActiveSockets>,
    ) -> Self {
        Self { active_listeners: HashMap::new(), incoming_active_socket_sender }
    }

    pub(super) async fn update(
        &mut self,
        mut server_ids: HashMap<ConnectionServerId, CommunicationProtocol>,
    ) -> Result<HashMap<ConnectionServerId, ConnectionServerInfo>, MediumError> {
        let mut active_listeners = mem::take(&mut self.active_listeners);
        for (id, server_info) in active_listeners.drain() {
            if server_ids.remove(&id).is_some() {
                // Still active and insert it back.
                let _ = self.active_listeners.insert(id, server_info);
            } else {
                let _ = server_info.broadcast_state_sender.send(false);
            }
        }

        let mut errors = false;
        // Start new servers
        for (server_id, communication_protocol) in server_ids {
            let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
            match get_network_io().bind_tcp_listener(addr).await {
                Ok(listener) => match listener.local_addr() {
                    Ok(addr) => {
                        let port = addr.port();
                        let (broadcast_state_sender, broadcast_state) = watch::channel(true);
                        if self
                            .incoming_active_socket_sender
                            .send(BroadcastingActiveSockets {
                                server_socket: ServerSocket::Tcp(listener),
                                medium: ConnectionMedium::WifiLan,
                                broadcast_state,
                                communication_protocol,
                            })
                            .await
                            .is_err()
                        {
                            warn!("Failed to send active TCP server socket through channel");
                        }
                        let server_info = TcpServerInfo { port, broadcast_state_sender };
                        let _ = self.active_listeners.insert(server_id, server_info);
                    }
                    Err(e) => {
                        error!("Failed to get local addr for TCP server {}: {}", server_id.0, e);
                        errors = true;
                    }
                },
                Err(e) => {
                    error!("Failed to bind TCP listener for server {}: {}", server_id.0, e);
                    errors = true;
                }
            }
        }

        if errors && self.active_listeners.is_empty() {
            Err(MediumError::ServerStartFailure(ConnectionServerType::Tcp))
        } else {
            Ok(self
                .active_listeners
                .iter()
                .map(|(id, info)| (*id, ConnectionServerInfo::Tcp { server_port: info.port }))
                .collect())
        }
    }
}

/// Manages the lifecycle and incoming connections for UDP servers.
///
/// This struct handles the binding of UDP sockets, monitoring for incoming packets,
/// and creating `PhysicalSocket` instances for each new peer.
#[derive(Debug)]
pub(super) struct UdpServerState {
    active_sockets: HashMap<ConnectionServerId, UdpServerInfo>,
    incoming_active_socket_sender: mpsc::Sender<BroadcastingActiveSockets>,
}

#[derive(Debug)]
struct UdpServerInfo {
    port: u16,
    broadcast_state_sender: watch::Sender<bool>,
}

impl UdpServerState {
    /// Creates a new `UdpServerState`.
    pub(super) fn new(
        incoming_active_socket_sender: mpsc::Sender<BroadcastingActiveSockets>,
    ) -> Self {
        Self { active_sockets: HashMap::new(), incoming_active_socket_sender }
    }

    /// Starts new UDP servers for the given `server_ids` and stops any that are no longer in the set.
    ///
    /// Returns a map of `ConnectionServerId` to `ConnectionServerInfo` for each successfully
    /// started server.
    pub(super) async fn update(
        &mut self,
        mut server_ids: HashMap<ConnectionServerId, CommunicationProtocol>,
    ) -> Result<HashMap<ConnectionServerId, ConnectionServerInfo>, MediumError> {
        let mut active_sockets = mem::take(&mut self.active_sockets);
        for (id, server_info) in active_sockets.drain() {
            if server_ids.remove(&id).is_some() {
                // Still active and insert it back.
                let _ = self.active_sockets.insert(id, server_info);
            } else {
                info!("Stop UDP server at port {}", server_info.port);
                let _ = server_info.broadcast_state_sender.send(false);
            }
        }

        let mut errors = false;
        // Start new servers
        for (server_id, communication_protocol) in server_ids {
            let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
            match get_network_io().bind_udp_socket(addr).await {
                Ok(socket) => match socket.local_addr() {
                    Ok(addr) => {
                        let port = addr.port();
                        info!("UDP server is opened at port {port}",);
                        let (broadcast_state_sender, broadcast_state) = watch::channel(true);
                        let server_info = UdpServerInfo { port, broadcast_state_sender };
                        let _ = self
                            .incoming_active_socket_sender
                            .send(BroadcastingActiveSockets {
                                server_socket: ServerSocket::Udp(socket),
                                medium: ConnectionMedium::WifiLan,
                                broadcast_state,
                                communication_protocol,
                            })
                            .await;
                        let _ = self.active_sockets.insert(server_id, server_info);
                    }
                    Err(e) => {
                        error!("Failed to get local addr for UDP server {}: {e}", server_id.0);
                        errors = true;
                    }
                },
                Err(e) => {
                    error!("Failed to bind UDP socket for server {}: {e}", server_id.0);
                    errors = true;
                }
            }
        }

        let results: HashMap<_, _> = self
            .active_sockets
            .iter()
            .map(|(server_id, server_info)| {
                (*server_id, ConnectionServerInfo::Udp { server_port: server_info.port })
            })
            .collect();
        if errors && results.is_empty() {
            Err(MediumError::ServerStartFailure(ConnectionServerType::Udp))
        } else {
            Ok(results)
        }
    }
}
