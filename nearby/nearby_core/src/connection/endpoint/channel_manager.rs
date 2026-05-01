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

//! This module defines `EndpointChannelManagerImpl`, an implementation of
//! `EndpointChannelManager` that manages multiplexed connections to remote devices.
//!
//! # Overview
//!
//! `EndpointChannelManagerImpl` is responsible for coordinating communication with multiple
//! remote devices. It abstracts the underlying physical or logical connection into a
//! `DeviceConnection`, allowing multiple higher-level `DiscoveryProtocol`s to share the
//! same link.
//!
//! # Multiplexing
//!
//! A key feature of this implementation is its ability to multiplex multiple virtual channels
//! (endpoints) over a single `DeviceConnection`. This is particularly useful when multiple
//! components or services need to communicate with the same device simultaneously using different
//! protocols.
//!
//! # Lifecycle Management
//!
//! The manager tracks the lifecycle of each `DeviceConnection`. It handles:
//! - **Outgoing Connections:** Initiating connections to devices upon request.
//! - **Incoming Connections:** Accepting and managing connections initiated by remote devices.
//! - **Monitoring:** Spawning asynchronous tasks to monitor channel closures, incoming virtual
//!   connection requests, and the overall active state of the device link.
//! - **Cleanup:** Automatically removing device states when the underlying connection becomes inactive.

