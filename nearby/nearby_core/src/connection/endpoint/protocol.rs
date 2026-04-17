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

pub mod up;

use crate::connection::{CommunicationProtocol, ConnectionError};
use crate::medium::{MediumCapability, MediumReader, MediumWriter, Network, ServerSocket};

use async_trait::async_trait;

use crate::connection::endpoint::{
    AuthenticatedRelationship, ChannelCloseSource, UnconfirmedRelationship,
};
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::{
    AlreadySubscribed, ConnectionConstraints, DeviceInfo, DiscoveryProtocol, IncomingPayloadType,
    IncomingTransferState, OutgoingTransferState, Payload, PayloadId,
};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::{broadcast, mpsc, oneshot, watch, Mutex as AsyncMutex};

pub(super) type IncomingConnectionReceiver =
    mpsc::Receiver<(DeviceUniqueId, Box<dyn ServiceConnection>, ProtocolAuthenticationResult)>;

const UPGRADE_CAPABILITY_CHANNEL_SIZE: usize = 10;

#[derive(Debug, Clone, Eq, PartialEq)]
#[allow(clippy::enum_variant_names)]
#[allow(dead_code)]
pub enum UpgradeCredentials {
    WifiDirect { ssid: String, password: String, frequency: u32 },
    WifiAware, // Placeholder
}

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub enum UpgradeCapability {
    /// Device supports this medium but is NOT currently hosting.
    Supported { medium_capabilities: Vec<MediumCapability>, supports_hosting: bool },
    /// Device is ALREADY hosting a network on this medium.
    HasExistingNetwork(UpgradeCredentials),
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum UpgradeResponse {
    /// The responder will join the network offered by the initiator (in existing_network).
    Join,
    /// The responder is hosting a network (new or existing) and invites the initiator to join.
    Host { credentials: UpgradeCredentials },
    /// The responder wants the initiator to host a new network using the provided credentials.
    Client { credentials: UpgradeCredentials },
    /// The upgrade is rejected.
    Reject(BwmRejectReason),
}

/// Events related to Bandwidth Management negotiation.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum BwmNegotiationEvent {
    UpgradeRequest {
        capability: UpgradeCapability,
        nonce: i64,
    },
    UpgradeResponse {
        response: UpgradeResponse,
    },
    /// Acknowledgment that the peer has successfully moved to the new medium.
    MediumJoined {
        socket_addr: SocketAddr,
    },
    /// Connection constraint update is requested from server side.
    ConnectionConstraintsUpdate {
        discovery_protocol: DiscoveryProtocol,
        connection_constraints: ConnectionConstraints,
    },
}

#[allow(unused)]
/// Defines a trait that handles server/client creation from either a network, a physical socket (stream-like),
/// or a server info.
///
/// The created connection only serves one service, which is represented by the discovery protocol.
/// Since all services may share one physical link, these connections provide the same control channel
/// that can be used to control physical link setup and migration.
#[async_trait]
pub trait CommunicationProtocolImpl: Send + Sync + 'static {
    fn communication_protocol(&self) -> CommunicationProtocol;

    /// Sets up a server through a physical socket (stream-like).
    async fn setup_server_through_socket(
        &self,
        server_socket: ServerSocket,
    ) -> Result<Box<dyn Server>, ProtocolImplError>;

    /// Sets up a server through a network interface.
    async fn setup_server_by_network(
        &self,
        network: Arc<AsyncMutex<Box<dyn Network>>>,
    ) -> Result<Box<dyn Server>, ProtocolImplError>;

    /// Connects to a remote device using the specified method.
    async fn connect(
        &self,
        discovery_protocol: DiscoveryProtocol,
        client_connection_method: ClientConnectionMethod,
        handshake_data: Option<Vec<u8>>,
        identity_handle: Option<IdentityHandle>,
    ) -> Result<(Box<dyn ServiceConnection>, ProtocolAuthenticationResult), ProtocolImplError>;
}

#[allow(unused)]
/// Defines how a client connects to the server.
#[derive(Clone)]
pub enum ClientConnectionMethod {
    /// Connects using an existing physical socket.
    Socket { reader: MediumReader, writer: MediumWriter },
    /// Connects using a network interface.
    Network(Arc<AsyncMutex<Box<dyn Network>>>),
    /// Connects using server information (e.g., IP address and port).
    ServerInfo(ServerInfo),
}

