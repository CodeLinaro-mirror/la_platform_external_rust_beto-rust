// Copyright 2026 Google LLC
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

#![allow(
    dead_code,
    unused_variables,
    clippy::type_complexity,
    clippy::single_match,
    clippy::unwrap_used
)]

use super::messages::{
    deserialize_up_packet, serialize_session_migration_response, PinComparisonEvent,
    UpControlEvent, UP_DATA_PATH, UP_REGISTER_PATH,
};
use super::multiplexing_packet_io::MultiplexingPacketIO;
use super::receiver::UpReceiverManager;
use super::service_connection::UpServiceConnection;
use super::signaling_channel::UpSignalingChannel;
use super::utils;
use crate::connection::endpoint::protocol::{
    BwmNegotiationEvent, ClientConnectionMethod, CommunicationProtocolImpl, DeviceLinkStatus,
    IncomingConnectionReceiver, IncomingTransferEvent, ProtocolAuthenticationResult,
    ProtocolImplError, Server, ServerActiveState, ServerInfo, ServiceConnection, SignalingChannel,
};
use crate::connection::endpoint::UnconfirmedRelationship;
use crate::connection::CommunicationProtocol;
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::medium::{Network, ServerSocket};
use crate::{AlreadySubscribed, DiscoveryProtocol};
use async_trait::async_trait;
use common::data_elements::ServiceId;
use crypto_provider::CryptoProvider;
use http3::v1::{new_server_with_packet_io, Http3Client, Http3Server};
use http3::{Headers, Http3ConnectionEvent, HttpResponse, Method, PeerInfo};
use identity_codec::api::Codec;
use identity_manager::types::{BroadcastSessionId, BROADCAST_SESSION_ID_SIZE};
use log::{info, warn};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::sync::{broadcast, mpsc, watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;

use unified_protocol_common::get_network_io;

struct SessionContext {
    /// Maps ServiceId to the sender that routes incoming data to the user's ServiceConnection.
    /// This allows us to persist the user-facing channel across different physical connections.
    service_senders: HashMap<ServiceId, mpsc::Sender<IncomingTransferEvent>>,
    /// The control sender for the CURRENT physical connection.
    /// Events from the wire are sent here.
    control_sender: mpsc::Sender<BwmNegotiationEvent>,
    /// The shared control channel held by the user.
    /// We swap its internal implementation on reconnection.
    control_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    /// The ID of the currently active physical connection for this session.
    current_connection_id: Vec<u8>,
}

/// Registry that maps a logical device (DeviceUniqueId) to its active session context.
/// This enables "Session Re-binding": when a client reconnects (new physical link),
/// we can look up its existing session and attach the new link to it, preserving
/// the application-layer state.
type SharedSessionRegistry = Arc<AsyncMutex<HashMap<DeviceUniqueId, SessionContext>>>;

/// A wrapper around an HTTP/3 client that also manages response senders for pending requests.
pub(crate) struct HttpClientArc {
    /// The underlying HTTP/3 client.
    pub client: Arc<dyn Http3Client>,
    /// A map of stream IDs to response senders. Used to route responses back to the awaiting callers.
    pub response_senders: HashMap<u64, mpsc::Sender<HttpResponse>>,
    /// A map of stream IDs to buffered responses. Used when response arrives before request returns.
    pub buffered_responses: HashMap<u64, HttpResponse>,
    /// Handle to the background task monitoring the client.
    pub monitor_handle: Option<JoinHandle<()>>,
}

/// A shared, thread-safe reference to `HttpClientArc`.
pub(crate) type SharedHttpClient = Arc<AsyncMutex<HttpClientArc>>;

#[derive(Clone)]
struct PinInfo {
    tls_binder: Vec<u8>,
    pin_event_rx: Arc<AsyncMutex<mpsc::Receiver<PinComparisonEvent>>>,
}

/// The Unified Protocol (UP) communication protocol implementation.
/// Handles connection setup, handshake, and data transfer over HTTP/3.
pub(crate) struct UpCommunicationProtocolImpl<C: CryptoProvider> {
    #[allow(unused)]
    identity_codec: Arc<dyn Codec>,
    received_files_base_path: PathBuf,
    active_connections: Arc<
        AsyncMutex<
            HashMap<
                SocketAddr,
                (SharedHttpClient, Arc<AsyncMutex<Box<dyn SignalingChannel>>>, usize, PinInfo),
            >,
        >,
    >,
    session_registry: SharedSessionRegistry,
    phantom: std::marker::PhantomData<C>,
}

impl<C: CryptoProvider> UpCommunicationProtocolImpl<C> {
    pub fn new(identity_codec: Arc<dyn Codec>, received_files_base_path: PathBuf) -> Self {
        info!(
            "UpCommunicationProtocolImpl::new called with received_files_base_path: {received_files_base_path:?}"
        );
        Self {
            identity_codec,
            received_files_base_path,
            active_connections: Arc::new(AsyncMutex::new(HashMap::new())),
            session_registry: Arc::new(AsyncMutex::new(HashMap::new())),
            phantom: std::marker::PhantomData,
        }
    }

    /// Waits for the HTTP/3 connection to be established and sets up the control channel.
    /// Spawns a background task to handle incoming control messages and responses.
    async fn wait_for_connection_and_setup_control_channel(
        mut client: Box<dyn Http3Client>,
        broadcast_session_id: BroadcastSessionId,
    ) -> Result<
        (SharedHttpClient, Arc<AsyncMutex<Box<dyn SignalingChannel>>>, PinInfo),
        ProtocolImplError,
    > {
        info!("UpCommunicationProtocolImpl::wait_for_connection_and_setup_control_channel called");
        let tls_binder = utils::wait_for_connection(&mut client).await?;

        let client: Arc<dyn Http3Client> = Arc::from(client);
        let shared_client = Arc::new(AsyncMutex::new(HttpClientArc {
            client: client.clone(),
            response_senders: HashMap::new(),
            buffered_responses: HashMap::new(),
            monitor_handle: None,
        }));
        let (control_tx, mut control_rx) = mpsc::channel(100);
        let (bwm_tx, bwm_rx) = mpsc::channel(100);
        let (pin_event_tx, pin_event_rx) = mpsc::channel(10);
        let bwm_tx_clone = bwm_tx.clone();

        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            while let Some(event) = control_rx.recv().await {
                match event {
                    UpControlEvent::BwmNegotiationEvent(bwm_event) => {
                        if bwm_tx_clone.send(bwm_event).await.is_err() {
                            break;
                        }
                    }
                    UpControlEvent::PinComparisonEvent(pin_event) => {
                        if pin_event_tx.send(pin_event).await.is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        });

        let (status_tx, status_rx) = watch::channel(DeviceLinkStatus::Connected);

        let inner_control_channel: Box<dyn SignalingChannel> =
            Box::new(UpSignalingChannel::Client {
                client: shared_client.clone(),
                event_rx: std::sync::Mutex::new(Some(bwm_rx)),
                event_tx: bwm_tx,
                broadcast_session_id: Some(broadcast_session_id),
                status_tx: status_tx.clone(),
                status_rx,
            });
        let control_channel = Arc::new(AsyncMutex::new(inner_control_channel));

        // Background task to handle events from the HTTP/3 client.
        // It dispatches control messages to the `UpSignalingChannel` via `control_tx`
        // and responses to the appropriate senders via `response_senders`.
        let monitor_handle =
            utils::spawn_client_monitor(client, shared_client.clone(), control_tx, status_tx);

        {
            let mut lock = shared_client.lock().await;
            lock.monitor_handle = Some(monitor_handle);
        }

        Ok((
            shared_client,
            control_channel,
            PinInfo { tls_binder, pin_event_rx: Arc::new(AsyncMutex::new(pin_event_rx)) },
        ))
    }
}

#[async_trait]
impl<C: CryptoProvider + Sync + 'static> CommunicationProtocolImpl
    for UpCommunicationProtocolImpl<C>
{
    fn communication_protocol(&self) -> CommunicationProtocol {
        CommunicationProtocol::Unified
    }

    // For incoming socket, setup Server (with http3 server inside) to accept incoming connections.
    async fn setup_server_through_socket(
        &self,
        server_socket: ServerSocket,
    ) -> Result<Box<dyn Server>, ProtocolImplError> {
        info!("UpCommunicationProtocolImpl::setup_server_through_socket called");
        let (sender, receiver, local_addr): (
            Box<dyn http3::PacketSender>,
            Box<dyn http3::PacketReceiver>,
            SocketAddr,
        ) = match server_socket {
            ServerSocket::Udp(socket) => {
                let local_addr =
                    socket.local_addr().map_err(|e| ProtocolImplError::IoError(e.to_string()))?;
                let socket = Arc::new(socket);
                (Box::new(socket.clone()), Box::new(socket), local_addr)
            }
            ServerSocket::Custom(rx) => {
                let multiplexer = MultiplexingPacketIO::new(rx);
                let local_addr =
                    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::new(0, 0, 0, 0)), 0);
                (Box::new(multiplexer.clone()), Box::new(multiplexer), local_addr)
            }
            _ => {
                return Err(ProtocolImplError::IoError(
                    "Only UDP and Custom sockets supported".to_string(),
                ))
            }
        };

        let server = new_server_with_packet_io(
            sender,
            receiver,
            local_addr,
            http3::AuthMode::Unauthenticated,
        )
        .map_err(|e| ProtocolImplError::Http3Error(e.to_string()))?;
        let server = Arc::from(server);

        Ok(Box::new(UpServerImpl::<C>::new(
            server,
            local_addr,
            self.received_files_base_path.clone(),
            self.session_registry.clone(),
        )))
    }

    async fn setup_server_by_network(
        &self,
        network: Arc<AsyncMutex<Box<dyn Network>>>,
    ) -> Result<Box<dyn Server>, ProtocolImplError> {
        info!("UpCommunicationProtocolImpl::setup_server_by_network called");
        let network_info = network.lock().await.network_info();
        let ip_addr = network_info.ip_address;

        // Bind to port 0 (OS assigns random port) on the network interface IP.
        let socket_addr = SocketAddr::new(ip_addr, 0);
        let socket = get_network_io()
            .bind_udp_socket(socket_addr)
            .await
            .map_err(|e| ProtocolImplError::IoError(e.to_string()))?;

        self.setup_server_through_socket(ServerSocket::Udp(socket)).await
    }

    async fn connect(
        &self,
        discovery_protocol: DiscoveryProtocol,
        client_connection_method: ClientConnectionMethod,
        handshake_data: Option<Vec<u8>>,
        _identity_handle: Option<IdentityHandle>,
    ) -> Result<(Box<dyn ServiceConnection>, ProtocolAuthenticationResult), ProtocolImplError> {
        info!(
            "[NEARBY_FLOW] UpCommunicationProtocolImpl: Connecting... discovery_protocol: {discovery_protocol:?}"
        );
        let DiscoveryProtocol::Presence { service_id } = &discovery_protocol;

        // Generate broadcast session ID for this connection if it's a new one.
        let broadcast_session_id = self.identity_codec.local_broadcast_session_id();

        let (client, control_channel, pin_info) = match client_connection_method.clone() {
            ClientConnectionMethod::ServerInfo(ServerInfo::Udp {
                server_socket_addr,
                local_ip_addr,
            }) => {
                let mut pool = self.active_connections.lock().await;
                if let Some((client, control_channel, ref_count, pin_info)) =
                    pool.get_mut(&server_socket_addr)
                {
                    *ref_count += 1;
                    (client.clone(), control_channel.clone(), pin_info.clone())
                } else {
                    let client = utils::create_http3_client(ClientConnectionMethod::ServerInfo(
                        ServerInfo::Udp { server_socket_addr, local_ip_addr },
                    ))
                    .await?;
                    let (client, control_channel, pin_info) =
                        Self::wait_for_connection_and_setup_control_channel(
                            client,
                            broadcast_session_id,
                        )
                        .await?;
                    let _ = pool.insert(
                        server_socket_addr,
                        (client.clone(), control_channel.clone(), 1, pin_info.clone()),
                    );
                    (client, control_channel, pin_info)
                }
            }
            ClientConnectionMethod::Socket { reader, writer } => {
                let client =
                    utils::create_http3_client(ClientConnectionMethod::Socket { reader, writer })
                        .await?;
                let (client, control_channel, pin_info) =
                    Self::wait_for_connection_and_setup_control_channel(
                        client,
                        broadcast_session_id,
                    )
                    .await?;
                // We don't pool socket-based connections as they are unique.
                (client, control_channel, pin_info)
            }
            _ => {
                return Err(ProtocolImplError::IoError(
                    "Unsupported connection method".to_string(),
                ));
            }
        };

        // TODO: Send handshake data passed from upper layer.

        // TODO: doing PIN generation only once per physical connection (e.g. during connection establishment).
        let pin_code = utils::client_side_pin_code_generation::<C>(
            &client,
            pin_info.pin_event_rx.clone(),
            pin_info.tls_binder.clone(),
        )
        .await?;

        // Register service id by sending UniqueDeviceID. broadcast_session_id is used as UniqueDeviceID for demo.
        // TODO: Get real session id.
        utils::send_register_request(
            client.clone(),
            service_id,
            broadcast_session_id.as_bytes().into(),
        )
        .await?;

        let (outgoing_transfer_sender, _) = broadcast::channel(100);

        let pool = self.active_connections.clone();
        let server_socket_addr_opt = match client_connection_method {
            ClientConnectionMethod::ServerInfo(ServerInfo::Udp { server_socket_addr, .. }) => {
                Some(server_socket_addr)
            }
            _ => None,
        };
        let client_clone_for_cb = client.clone();
        let disconnect_cb: Box<dyn FnOnce() + Send + Sync> = Box::new(move || {
            drop(tokio::spawn(async move {
                if let Some(addr) = server_socket_addr_opt {
                    let mut pool = pool.lock().await;
                    if let Some((_, _, ref_count, _)) = pool.get_mut(&addr) {
                        *ref_count -= 1;
                        if *ref_count == 0 {
                            let _ = pool.remove(&addr);
                            let lock = client_clone_for_cb.lock().await;
                            let _ = lock.client.close(None).await;
                        }
                    }
                } else {
                    let lock = client_clone_for_cb.lock().await;
                    let _ = lock.client.close(None).await;
                }
            }));
        });

        // Setup ServiceConnection
        let service_id_clone = *service_id;
        let service_connection = UpServiceConnection::new_client(
            client.clone(),
            control_channel,
            outgoing_transfer_sender,
            discovery_protocol,
            service_id_clone,
            disconnect_cb,
        );

        // Assume success/Unconfirmed for now.
        let auth_result = ProtocolAuthenticationResult::Unconfirmed {
            device_info: None,                             // TODO: Parse from response
            relationship: UnconfirmedRelationship::Public, // TODO
            pin_code,
            handshake_data: None, // TODO: Handshake data not supported in this version
        };
        Ok((Box::new(service_connection), auth_result))
    }
}

