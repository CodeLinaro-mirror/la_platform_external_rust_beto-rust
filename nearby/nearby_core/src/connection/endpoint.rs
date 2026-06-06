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

//! This module defines the traits and data structures that represent the state of a connection
//! endpoint. It forms a state machine for the connection lifecycle.

pub(crate) mod adhoc_network;
pub(crate) mod channel_manager;
pub(crate) mod channels;
mod connection_info_monitor;
pub(crate) mod device_connection;
pub(crate) mod protocol;
pub(crate) mod transfer;

// removed
use crate::connection::transfer::{IncomingPayloadTracker, OutgoingPayloadTracker};
use crate::connection::{ConnectionError, Result as ConnectionResult};
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::medium::{ConnectionInfo, MediumManager};
use crate::{
    AlreadySubscribed, ConnectionConstraints, ConnectionFailureCause, DeviceInfo,
    DiscoveryProtocol, Payload,
};
use async_trait::async_trait;
use identity_codec::api::Codec;
#[cfg(test)]
use mockall::automock;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

/// A receiver that notifies about connection status changes.
pub(super) type ConnectionStatusNotifier = mpsc::Receiver<ConnectionStatusChange>;

/// Specifies the status change of a connection channel.
#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum ConnectionStatusChange {
    /// The connection was established.
    Connected,
    /// The connection was closed.
    Closed(ChannelCloseSource),
    /// The bandwidth requirement cannot be satisfied.
    /// The boolean indicates if the connection should be closed.
    BandwidthUpgradeFailed { should_close: bool },
    /// The connection was successfully upgraded to a higher bandwidth medium.
    BandwidthUpgraded { peer_ip_address: Option<std::net::IpAddr> },
}

/// Manages the creation and handling of endpoint channels for connections.
#[cfg_attr(test, automock)]
#[async_trait]
pub(crate) trait EndpointChannelManager: Send + Sync {
    /// Gets an existing connection or creates a new one for the given device.
    async fn create_outgoing_connection(
        &self,
        device_unique_id: DeviceUniqueId,
        request: EndpointRequest,
    ) -> ConnectionResult<(InitialChannelResult, ConnectionStatusNotifier)>;

    async fn update_connection_constraints(
        &self,
        device_unique_id: DeviceUniqueId,
        discovery_protocol: DiscoveryProtocol,
        connection_constraints: ConnectionConstraints,
        is_incoming_connection: bool,
    ) -> Result<(), ConnectionError>;

    /// Returns a receiver for virtual connections.
    fn virtual_connections(
        &mut self,
    ) -> Result<mpsc::Receiver<IncomingChannelInfo>, AlreadySubscribed>;
}

/// A request to establish a connection to an endpoint.
#[derive(Debug, Clone)]
pub(crate) struct EndpointRequest {
    pub(super) discovery_protocol: DiscoveryProtocol,
    pub(super) connection_constraints: ConnectionConstraints,
    pub(super) handshake_data: Option<Vec<u8>>,
    pub(super) identity_handle: Option<IdentityHandle>,
}

impl EndpointRequest {
    /// Creates a new `EndpointRequest`.
    pub(super) fn new(
        discovery_protocol: DiscoveryProtocol,
        connection_constraints: ConnectionConstraints,
        handshake_data: Option<Vec<u8>>,
        identity_handle: Option<IdentityHandle>,
    ) -> Self {
        Self { discovery_protocol, connection_constraints, handshake_data, identity_handle }
    }
}

/// A trait for a queued endpoint channel, waiting for a connection to be established.
#[cfg_attr(test, automock)]
#[async_trait]
pub(crate) trait ConnectingOrQueuedEndpointChannel: Send + Sync {
    /// Wait until the connection is established.
    ///
    /// This function can fail with a `ConnectionError` if the connection attempt fails.
    async fn wait_until_connected(
        self: Box<Self>,
    ) -> Result<AuthenticationChannelResult, ConnectionError>;
    /// A token that used by `ConnectionManager` to cancel the pending connection.
    fn cancellation_token(&self) -> CancellationToken;
    fn queued(&self) -> bool;
}

pub(crate) enum AuthenticationChannelResult {
    Unconfirmed(Box<dyn UnConfirmedEndpointChannel>),
    Authenticated(Box<dyn AuthenticatedEndpointChannel>),
}

pub(crate) enum InitialChannelResult {
    ConnectingOrQueued(Box<dyn ConnectingOrQueuedEndpointChannel>),
    #[allow(unused)]
    AuthenticationResult(AuthenticationChannelResult),
}

pub(crate) struct IncomingChannelInfo {
    pub(super) device_unique_id: DeviceUniqueId,
    pub(super) discovery_protocol: DiscoveryProtocol,
    pub(super) endpoint_channel: AuthenticationChannelResult,
    pub(super) connection_status_notifier: ConnectionStatusNotifier,
}