impl PartialEq for ClientConnectionMethod {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Socket { .. }, Self::Socket { .. }) => true,
            (Self::Network(n1), Self::Network(n2)) => Arc::ptr_eq(n1, n2),
            (Self::ServerInfo(i1), Self::ServerInfo(i2)) => i1 == i2,
            _ => false,
        }
    }
}

impl std::fmt::Debug for ClientConnectionMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Socket { .. } => f.debug_struct("Socket").finish(),
            Self::Network(_) => f.debug_tuple("Network").finish(),
            Self::ServerInfo(info) => f.debug_tuple("ServerInfo").field(info).finish(),
        }
    }
}

/// Information required to connect to a server.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServerInfo {
    /// UDP server information.
    Udp { server_socket_addr: SocketAddr, local_ip_addr: Option<IpAddr> },
    /// TCP server information.
    Tcp { server_socket_addr: SocketAddr, local_ip_addr: Option<IpAddr> },
}

/// Represents a running server that can accept incoming connections.
#[async_trait]
pub trait Server: Send + Sync + 'static {
    /// Waits for and accepts the next incoming connection.
    ///
    /// Returns `None` if the server is permanently closed or encounters a fatal error.
    fn incoming_connections(&mut self) -> Result<IncomingConnectionReceiver, AlreadySubscribed>;
    /// Tears down the server, releasing resources.
    async fn teardown(&mut self);

    /// Returns a watch receiver that monitors the server's active state.
    ///
    /// This allows the caller to observe whether the server is currently active (e.g., handling connections)
    /// or inactive.
    fn active_state(&self) -> watch::Receiver<ServerActiveState>;

    /// Returns the local address the server is bound to.
    fn local_addr(&self) -> SocketAddr;
}

#[allow(unused)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
/// Represents the active state of a server.
pub enum ServerActiveState {
    /// The server is active.
    ///
    /// This state indicates that the server is either listening for new connections or managing
    /// existing active connections.
    Active,
    /// The server is inactive.
    ///
    /// This state indicates that the server is not currently handling any active connections
    /// and may be safe to teardown if no longer needed.
    Inactive,
}

#[allow(unused)]
#[async_trait]
pub trait ServiceConnection: Send + Sync + 'static {
    /// Returns the discovery protocol used by this connection.
    fn discovery_protocol(&self) -> &DiscoveryProtocol;
    /// Returns the associated signaling channel for managing the physical link.
    fn associated_signaling_channel(&self) -> Arc<AsyncMutex<Box<dyn SignalingChannel>>>;
    /// Accepts the virtual connection.
    ///
    /// This is called after the user has confirmed the connection.
    async fn accept(&mut self) -> Result<(), ConnectionError>;

    /// Rejects the virtual connection.
    async fn reject(
        self: Box<Self>,
        channel_close_source: ChannelCloseSource,
    ) -> Result<(), ConnectionError>;

    /// Attempts to send a payload over the virtual connection.
    ///
    /// Returns `true` if the payload was sent immediately, `false` if it was queued.
    fn send(&mut self, payload: Payload) -> bool;
    /// Cancels an outgoing payload transfer identified by `payload_id`.
    fn cancel(&mut self, payload_id: PayloadId);
    /// Returns a receiver for events related to outgoing payload transfers.
    fn outgoing_transfer_events(&self) -> broadcast::Receiver<(PayloadId, OutgoingTransferState)>;

    /// Returns a receiver for notifications about the start of incoming payload transfers and
    /// transfer status change.
    ///
    /// This method can only be called once. Subsequent calls will return an `AlreadySubscribed` error.
    fn on_incoming_transfer_event(
        &mut self,
    ) -> Result<mpsc::Receiver<IncomingTransferEvent>, AlreadySubscribed>;

    /// Disconnects the virtual connection.
    ///
    /// This method consumes `self` to ensure that no further operations can be performed
    /// on the connection after disconnection.
    async fn disconnect(
        self: Box<Self>,
        channel_close_source: ChannelCloseSource,
    ) -> Result<(), ConnectionError>;

    /// The service is closed.
    ///
    /// Returns a `oneshot::Receiver` that will be notified when the service connection is closed,
    /// providing the source/reason for the closure.
    ///
    /// # Errors
    ///
    /// Returns `AlreadySubscribed` if this method has already been called.
    fn on_closed(&self) -> Result<oneshot::Receiver<ChannelCloseSource>, AlreadySubscribed>;
}