struct UpServerImpl<C: CryptoProvider> {
    new_connections_receiver: Option<
        mpsc::Receiver<(DeviceUniqueId, Box<dyn ServiceConnection>, ProtocolAuthenticationResult)>,
    >,
    dispatch_handle: Option<JoinHandle<()>>,
    shutdown_tx: mpsc::Sender<()>,
    active_state_sender: watch::Sender<ServerActiveState>,
    active_state_receiver: watch::Receiver<ServerActiveState>,
    local_addr: SocketAddr,
    session_registry: SharedSessionRegistry,
    phantom: std::marker::PhantomData<C>,
}

impl<C: CryptoProvider> UpServerImpl<C> {
    /// Creates a new `UpServerImpl` instance.
    ///
    /// # Arguments
    /// * `server` - An `Arc`-wrapped `Http3Server` instance. Using `Arc` allows the server to be shared
    ///   with signaling channels for sending control messages.
    /// * `received_files_base_path` - Path where received files will be stored.
    fn new(
        server: Arc<dyn Http3Server>,
        local_addr: SocketAddr,
        received_files_base_path: PathBuf,
        session_registry: SharedSessionRegistry,
    ) -> Self {
        info!(
            "UpServerImpl::new called with local_addr: {local_addr:?}, received_files_base_path: {received_files_base_path:?}"
        );
        let (new_connections_sender, new_connections_receiver) = mpsc::channel(1);
        let shared_state: Arc<ServerSharedState> = Arc::new(AsyncMutex::new(HashMap::new()));
        let (shutdown_tx, mut shutdown_rx) = mpsc::channel(1);
        let (active_state_sender, active_state_receiver) =
            watch::channel(ServerActiveState::Inactive);

        let receiver_manager = UpReceiverManager::new(received_files_base_path);

        let active_state_sender_clone = active_state_sender.clone();

        // Channel for collecting responses from concurrent request handlers.
        // This ensures that all `server.send_response` calls are serialized on the main dispatch loop,
        // avoiding potential thread-safety issues if `Http3Server` is not Sync, and keeping the
        // `server` instance ownership clear.
        let (response_tx, mut response_rx) = mpsc::channel(100);

        let server_clone = server.clone();
        let session_registry_clone = session_registry.clone();
        let dispatch_handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => {
                        info!("UpServer dispatch loop shutting down");
                        let mut state = shared_state.lock().await;
                        for (connection_id, context) in state.drain() {
                            let _ = context.status_tx.send(DeviceLinkStatus::Disconnected);
                            if let Some(device_unique_id) = context.device_unique_id {
                                let mut session_registry = session_registry_clone.lock().await;
                                if let std::collections::hash_map::Entry::Occupied(e) = session_registry.entry(device_unique_id) {
                                    if e.get().current_connection_id == connection_id {
                                        let _ = e.remove();
                                    }
                                }
                            }
                        }
                        if state.is_empty() {
                            let _ = active_state_sender_clone.send(ServerActiveState::Inactive);
                        }
                        break;
                    }
                    Some((peer_info, stream_id, status)) = response_rx.recv() => {
                        let _ = server_clone
                            .send_response(
                                peer_info,
                                stream_id,
                                HttpResponse { status, headers: Headers::new(), body: None },
                            )
                            .await;
                    }
                    event = server_clone.event() => {
                        match event {
                            Some(event) => handle_server_event::<C>(
                                event,
                                shared_state.clone(),
                                new_connections_sender.clone(),
                                active_state_sender_clone.clone(),
                                receiver_manager.clone(),
                                response_tx.clone(),
                                server_clone.clone(),
                                session_registry_clone.clone(),
                            ).await,
                            None => {
                                info!("Http3Server event stream ended");
                                break;
                            }
                        }
                    }
                }
            }
            let _ = server_clone.close(None).await;
        });

        Self {
            new_connections_receiver: Some(new_connections_receiver),
            dispatch_handle: Some(dispatch_handle),
            shutdown_tx,
            active_state_sender,
            active_state_receiver,
            local_addr,
            session_registry,
            phantom: std::marker::PhantomData,
        }
    }
}