/// A trait for an unconfirmed endpoint channel, which is connected but not yet authenticated.
#[cfg_attr(test, automock)]
#[async_trait]
pub(crate) trait UnConfirmedEndpointChannel: Send + Sync {
    /// The device associated with this channel, potentially with updated information.
    fn device_info(&self) -> &Option<DeviceInfo>;
    /// Shared secret between two devices.
    #[allow(unused)]
    fn shared_secret(&self) -> &[u8];
    /// The PIN code used for out-of-band comparison.
    fn pin_code(&self) -> &str;
    /// The relationship status with the remote device.
    fn relationship(&self) -> UnconfirmedRelationship;
    /// Optional handshake data from the remote device.
    fn handshake_data(&self) -> Option<Vec<u8>>;
    /// Accepts the connection, transitioning it to the `Ready` state.
    async fn accept(self: Box<Self>) -> ConnectionResult<Box<dyn ReadyEndpointChannel>>;
    /// Rejects the connection.
    async fn reject(self: Box<Self>, channel_close_source: ChannelCloseSource);
}

/// A trait for an authenticated endpoint channel, which is secure but not yet ready for payloads.
#[cfg_attr(test, automock)]
#[async_trait]
pub(crate) trait AuthenticatedEndpointChannel: Send + Sync {
    /// The device info associated with this channel, potentially with updated information.
    fn device_info(&self) -> &Option<DeviceInfo>;
    /// The relationship status with the remote device.
    fn relationship(&self) -> AuthenticatedRelationship;
    /// Shared secret between two devices.
    #[allow(unused)]
    fn shared_secret(&self) -> &[u8];
    /// The identity provider for the authentication.
    fn provider(&self) -> Option<String>;
    /// Optional handshake data from the remote device.
    fn handshake_data(&self) -> Option<Vec<u8>>;
    /// Accepts the connection, transitioning it to the `Ready` state.
    async fn accept(self: Box<Self>) -> ConnectionResult<Box<dyn ReadyEndpointChannel>>;
    /// Disconnects the channel.
    async fn disconnect(self: Box<Self>, channel_close_source: ChannelCloseSource);
}

/// A trait for a ready endpoint channel, which is fully established and can send/receive payloads.
#[cfg_attr(test, automock)]
#[async_trait]
pub(crate) trait ReadyEndpointChannel: Send + Sync {
    /// Shared secret between two devices.
    #[allow(unused)]
    fn shared_secret(&self) -> &[u8];
    /// Returns a receiver for incoming payload trackers.
    fn incoming_payload_trackers(
        &mut self,
    ) -> Result<mpsc::Receiver<Box<dyn IncomingPayloadTracker>>, AlreadySubscribed>;
    /// Sends a payload over the channel.
    fn send(&mut self, payload: Payload) -> Box<dyn OutgoingPayloadTracker>;
    /// Disconnects the channel.
    async fn disconnect(self: Box<Self>, channel_close_source: ChannelCloseSource);
}

/// The relationship with a remote device before authentication.
#[allow(unused)]
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub enum UnconfirmedRelationship {
    /// The devices are known to each other.
    Acquaintances,
    /// The devices are strangers.
    Public,
}

/// The relationship with a remote device after authentication.
#[allow(unused)]
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub enum AuthenticatedRelationship {
    /// Both devices belong to the same user.
    Private,
    /// The devices know each other.
    MutualAcquaintances,
}

/// Specifies the reason why a connection channel was closed.
#[allow(unused)]
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum ChannelCloseSource {
    /// The connection was closed by the local peer.
    Local,
    /// The connection was closed by the remote peer.
    Remote {
        /// An optional reason provided by the remote peer for the disconnection.
        reason: Option<Vec<u8>>,
    },
    /// The connection closed due to an unexpected failure.
    Failure {
        /// The specific cause of the connection failure.
        cause: ConnectionFailureCause,
    },
}

#[allow(dead_code)]
pub fn create_channel_manager(
    identity_codec: Arc<dyn Codec>,
    medium_manager: Arc<dyn MediumManager>,
    connection_info_listener: watch::Receiver<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
    registered_discovery_protocol_listener: watch::Receiver<HashSet<DiscoveryProtocol>>,
) -> Box<dyn EndpointChannelManager> {
    create_channel_manager_with_creator::<
        crate::connection::endpoint::channel_manager::CommunicationProtocolImplCreatorImpl<
            crypto_provider_default::CryptoProviderImpl,
        >,
    >(
        identity_codec,
        medium_manager,
        connection_info_listener,
        registered_discovery_protocol_listener,
    )
}

pub fn create_channel_manager_with_creator<
    PC: crate::connection::endpoint::channel_manager::CommunicationProtocolImplCreator,
>(
    identity_codec: Arc<dyn Codec>,
    medium_manager: Arc<dyn MediumManager>,
    connection_info_listener: watch::Receiver<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
    registered_discovery_protocol_listener: watch::Receiver<HashSet<DiscoveryProtocol>>,
) -> Box<dyn EndpointChannelManager> {
    Box::new(crate::connection::endpoint::channel_manager::EndpointChannelManagerImpl::<
        crate::connection::endpoint::channel_manager::DefaultDeviceConnection,
        PC,
    >::new(
        medium_manager,
        identity_codec,
        connection_info_listener,
        registered_discovery_protocol_listener,
    ))
}

#[allow(unused_results, clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[cfg(test)]
mod tests;