#[allow(unused)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
/// The current connectivity status of the physical link.
pub enum DeviceLinkStatus {
    /// The connection is active and healthy.
    Connected,
    /// The underlying medium has failed.
    MediumFailed,
    /// The connection has been explicitly disconnected.
    Disconnected,
}

#[allow(unused)]
/// Events related to incoming payload transfers.
pub enum IncomingTransferEvent {
    /// A new transfer has started.
    TransferStart(PayloadId, IncomingPayloadType),
    /// An update on an existing transfer.
    TransferEvent(PayloadId, IncomingTransferState),
}

/// The result of an authentication attempt.
#[allow(unused)]
pub enum ProtocolAuthenticationResult {
    /// The authentication is unconfirmed and requires user verification.
    Unconfirmed {
        device_info: Option<DeviceInfo>,
        relationship: UnconfirmedRelationship,
        pin_code: String,
        handshake_data: Option<Vec<u8>>,
    },
    /// The authentication was successful.
    Authenticated {
        device_info: Option<DeviceInfo>,
        relationship: AuthenticatedRelationship,
        identity_provider: Option<String>,
        handshake_data: Option<Vec<u8>>,
    },
}

#[derive(Debug, Error, Clone, Eq, PartialEq)]
#[allow(dead_code)]
pub enum ProtocolImplError {
    #[error("IO Error: {0}")]
    IoError(String),
    #[error("HTTP3 Error: {0}")]
    Http3Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(dead_code)]
pub enum BwmRejectReason {
    NoCommonMedium,
    UserRejected,
    InternalError,
    Busy,
}

/// Represents a "Control Plane" that can negotiate bandwidth upgrades.
/// Wraps the existing low-bandwidth connection (BLE/L2CAP).
/// This trait abstracts the specific wire protocol messages required for BWM.
#[async_trait]
pub trait SignalingChannel: Send + Sync {
    /// Step 1: Initiator sends capabilities.
    async fn send_upgrade_request(
        &self,
        capability: UpgradeCapability,
        nonce: i64,
    ) -> Result<(), ConnectionError>;

    /// Step 2: Responder decides the path and replies.
    async fn send_upgrade_response(&self, response: UpgradeResponse)
        -> Result<(), ConnectionError>;

    /// Step 3 (Optional): If switching to a new medium, confirm when joined.
    async fn send_medium_joined(&self, socket_addr: SocketAddr) -> Result<(), ConnectionError>;

    // -- Event Loop --

    /// Returns a receiver for BWM events (UpgradeRequest, UpgradeResponse, MediumJoined).
    ///
    /// # Implementation Notes:
    /// - This method should return a handle to an internal `mpsc::Receiver`.
    /// - The implementation must ensure that events received from the wire are pushed to this channel.
    /// - This design allows consumers (like `ConnectedDeviceLink` and `MigratingDeviceLink`) to
    ///   listen for events concurrently without holding a lock on the `SignalingChannel` itself.
    fn event_receiver(&self) -> Result<mpsc::Receiver<BwmNegotiationEvent>, AlreadySubscribed>;

    /// Disconnects the signaling channel, all associated service will report the disconnection
    /// through on_closed receiver.
    #[allow(unused)]
    async fn disconnect(&self) -> Result<(), ConnectionError>;

    /// Reconnecting using the new method, and migrate all associated `ServiceConnection` to the new link.
    ///
    /// This initiates a migration or reconnection process to switch the underlying physical link
    /// to the specified `client_connection_method`.
    async fn reconnect(
        &self,
        client_connection_method: ClientConnectionMethod,
    ) -> Result<(), ProtocolImplError>;

    #[allow(unused)]
    async fn request_connection_constraints_change(
        &mut self,
        discovery_protocol: DiscoveryProtocol,
        connection_constraints: ConnectionConstraints,
    ) -> Result<(), ProtocolImplError>;

    /// Notifies that the connection is disconnected.
    ///
    /// Returns a watch receiver to observe changes in the `ServiceConnectionStatus`.
    #[allow(unused)]
    fn status(&self) -> watch::Receiver<DeviceLinkStatus>;
}