#[async_trait]
impl<C: CryptoProvider + Sync + 'static> Server for UpServerImpl<C> {
    fn incoming_connections(&mut self) -> Result<IncomingConnectionReceiver, AlreadySubscribed> {
        info!("UpServerImpl::incoming_connections called");
        self.new_connections_receiver.take().ok_or(AlreadySubscribed {})
    }

    async fn teardown(&mut self) {
        info!("UpServerImpl::teardown called");
        let _ = self.shutdown_tx.send(()).await;
        if let Some(handle) = self.dispatch_handle.take() {
            let _ = handle.await;
        }
        let _ = self.active_state_sender.send(ServerActiveState::Inactive);
    }

    fn active_state(&self) -> watch::Receiver<ServerActiveState> {
        self.active_state_receiver.clone()
    }

    fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }
}

struct ServiceContext {
    payload_sender: mpsc::Sender<IncomingTransferEvent>,
}

struct ConnectionContext {
    services: HashMap<ServiceId, ServiceContext>,
    control_sender: mpsc::Sender<BwmNegotiationEvent>,
    control_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    status_tx: watch::Sender<DeviceLinkStatus>,
    device_unique_id: Option<DeviceUniqueId>,
    tls_binder: Vec<u8>,
    pin_event_tx: mpsc::Sender<PinComparisonEvent>,
    pin_event_rx: Arc<AsyncMutex<mpsc::Receiver<PinComparisonEvent>>>,
    pin_code_tx: mpsc::Sender<String>,
    pin_code_rx: Arc<AsyncMutex<mpsc::Receiver<String>>>,
}