use crate::connection::endpoint::adhoc_network::AdhocNetworkManager;
use crate::connection::endpoint::connection_info_monitor::ConnectionInfoMonitor;
use crate::connection::endpoint::device_connection::device_connection_impl::DeviceConnectionImpl;
use crate::connection::endpoint::device_connection::incoming::device_link::IncomingDeviceLinkImpl;
use crate::connection::endpoint::device_connection::outgoing::device_link::OutgoingDeviceLinkImpl;
use crate::connection::endpoint::device_connection::{DeviceConnection, DeviceConnectionState};
use crate::connection::endpoint::protocol::up::protocol::UpCommunicationProtocolImpl;
use crate::connection::endpoint::protocol::{
    CommunicationProtocolImpl, IncomingConnectionReceiver, ProtocolAuthenticationResult, Server,
    ServerActiveState, ServiceConnection,
};
use crate::connection::endpoint::{ChannelCloseSource, ConnectionResult};
use crate::connection::endpoint::{
    ConnectionStatusChange, ConnectionStatusNotifier, EndpointChannelManager, EndpointRequest,
    IncomingChannelInfo, InitialChannelResult,
};
use crate::connection::{CommunicationProtocol, ConnectionError};
use crate::discovery::DeviceUniqueId;
use crate::medium::{ConnectionInfo, ConnectionMedium, MediumManager};
use crate::{AlreadySubscribed, ConnectionConstraints, ConnectionFailureCause, DiscoveryProtocol};
use async_trait::async_trait;
use crypto_provider::CryptoProvider;
use identity_codec::api::Codec;
use log::{info, warn};
use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio::sync::{watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use unified_protocol_common::get_common_file_paths;

pub(super) type DefaultDeviceConnection =
    DeviceConnectionImpl<OutgoingDeviceLinkImpl, IncomingDeviceLinkImpl>;

#[allow(dead_code)]
pub(super) type DefaultEndpointChannelManager = EndpointChannelManagerImpl<
    DefaultDeviceConnection,
    CommunicationProtocolImplCreatorImpl<crypto_provider_default::CryptoProviderImpl>,
>;

/// Implementation of `EndpointChannelManager` using a generic `DeviceConnection`.
///
/// This implementation maintains a registry of active device connections, mapped by their
/// unique IDs. It ensures that only one `DeviceConnection` exists per device, and all
/// subsequent requests for that device are multiplexed over the existing link.
#[allow(unused)]
pub(crate) struct EndpointChannelManagerImpl<
    DC: DeviceConnection,
    PC: CommunicationProtocolImplCreator,
> {
    /// Tracks the active state for each connected device.
    managed_connections: Arc<AsyncMutex<HashMap<DeviceUniqueId, ManagedConnection<DC>>>>,
    inner: EndpointChannelManagerInner<PC>,
    /// Receiver for incoming virtual channels, taken by the client of this manager.
    incoming_channel_receiver: Option<mpsc::Receiver<IncomingChannelInfo>>,
    /// Handle for the task that monitors incoming physical device connections from broadcasting.
    incoming_service_monitoring_task: JoinHandle<()>,
    /// Handle for the task that monitors incoming physical device connections from Adhoc WiFi.
    incoming_service_from_adhoc_wifi_monitoring_task: JoinHandle<()>,
}

#[derive(Clone)]
struct EndpointChannelManagerInner<PC: CommunicationProtocolImplCreator> {
    /// Manager for physical communication mediums.
    medium_manager: Arc<dyn MediumManager>,
    /// Codec for encoding and decoding identity-related information.
    identity_codec: Arc<dyn Codec>,
    /// Sender for notifying the system about new incoming virtual channels.
    incoming_channel_sender: mpsc::Sender<IncomingChannelInfo>,
    /// Listener for changes in the set of registered discovery protocols.
    registered_discovery_protocol_listener: watch::Receiver<HashSet<DiscoveryProtocol>>,
    /// Monitors connection info changes.
    connection_info_monitor: Arc<ConnectionInfoMonitor>,
    /// Manages ad-hoc networks (e.g. WiFi Direct) for this connection.
    adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
    migration_lock: Arc<AsyncMutex<()>>,
    protocol_impls: Arc<Mutex<HashMap<CommunicationProtocol, Arc<dyn CommunicationProtocolImpl>>>>,
    phantom_data: PhantomData<PC>,
}

impl<PC: CommunicationProtocolImplCreator> EndpointChannelManagerInner<PC> {
    fn protocol_impl(
        &self,
        communication_protocol: CommunicationProtocol,
    ) -> Arc<dyn CommunicationProtocolImpl> {
        #[allow(clippy::expect_used)]
        let mut protocol_impls = self.protocol_impls.lock().expect("Protocol Mutex poisoned");
        protocol_impls
            .entry(communication_protocol)
            .or_insert_with(|| {
                Arc::from(PC::create(communication_protocol, self.identity_codec.clone()))
            })
            .clone()
    }
}

impl<DC: DeviceConnection, PC: CommunicationProtocolImplCreator> Drop
    for EndpointChannelManagerImpl<DC, PC>
{
    fn drop(&mut self) {
        self.incoming_service_monitoring_task.abort();
        self.incoming_service_from_adhoc_wifi_monitoring_task.abort();
    }
}

/// Represents the internal state and resources associated with a connection to a specific device.
///
/// When a connection is established, multiple asynchronous monitoring tasks are spawned to
/// manage its lifecycle. `DeviceState` holds these handles and the underlying connection object.
struct ManagedConnection<DC: DeviceConnection> {
    /// The underlying multiplexed connection to the device.
    device_connection: DC,
    /// A mapping from discovery protocols to senders that notify when a specific channel is closed.
    /// This allows the manager to route closure notifications from the `device_link` to the
    /// appropriate requester.
    outgoing_connection_status_senders:
        HashMap<DiscoveryProtocol, mpsc::Sender<ConnectionStatusChange>>,
    incoming_connection_status_senders:
        HashMap<DiscoveryProtocol, mpsc::Sender<ConnectionStatusChange>>,
    /// Task handle for monitoring when individual channels within the `device_link` are closed.
    channel_close_monitoring_task: JoinHandle<()>,
    /// Task handle for monitoring whether the overall `device_link` is still active.
    active_state_monitoring_task: JoinHandle<()>,
}

impl<DC: DeviceConnection> Drop for ManagedConnection<DC> {
    fn drop(&mut self) {
        self.channel_close_monitoring_task.abort();
        self.active_state_monitoring_task.abort();
    }
}

const CONNECTION_STATUS_CHANNEL_SIZE: usize = 64;

#[async_trait]
impl<DC: DeviceConnection, PC: CommunicationProtocolImplCreator> EndpointChannelManager
    for EndpointChannelManagerImpl<DC, PC>
{
    /// Creates or retrieves an outgoing connection to the specified device.
    ///
    /// If a connection to the device already exists, it adds a new endpoint to it.
    /// Otherwise, it creates a new `DeviceConnection`, sets up monitoring tasks,
    /// and then adds the endpoint.
    async fn create_outgoing_connection(
        &self,
        device_unique_id: DeviceUniqueId,
        request: EndpointRequest,
    ) -> ConnectionResult<(InitialChannelResult, ConnectionStatusNotifier)> {
        info!(
            "[NEARBY_FLOW] EndpointChannelManager: Creating outgoing connection for {device_unique_id:?}"
        );
        let mut managed_connections = self.managed_connections.lock().await;
        let discovery_protocol = request.discovery_protocol.clone();
        match managed_connections.get_mut(&device_unique_id) {
            Some(managed_connection) => {
                let channel_result =
                    managed_connection.device_connection.add_endpoint(request).await?;
                // Adapt oneshot to mpsc for compatibility
                let (tx, rx) = mpsc::channel(CONNECTION_STATUS_CHANNEL_SIZE);
                let _ = managed_connection
                    .outgoing_connection_status_senders
                    .insert(discovery_protocol, tx);
                Ok((channel_result, rx))
            }
            None => {
                let mut device_connection = DC::new(
                    self.inner.protocol_impl((&discovery_protocol).into()),
                    self.inner.medium_manager.clone(),
                    self.inner.connection_info_monitor.subscribe(&device_unique_id),
                    self.inner.adhoc_network_manager.clone(),
                    self.inner.migration_lock.clone(),
                );
                let channel_result = device_connection.add_endpoint(request).await?;
                // Adapt oneshot to mpsc for compatibility
                let (tx, rx) = mpsc::channel(CONNECTION_STATUS_CHANNEL_SIZE);
                let (channel_close_monitoring_task, active_state_monitoring_task) =
                    Self::setup_device_connection_tasks(
                        &device_unique_id,
                        &mut device_connection,
                        self.managed_connections.clone(),
                        self.inner.connection_info_monitor.clone(),
                    );
                let _ = managed_connections.insert(
                    device_unique_id,
                    ManagedConnection {
                        device_connection,
                        outgoing_connection_status_senders: HashMap::from([(
                            discovery_protocol,
                            tx,
                        )]),
                        incoming_connection_status_senders: Default::default(),
                        channel_close_monitoring_task,
                        active_state_monitoring_task,
                    },
                );
                Ok((channel_result, rx))
            }
        }
    }

    async fn update_connection_constraints(
        &self,
        device_unique_id: DeviceUniqueId,
        discovery_protocol: DiscoveryProtocol,
        connection_constraints: ConnectionConstraints,
        is_incoming_connection: bool,
    ) -> Result<(), ConnectionError> {
        let mut managed_connections = self.managed_connections.lock().await;
        managed_connections
            .get_mut(&device_unique_id)
            .ok_or(ConnectionError::DeviceNotConnectable)?
            .device_connection
            .update_connection_constraints(
                discovery_protocol,
                connection_constraints,
                is_incoming_connection,
            )
            .await
    }

    /// Takes the receiver for incoming virtual connections.
    ///
    /// This can only be called once, as it takes the receiver out of the manager.
    fn virtual_connections(
        &mut self,
    ) -> Result<mpsc::Receiver<IncomingChannelInfo>, AlreadySubscribed> {
        self.incoming_channel_receiver.take().ok_or(AlreadySubscribed {})
    }
}

impl<DC: DeviceConnection, PC: CommunicationProtocolImplCreator>
    EndpointChannelManagerImpl<DC, PC>
{
    /// Creates a new `EndpointChannelManagerImpl`.
    pub(super) fn new(
        medium_manager: Arc<dyn MediumManager>,
        identity_codec: Arc<dyn Codec>,
        connection_info_listener: watch::Receiver<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
        registered_discovery_protocol_listener: watch::Receiver<HashSet<DiscoveryProtocol>>,
    ) -> Self {
        let (incoming_channel_sender, incoming_channel_receiver) = mpsc::channel(64);
        let connection_info_monitor =
            Arc::new(ConnectionInfoMonitor::new(connection_info_listener));
        let managed_connections = Arc::new(AsyncMutex::new(HashMap::new()));
        let protocol_impl: Arc<dyn CommunicationProtocolImpl> =
            Arc::from(PC::create(CommunicationProtocol::Unified, identity_codec.clone()));
        let mut adhoc_network_manager =
            AdhocNetworkManager::new(medium_manager.clone(), protocol_impl.clone());
        #[allow(clippy::expect_used)]
        let adhoc_incoming_receiver = adhoc_network_manager
            .incoming_connection_receiver()
            .expect("First subscription, never fails.");

        let inner = EndpointChannelManagerInner {
            medium_manager,
            identity_codec,
            incoming_channel_sender,
            registered_discovery_protocol_listener,
            connection_info_monitor,
            adhoc_network_manager: Arc::new(AsyncMutex::new(adhoc_network_manager)),
            migration_lock: Arc::new(Default::default()),
            protocol_impls: Arc::new(Mutex::new(HashMap::from([(
                CommunicationProtocol::Unified,
                protocol_impl,
            )]))),
            phantom_data: Default::default(),
        };
        let incoming_service_monitoring_task = Self::monitor_incoming_services_from_broadcasting(
            managed_connections.clone(),
            inner.clone(),
        );
        let incoming_service_from_adhoc_wifi_monitoring_task =
            Self::monitor_incoming_services_from_adhoc_network(
                adhoc_incoming_receiver,
                managed_connections.clone(),
                inner.clone(),
            );
        Self {
            managed_connections,
            incoming_channel_receiver: Some(incoming_channel_receiver),
            incoming_service_monitoring_task,
            inner,
            incoming_service_from_adhoc_wifi_monitoring_task,
        }
    }

    fn monitor_incoming_services_from_adhoc_network(
        mut incoming_connections: mpsc::Receiver<(ConnectionMedium, IncomingConnectionReceiver)>,
        managed_connections: Arc<AsyncMutex<HashMap<DeviceUniqueId, ManagedConnection<DC>>>>,
        inner: EndpointChannelManagerInner<PC>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some((connection_medium, incoming_connection)) =
                incoming_connections.recv().await
            {
                let _task = Self::monitor_server_side_connection(
                    incoming_connection,
                    connection_medium,
                    managed_connections.clone(),
                    inner.clone(),
                );
            }
        })
    }

    /// Handles an incoming connection.
    fn monitor_incoming_services_from_broadcasting(
        managed_connections: Arc<AsyncMutex<HashMap<DeviceUniqueId, ManagedConnection<DC>>>>,
        inner: EndpointChannelManagerInner<PC>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            // SAFETY: first subscription, never fails.
            #[allow(clippy::expect_used)]
            let mut active_sockets =
                inner.medium_manager.active_server_sockets().expect("First subscription");
            // SAFETY: first subscription, never fails.
            #[allow(clippy::expect_used)]
            let mut broadcasting_networks =
                inner.medium_manager.broadcasting_networks().expect("First subscription");
            loop {
                tokio::select! {
                    Some(socket) = active_sockets.recv() => {
                        let protocol_impl = inner.protocol_impl(socket.communication_protocol);
                        let server = match protocol_impl.setup_server_through_socket(socket.server_socket).await {
                             Ok(s) => s,
                             Err(_) => continue,
                        };
                        info!("[NEARBY_FLOW] EndpointChannelManager: Spawning server task.");
                        Self::spawn_server_task(
                            socket.medium,
                            managed_connections.clone(),
                            server,
                            socket.broadcast_state,
                            inner.clone(),
                        );
                    }
                    Some(network) = broadcasting_networks.recv() => {
                        let protocol_impl = inner.protocol_impl(network.communication_protocol);
                        let connection_medium = network.network.network_info().medium();
                        let broadcast_state = network.broadcast_state;
                        let network = Arc::new(AsyncMutex::new(network.network));
                        let server = match protocol_impl.setup_server_by_network(network).await {
                             Ok(s) => s,
                             Err(_) => continue,
                        };
                        info!("[NEARBY_FLOW] EndpointChannelManager: Spawning server task.");
                        Self::spawn_server_task(
                            connection_medium,
                            managed_connections.clone(),
                            server,
                            broadcast_state,
                       inner.clone(),
                        );
                    }
                    else => break,
                }
            }
        })
    }
    fn spawn_server_task(
        connection_medium: ConnectionMedium,
        managed_connections: Arc<AsyncMutex<HashMap<DeviceUniqueId, ManagedConnection<DC>>>>,
        mut server: Box<dyn Server>,
        mut broadcast_state: watch::Receiver<bool>,
        inner: EndpointChannelManagerInner<PC>,
    ) {
        let mut server_active_state = server.active_state();
        // SAFETY: first subscription, never fails.
        #[allow(clippy::expect_used)]
        let incoming_connections =
            server.incoming_connections().expect("First subscription, never fails.");
        #[allow(clippy::let_underscore_future)]
        let _ = Self::monitor_server_side_connection(
            incoming_connections,
            connection_medium,
            managed_connections,
            inner,
        );
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            // First, wait until broadcast stopped.
            loop {
                if !*broadcast_state.borrow_and_update() {
                    break;
                }
                if broadcast_state.changed().await.is_err() {
                    break;
                }
            }
            // Then wait until server is inactive.
            loop {
                if *server_active_state.borrow_and_update() == ServerActiveState::Inactive {
                    break;
                }
                if server_active_state.changed().await.is_err() {
                    break;
                }
            }
            server.teardown().await;
        });
    }

    fn monitor_server_side_connection(
        mut incoming_connections: IncomingConnectionReceiver,
        connection_medium: ConnectionMedium,
        managed_connections: Arc<AsyncMutex<HashMap<DeviceUniqueId, ManagedConnection<DC>>>>,
        inner: EndpointChannelManagerInner<PC>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some((device_unique_id, service_conn, auth_result)) =
                incoming_connections.recv().await
            {
                Self::new_incoming(
                    device_unique_id,
                    connection_medium,
                    service_conn,
                    auth_result,
                    managed_connections.clone(),
                    inner.clone(),
                )
                .await;
            }
        })
    }

    fn is_service_supported(
        inner: &mut EndpointChannelManagerInner<PC>,
        discovery_protocol: &DiscoveryProtocol,
    ) -> bool {
        let supported_services = &*inner.registered_discovery_protocol_listener.borrow_and_update();
        supported_services.contains(discovery_protocol)
    }

    async fn new_incoming(
        device_unique_id: DeviceUniqueId,
        connection_medium: ConnectionMedium,
        service_conn: Box<dyn ServiceConnection>,
        auth_result: ProtocolAuthenticationResult,
        managed_connections: Arc<AsyncMutex<HashMap<DeviceUniqueId, ManagedConnection<DC>>>>,
        mut inner: EndpointChannelManagerInner<PC>,
    ) {
        let discovery_protocol = service_conn.discovery_protocol().clone();
        let mut managed_connections_locked = managed_connections.lock().await;
        if !Self::is_service_supported(&mut inner, &discovery_protocol) {
            if let Err(e) = service_conn
                .reject(ChannelCloseSource::Failure {
                    cause: ConnectionFailureCause::ProtocolFailure,
                })
                .await
            {
                warn!("Failed to notify peer about the rejection: {e}.");
            }
            return;
        }

        let managed_connection = managed_connections_locked.get_mut(&device_unique_id);
        let (endpoint_channel, connection_status_notifier) = if let Some(managed_connection) =
            managed_connection
        {
            if managed_connection
                .incoming_connection_status_senders
                .contains_key(&discovery_protocol)
                || managed_connection
                    .outgoing_connection_status_senders
                    .contains_key(&discovery_protocol)
            {
                info!("EndpointChannelManager: Ignoring reconnected incoming service_conn for {discovery_protocol:?}");
                return;
            }
            let endpoint_channel = managed_connection
                .device_connection
                .add_incoming_endpoint(connection_medium, service_conn, auth_result)
                .await;
            // Adapt oneshot to mpsc for compatibility
            let (tx, rx) = mpsc::channel(CONNECTION_STATUS_CHANNEL_SIZE);
            let _ = managed_connection
                .incoming_connection_status_senders
                .insert(discovery_protocol.clone(), tx);
            (endpoint_channel, rx)
        } else {
            let communication_protocol: CommunicationProtocol =
                service_conn.discovery_protocol().into();
            let protocol_impl = inner.protocol_impl(communication_protocol);
            let mut device_connection = DC::new(
                protocol_impl,
                inner.medium_manager.clone(),
                inner.connection_info_monitor.subscribe(&device_unique_id),
                inner.adhoc_network_manager.clone(),
                inner.migration_lock.clone(),
            );
            let endpoint_channel = device_connection
                .add_incoming_endpoint(connection_medium, service_conn, auth_result)
                .await;
            let (tx, rx) = mpsc::channel(CONNECTION_STATUS_CHANNEL_SIZE);
            let (channel_close_monitoring_task, active_state_monitoring_task) =
                Self::setup_device_connection_tasks(
                    &device_unique_id,
                    &mut device_connection,
                    managed_connections.clone(),
                    inner.connection_info_monitor.clone(),
                );

            let _ = managed_connections_locked.insert(
                device_unique_id.clone(),
                ManagedConnection {
                    device_connection,
                    outgoing_connection_status_senders: Default::default(),
                    incoming_connection_status_senders: HashMap::from([(
                        discovery_protocol.clone(),
                        tx,
                    )]),
                    channel_close_monitoring_task,
                    active_state_monitoring_task,
                },
            );
            (endpoint_channel, rx)
        };
        if inner
            .incoming_channel_sender
            .send(IncomingChannelInfo {
                device_unique_id,
                discovery_protocol: discovery_protocol.clone(),
                endpoint_channel,
                connection_status_notifier,
            })
            .await
            .is_err()
        {
            warn!("Failed to report incoming connection.");
        }
    }

    /// Sets up the monitoring tasks for a new device connection.
    fn setup_device_connection_tasks(
        device_unique_id: &DeviceUniqueId,
        device_connection: &mut DC,
        managed_connections: Arc<AsyncMutex<HashMap<DeviceUniqueId, ManagedConnection<DC>>>>,
        connection_info_monitor: Arc<ConnectionInfoMonitor>,
    ) -> (JoinHandle<()>, JoinHandle<()>) {
        // SAFETY: First-time subscription, never fails
        #[allow(clippy::expect_used)]
        let endpoint_status_receiver =
            device_connection.endpoint_status_receiver().expect("First subscription, never fails");
        let channel_close_monitoring_task = Self::monitor_endpoint_status(
            device_unique_id.clone(),
            endpoint_status_receiver,
            managed_connections.clone(),
        );

        let active_state_monitoring_task = Self::monitor_device_connection_lifecycle(
            device_unique_id.clone(),
            device_connection.outgoing_connection_state(),
            device_connection.incoming_connection_state(),
            managed_connections.clone(),
            connection_info_monitor,
        );
        (channel_close_monitoring_task, active_state_monitoring_task)
    }

    /// Spawns a task to monitor status changes on a device connection.
    fn monitor_endpoint_status(
        device_unique_id: DeviceUniqueId,
        mut endpoint_status_receiver: mpsc::Receiver<(DiscoveryProtocol, ConnectionStatusChange)>,
        managed_connections: Arc<AsyncMutex<HashMap<DeviceUniqueId, ManagedConnection<DC>>>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some((discovery_protocol, connection_status_change)) =
                endpoint_status_receiver.recv().await
            {
                let mut managed_connections = managed_connections.lock().await;
                if let Some(managed_connection) = managed_connections.get_mut(&device_unique_id) {
                    let mut sent = false;
                    if let Some(connection_status_sender) = managed_connection
                        .outgoing_connection_status_senders
                        .get(&discovery_protocol)
                    {
                        if connection_status_sender
                            .send(connection_status_change.clone())
                            .await
                            .is_err()
                        {
                            info!("Failed to notify connection manager a connection status change: {discovery_protocol:?}");
                        }
                        sent = true;
                    }
                    if let Some(connection_status_sender) = managed_connection
                        .incoming_connection_status_senders
                        .get(&discovery_protocol)
                    {
                        if connection_status_sender
                            .send(connection_status_change.clone())
                            .await
                            .is_err()
                        {
                            info!("Failed to notify connection manager a connection status change: {discovery_protocol:?}");
                        }
                        sent = true;
                    }
                    if !sent {
                        warn!("No connection status sender found for {discovery_protocol:?}");
                    }
                    match connection_status_change {
                        ConnectionStatusChange::Closed(_)
                        | ConnectionStatusChange::BandwidthUpgradeFailed { should_close: true } => {
                            let _ = managed_connection
                                .outgoing_connection_status_senders
                                .remove(&discovery_protocol);
                            let _ = managed_connection
                                .incoming_connection_status_senders
                                .remove(&discovery_protocol);
                        }
                        _ => {}
                    }
                }
            }
        })
    }

    /// Spawns a task to monitor if a device connection is inactive.
    fn monitor_device_connection_lifecycle(
        device_unique_id: DeviceUniqueId,
        mut connection_lifecycle_receiver: watch::Receiver<DeviceConnectionState>,
        mut incoming_connection_state: watch::Receiver<DeviceConnectionState>,
        managed_connections: Arc<AsyncMutex<HashMap<DeviceUniqueId, ManagedConnection<DC>>>>,
        connection_info_monitor: Arc<ConnectionInfoMonitor>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                if *connection_lifecycle_receiver.borrow_and_update()
                    == DeviceConnectionState::Inactive
                    && *incoming_connection_state.borrow_and_update()
                        == DeviceConnectionState::Inactive
                {
                    let _ = managed_connections.lock().await.remove(&device_unique_id);
                    connection_info_monitor.unsubscribe(&device_unique_id);
                    break;
                }
                tokio::select! {
                    _ = connection_lifecycle_receiver.changed() => {
                    }
                    _ = incoming_connection_state.changed() => {
                    }
                }
            }
        })
    }
}