/// Helper for initiating ad-hoc WiFi migration.
#[allow(unused)]
#[derive(Clone)]
pub struct AdhocWifiMigrationInitiator {
    signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    response_tx: Arc<AsyncMutex<Option<oneshot::Sender<UpgradeResponse>>>>,
    joined_tx: Arc<AsyncMutex<Option<oneshot::Sender<SocketAddr>>>>,
}

impl std::fmt::Debug for AdhocWifiMigrationInitiator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdhocWifiMigrationInitiator").finish()
    }
}

impl AdhocWifiMigrationInitiator {
    /// Creates a new initiator.
    #[allow(unused)]
    pub fn new(
        signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
        mut event_receiver: mpsc::Receiver<BwmNegotiationEvent>,
    ) -> Self {
        let response_tx: Arc<AsyncMutex<Option<oneshot::Sender<UpgradeResponse>>>> =
            Arc::new(AsyncMutex::new(None));
        let response_tx_clone = response_tx.clone();
        let joined_tx: Arc<AsyncMutex<Option<oneshot::Sender<SocketAddr>>>> =
            Arc::new(AsyncMutex::new(None));
        let joined_tx_clone = joined_tx.clone();

        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            while let Some(event) = event_receiver.recv().await {
                match event {
                    BwmNegotiationEvent::UpgradeResponse { response } => {
                        let mut lock = response_tx_clone.lock().await;
                        if let Some(tx) = lock.take() {
                            let _ = tx.send(response);
                        }
                    }
                    BwmNegotiationEvent::MediumJoined { socket_addr } => {
                        let mut lock = joined_tx_clone.lock().await;
                        if let Some(tx) = lock.take() {
                            let _ = tx.send(socket_addr);
                        }
                    }
                    _ => {}
                }
            }
        });

        Self { signaling_channel, response_tx, joined_tx }
    }

    /// Requests migration to a new medium.
    /// Returns the upgrade response and a receiver for the socket address of the joined medium.
    #[allow(unused)]
    pub async fn request_migration(
        &self,
        capability: UpgradeCapability,
        nonce: i64,
    ) -> Result<(UpgradeResponse, oneshot::Receiver<SocketAddr>), ConnectionError> {
        let (tx, rx) = oneshot::channel();
        let (j_tx, j_rx) = oneshot::channel();
        {
            let mut lock = self.response_tx.lock().await;
            *lock = Some(tx);
        }
        {
            let mut lock = self.joined_tx.lock().await;
            *lock = Some(j_tx);
        }

        self.signaling_channel.lock().await.send_upgrade_request(capability, nonce).await?;

        let response = rx.await.map_err(|_| ConnectionError::ControlMessageError {
            description: "Migration response channel closed".to_string(),
        })?;

        Ok((response, j_rx))
    }

    pub async fn reconnect(
        &self,
        client_connection_method: ClientConnectionMethod,
    ) -> Result<(), ProtocolImplError> {
        self.signaling_channel.lock().await.reconnect(client_connection_method).await
    }
}

/// Helper for responding to ad-hoc WiFi migration.
#[allow(unused)]
#[derive(Clone)]
pub struct AdhocWifiMigrationResponder {
    signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
}

impl AdhocWifiMigrationResponder {
    /// Creates a new responder.
    /// Returns the responder and a receiver for the upgrade capability from the initiator.
    #[allow(unused)]
    pub fn new(
        signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
        mut event_receiver: mpsc::Receiver<BwmNegotiationEvent>,
    ) -> (Self, mpsc::Receiver<UpgradeCapability>) {
        let (request_tx, request_rx) = mpsc::channel(UPGRADE_CAPABILITY_CHANNEL_SIZE);
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            while let Some(event) = event_receiver.recv().await {
                if let BwmNegotiationEvent::UpgradeRequest { capability, .. } = event {
                    let _ = request_tx.send(capability).await;
                    break;
                }
            }
        });

        (Self { signaling_channel }, request_rx)
    }

    /// Responds to a migration request.
    #[allow(unused)]
    pub async fn respond_migration(
        &self,
        response: UpgradeResponse,
    ) -> Result<(), ConnectionError> {
        self.signaling_channel.lock().await.send_upgrade_response(response).await
    }

    /// Sends the socket address of the joined medium.
    #[allow(unused)]
    pub async fn send_socket_addr(&self, socket_addr: SocketAddr) -> Result<(), ConnectionError> {
        self.signaling_channel.lock().await.send_medium_joined(socket_addr).await
    }
}