// Map from ConnectionID to ConnectionContext
type ServerSharedState = AsyncMutex<HashMap<Vec<u8>, ConnectionContext>>;

async fn create_and_notify_service_connection(
    device_unique_id: DeviceUniqueId,
    new_connections_sender: &mpsc::Sender<(
        DeviceUniqueId,
        Box<dyn ServiceConnection>,
        ProtocolAuthenticationResult,
    )>,
    service_connection: UpServiceConnection,
    handshake_data: Option<Vec<u8>>,
    pin_code: Option<String>,
) {
    info!("create_and_notify_service_connection called for device: {device_unique_id:?}");

    let auth_result = ProtocolAuthenticationResult::Unconfirmed {
        device_info: None, // TODO
        relationship: UnconfirmedRelationship::Public,
        pin_code: pin_code.unwrap_or_default(),
        handshake_data,
    };

    let _ = new_connections_sender
        .send((device_unique_id, Box::new(service_connection), auth_result))
        .await;
}

#[allow(clippy::too_many_arguments)]
async fn handle_server_event<C: CryptoProvider>(
    event: Http3ConnectionEvent,
    shared_state: Arc<ServerSharedState>,
    new_connections_sender: mpsc::Sender<(
        DeviceUniqueId,
        Box<dyn ServiceConnection>,
        ProtocolAuthenticationResult,
    )>,
    active_state_sender: watch::Sender<ServerActiveState>,
    receiver_manager: UpReceiverManager,
    response_tx: mpsc::Sender<(PeerInfo, u64, u16)>,
    server: Arc<dyn Http3Server>,
    session_registry: SharedSessionRegistry,
) {
    info!("UpServer: Handling event: {event:?}");
    match event {
        Http3ConnectionEvent::OnConnected { peer_info } => {
            let tls_keying_material = server
                .export_tls_keying_material(peer_info.clone(), 32, "DDP_PinBinder")
                .await
                .unwrap_or_default();

            // New connection
            let (control_tx, control_rx) = mpsc::channel(100);
            let (status_tx, status_rx) = watch::channel(DeviceLinkStatus::Connected);

            let inner_control_channel: Box<dyn SignalingChannel> =
                Box::new(UpSignalingChannel::Server {
                    server,
                    peer_info: peer_info.clone(),
                    event_rx: std::sync::Mutex::new(Some(control_rx)),
                    status_rx,
                });
            let control_channel = Arc::new(AsyncMutex::new(inner_control_channel));

            let (pin_event_tx, pin_event_rx) = mpsc::channel(100);
            let (pin_code_tx, pin_code_rx) = mpsc::channel(100);

            // We just set up the connection context.
            {
                let mut state = shared_state.lock().await;
                // No services yet. Service Connection will be created when receiving the registration from client with ServiceId.
                let services = HashMap::new();

                let _ = state.insert(
                    peer_info.connection_id.clone(),
                    ConnectionContext {
                        services,
                        control_sender: control_tx,
                        control_channel: control_channel.clone(),
                        status_tx,
                        device_unique_id: None,
                        tls_binder: tls_keying_material,
                        pin_event_tx,
                        pin_event_rx: Arc::new(AsyncMutex::new(pin_event_rx)),
                        pin_code_tx,
                        pin_code_rx: Arc::new(AsyncMutex::new(pin_code_rx)),
                    },
                );
                if !state.is_empty() {
                    let _ = active_state_sender.send(ServerActiveState::Active);
                }
            }
        }
        Http3ConnectionEvent::OnControlMessageReceived { peer_info, message } => {
            // Handle incoming control messages (e.g., bandwidth upgrade requests/responses).
            let senders = {
                let state = shared_state.lock().await;
                state
                    .get(&peer_info.connection_id)
                    .map(|c| (c.control_sender.clone(), c.pin_event_tx.clone()))
            };
            if let Some(event) = deserialize_up_packet(&message) {
                match event {
                    UpControlEvent::SessionMigrationRequest { device_id } => {
                        info!(
                            "Server: Received SessionMigrationRequest for device ID: {device_id:?}"
                        );
                        let mut success = false;
                        let device_unique_id = if device_id.len() == BROADCAST_SESSION_ID_SIZE {
                            let mut bytes = [0u8; BROADCAST_SESSION_ID_SIZE];
                            bytes.copy_from_slice(&device_id);
                            Some(DeviceUniqueId::Public(BroadcastSessionId::new(bytes)))
                        } else {
                            None
                        };

                        if let Some(device_unique_id) = device_unique_id {
                            let mut session_registry = session_registry.lock().await;
                            let mut shared_state = shared_state.lock().await;

                            if let Some(session_context) =
                                session_registry.get_mut(&device_unique_id)
                            {
                                if let Some(connection_context) =
                                    shared_state.get_mut(&peer_info.connection_id)
                                {
                                    connection_context.device_unique_id =
                                        Some(device_unique_id.clone());
                                    session_context.current_connection_id =
                                        peer_info.connection_id.clone();

                                    let session_control_channel =
                                        session_context.control_channel.clone();
                                    let new_control_channel =
                                        connection_context.control_channel.clone();

                                    connection_context.control_sender =
                                        session_context.control_sender.clone();
                                    connection_context.control_channel =
                                        session_context.control_channel.clone();

                                    // Migrate all services
                                    for (service_id, service_context) in
                                        session_context.service_senders.iter()
                                    {
                                        let _ = connection_context.services.insert(
                                            *service_id,
                                            ServiceContext {
                                                payload_sender: service_context.clone(),
                                            },
                                        );

                                        // Dummy service connection to notify listening applications
                                        let (_, rx) = mpsc::channel(1);
                                        let service_connection = UpServiceConnection::new_server(
                                            Some(rx),
                                            connection_context.control_channel.clone(),
                                            DiscoveryProtocol::Presence { service_id: *service_id },
                                            *service_id,
                                        );
                                        // Notification should happen asynchronously to avoid blocking the loop
                                        let device_unique_id_clone = device_unique_id.clone();
                                        let new_connections_sender = new_connections_sender.clone();
                                        drop(tokio::spawn(async move {
                                            // No pin comparison for the channel of bandwidth upgrade.
                                            create_and_notify_service_connection(
                                                device_unique_id_clone,
                                                &new_connections_sender,
                                                service_connection,
                                                None,
                                                None,
                                            )
                                            .await;
                                        }));
                                    }

                                    drop(session_registry);
                                    drop(shared_state);

                                    // Prevent a potential deadlock if a client erroneously or maliciously sends
                                    // a SessionMigrationRequest over its existing connection. If they are the same
                                    // underlying channel, attempting to acquire both locks would hang the task
                                    // since `tokio::sync::Mutex` is not re-entrant.
                                    if !Arc::ptr_eq(&session_control_channel, &new_control_channel)
                                    {
                                        let mut session_control_channel_lock =
                                            session_control_channel.lock().await;
                                        let mut new_control_channel_lock =
                                            new_control_channel.lock().await;

                                        std::mem::swap(
                                            &mut *session_control_channel_lock,
                                            &mut *new_control_channel_lock,
                                        );
                                    }
                                    success = true;
                                }
                            }
                        }

                        let msg = serialize_session_migration_response(success);
                        let _ = server.send_control_message(peer_info.clone(), &msg).await;
                    }
                    UpControlEvent::BwmNegotiationEvent(bwm_event) => {
                        if let Some((control_sender, _)) = &senders {
                            let _ = control_sender.send(bwm_event).await;
                        }
                    }
                    UpControlEvent::PinComparisonEvent(pin_event) => {
                        if let PinComparisonEvent::InitiatePinCompare {} = pin_event {
                            info!("handle_server_event got initiate pin compare request");
                            let (tls_binder, pin_event_rx, pin_code_tx) = {
                                let mut state = shared_state.lock().await;
                                if let Some(c) = state.get_mut(&peer_info.connection_id) {
                                    (
                                        c.tls_binder.clone(),
                                        c.pin_event_rx.clone(),
                                        c.pin_code_tx.clone(),
                                    )
                                } else {
                                    return;
                                }
                            };

                            let server_clone = server.clone();
                            let peer_info_clone = peer_info.clone();

                            drop(tokio::spawn(async move {
                                match utils::server_side_pin_code_generation::<C>(
                                    server_clone,
                                    peer_info_clone,
                                    pin_event_rx,
                                    tls_binder,
                                )
                                .await
                                {
                                    Ok(pin_code) => {
                                        let _ = pin_code_tx.send(pin_code).await;
                                    }
                                    Err(e) => {
                                        log::error!("Server PIN generation failed: {e}");
                                        // Send an empty string to fast fail instead of block on pin_code_tx for timeout.
                                        let _ = pin_code_tx.send("".to_string()).await;
                                    }
                                }
                            }));
                        } else {
                            // Send other pin comparison event to the channel
                            if let Some((_, pin_sender)) = &senders {
                                let _ = pin_sender.send(pin_event.clone()).await;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        Http3ConnectionEvent::OnRequestReceived {
            peer_info,
            stream_id,
            uri,
            method,
            headers,
            mut body_reader,
            ..
        } => {
            if method == Method::Post {
                if uri.starts_with(UP_REGISTER_PATH) {
                    // Service register message: /register/<ServiceId>
                    let service_id_str =
                        uri.trim_start_matches(UP_REGISTER_PATH).trim_start_matches('/');
                    let service_id_bytes = hex::decode(service_id_str).unwrap_or_default();
                    if let Ok(service_id) = ServiceId::from_bytes(&service_id_bytes) {
                        let session_registry = session_registry.clone();
                        let shared_state = shared_state.clone();
                        let new_connections_sender = new_connections_sender.clone();
                        let response_tx = response_tx.clone();
                        let peer_info = peer_info.clone();

                        drop(tokio::spawn(async move {
                            // Try to parse device ID from service register data
                            let mut register_data = Vec::new();
                            if let Some(reader) = body_reader.as_mut() {
                                let _ = reader.read_to_end(&mut register_data).await;
                            }

                            let device_unique_id =
                                if register_data.len() == BROADCAST_SESSION_ID_SIZE {
                                    let mut bytes = [0u8; BROADCAST_SESSION_ID_SIZE];
                                    bytes.copy_from_slice(&register_data);
                                    Some(DeviceUniqueId::Public(BroadcastSessionId::new(bytes)))
                                } else {
                                    warn!("Registration missing Device Unique ID");
                                    let _ = response_tx.send((peer_info, stream_id, 400)).await;
                                    return;
                                };

                            let device_unique_id = device_unique_id.unwrap();
                            let mut session_registry = session_registry.lock().await;
                            let mut shared_state = shared_state.lock().await;

                            info!(
                                "Server: Registration received. DeviceID: {:?}, ConnectionID: {:?}, ServiceID: {:?}",
                                device_unique_id,
                                peer_info.connection_id,
                                service_id
                            );

                            let service_connection = if let Some(session_context) =
                                session_registry.get_mut(&device_unique_id)
                            {
                                info!(
                                    "Server: Found existing session for device {device_unique_id:?}"
                                );
                                let Some(connection_context) =
                                    shared_state.get_mut(&peer_info.connection_id)
                                else {
                                    warn!(
                                        "Server: Connection context not found for ID {:?}",
                                        peer_info.connection_id
                                    );
                                    let _ = response_tx.send((peer_info, stream_id, 400)).await;
                                    return;
                                };

                                connection_context.device_unique_id =
                                    Some(device_unique_id.clone());
                                session_context.current_connection_id =
                                    peer_info.connection_id.clone();

                                info!("Server: Found connection context");

                                let std::collections::hash_map::Entry::Vacant(e) =
                                    session_context.service_senders.entry(service_id)
                                else {
                                    warn!("Server: Service already registered for existing session: {service_id:?}");
                                    let _ = response_tx.send((peer_info, stream_id, 400)).await;
                                    return;
                                };

                                info!("Server: New Service {service_id:?} on existing session");
                                // Case 1: New Service on Existing Session
                                // The client is already connected (e.g. for Presence) and is now starting a new service (e.g. Quick Share).

                                // 1. Create new data channel for this service
                                let (tx, rx) = mpsc::channel(100);

                                // 2. Add to current ConnectionContext
                                let _ = connection_context.services.insert(
                                    service_id,
                                    ServiceContext { payload_sender: tx.clone() },
                                );

                                // 3. Add to existing SessionContext (persisting it for future migrations)
                                let _ = e.insert(tx);

                                // 4. Create and return new ServiceConnection
                                UpServiceConnection::new_server(
                                    Some(rx),
                                    connection_context.control_channel.clone(), // Use the current (active) control channel
                                    DiscoveryProtocol::Presence { service_id },
                                    service_id,
                                )
                            } else {
                                info!("Server: New Session for device {device_unique_id:?}");
                                // Case 2: New Session
                                // First time this Device ID is seen. Create new SessionContext.
                                let Some(context) = shared_state.get_mut(&peer_info.connection_id)
                                else {
                                    warn!(
                                        "Server: Connection context not found for ID {:?}",
                                        peer_info.connection_id
                                    );
                                    let _ = response_tx.send((peer_info, stream_id, 400)).await;
                                    return;
                                };

                                context.device_unique_id = Some(device_unique_id.clone());

                                // New Service
                                let (tx, rx) = mpsc::channel(100);
                                let _ = context.services.insert(
                                    service_id,
                                    ServiceContext { payload_sender: tx.clone() },
                                );

                                // Register in SessionRegistry
                                let mut service_senders = HashMap::new();
                                let _ = service_senders.insert(service_id, tx);

                                // This is the first time we see this session.
                                // We want to store the control channel so we can update it later.
                                let _ = session_registry.insert(
                                    device_unique_id.clone(),
                                    SessionContext {
                                        service_senders,
                                        control_sender: context.control_sender.clone(),
                                        control_channel: context.control_channel.clone(),
                                        current_connection_id: peer_info.connection_id.clone(),
                                    },
                                );

                                // Create ServiceConnection
                                UpServiceConnection::new_server(
                                    Some(rx),
                                    context.control_channel.clone(),
                                    DiscoveryProtocol::Presence { service_id },
                                    service_id,
                                )
                            };

                            let pin_code_rx = shared_state
                                .get(&peer_info.connection_id)
                                .unwrap()
                                .pin_code_rx
                                .clone();
                            drop(session_registry);
                            drop(shared_state);

                            let mut rx_guard = pin_code_rx.lock().await;
                            let pin_code = if let Ok(Some(pin)) = tokio::time::timeout(
                                std::time::Duration::from_secs(10),
                                rx_guard.recv(),
                            )
                            .await
                            {
                                pin
                            } else {
                                log::warn!(
                                    "Server: Timeout or error waiting for pin_code generation"
                                );
                                let _ = response_tx.send((peer_info, stream_id, 400)).await;
                                return;
                            };
                            if pin_code.is_empty() {
                                // The pin code generation failed.
                                let _ = response_tx.send((peer_info, stream_id, 400)).await;
                                return;
                            }

                            create_and_notify_service_connection(
                                device_unique_id,
                                &new_connections_sender,
                                service_connection,
                                None, // TODO: support handshake
                                Some(pin_code),
                            )
                            .await;

                            // Assuming success if service_connection was created and notified
                            let _ = response_tx.send((peer_info, stream_id, 200)).await;
                        }));
                    } else {
                        warn!("Server: Invalid ServiceId format in register URI: {service_id_str}");
                        let _ = response_tx.send((peer_info, stream_id, 400)).await;
                    }
                } else if uri.starts_with(UP_DATA_PATH) {
                    // Data message: /data/<ServiceId>
                    info!("UpServer: Received data request for URI: {uri}");
                    let service_id_str =
                        uri.trim_start_matches(UP_DATA_PATH).trim_start_matches('/');
                    let service_id_bytes = hex::decode(service_id_str).unwrap_or_default();
                    if let Ok(service_id) = ServiceId::from_bytes(&service_id_bytes) {
                        let sender = {
                            let mut state = shared_state.lock().await;
                            if let Some(context) = state.get_mut(&peer_info.connection_id) {
                                context
                                    .services
                                    .get(&service_id)
                                    .map(|service_context| service_context.payload_sender.clone())
                            } else {
                                None
                            }
                        };

                        let receiver_manager = receiver_manager.clone();
                        let response_tx = response_tx.clone();
                        let peer_info = peer_info.clone();

                        // Spawn a task to handle the request body processing (e.g., file transfer).
                        // This allows `handle_request` to block (await) until the transfer is complete
                        // without stalling the main `server.event()` loop.
                        // The response is sent back to the main loop via `response_tx`.
                        drop(tokio::spawn(async move {
                            info!("UpServer: Task spawned for service_id: {service_id:?}");
                            let status = if let Some(sender) = sender {
                                info!("UpServer: Handling request with receiver manager for service_id: {service_id:?}");
                                receiver_manager.handle_request(&headers, body_reader, sender).await
                            } else {
                                warn!("Service context not found for data payload (Missing registration?) for service_id: {service_id:?}");
                                404
                            };
                            info!("UpServer: Request handling complete for service_id: {service_id:?}, status: {status}");

                            if let Err(e) = response_tx.send((peer_info, stream_id, status)).await {
                                warn!(
                                    "UpServer: Failed to send response back to dispatch loop: {e}"
                                );
                            }
                        }));
                    } else {
                        warn!("Invalid Service ID in URI: {uri}");
                        let _ = response_tx.send((peer_info, stream_id, 400)).await;
                    }
                } else {
                    info!("UpServer: Received unknown POST request for URI: {uri}");
                }
            } else {
                info!("UpServer: Received non-POST request: {method:?} for URI: {uri}");
            }
        }
        Http3ConnectionEvent::OnDisconnected { peer_info, .. } => {
            let mut state = shared_state.lock().await;
            if let Some(context) = state.remove(&peer_info.connection_id) {
                let _ = context.status_tx.send(DeviceLinkStatus::Disconnected);
                if let Some(device_unique_id) = context.device_unique_id {
                    let mut session_registry = session_registry.lock().await;
                    if let std::collections::hash_map::Entry::Occupied(e) =
                        session_registry.entry(device_unique_id)
                    {
                        if e.get().current_connection_id == peer_info.connection_id {
                            let _ = e.remove();
                        }
                    }
                }
            }
            if state.is_empty() {
                let _ = active_state_sender.send(ServerActiveState::Inactive);
            }
        }
        _ => {}
    }
}