/// Trait for creating communication protocol implementations.
pub trait CommunicationProtocolImplCreator: Send + Sync + Clone + 'static {
    /// Creates a new communication protocol instance.
    fn create(
        communication_protocol: CommunicationProtocol,
        identity_codec: Arc<dyn Codec>,
    ) -> Box<dyn CommunicationProtocolImpl>;
}

#[derive(Clone)]
pub struct CommunicationProtocolImplCreatorImpl<C: CryptoProvider> {
    phantom: std::marker::PhantomData<C>,
}

impl<C: CryptoProvider + Sync + 'static> CommunicationProtocolImplCreator
    for CommunicationProtocolImplCreatorImpl<C>
{
    fn create(
        communication_protocol: CommunicationProtocol,
        identity_codec: Arc<dyn Codec>,
    ) -> Box<dyn CommunicationProtocolImpl> {
        let common_file_paths = get_common_file_paths();

        let download_dir = common_file_paths.download_directory();
        let protocol_impl = match communication_protocol {
            CommunicationProtocol::Unified => {
                UpCommunicationProtocolImpl::<C>::new(identity_codec, download_dir.clone())
            }
        };
        Box::new(protocol_impl)
    }
}

impl<C: CryptoProvider> CommunicationProtocolImplCreatorImpl<C> {}
