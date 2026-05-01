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
pub(crate) mod endpoint;
mod manager;
pub(crate) mod transfer;

#[cfg(any(test, feature = "test-util"))]
#[doc(hidden)]
pub use crate::connection::endpoint::protocol::{
    BwmNegotiationEvent, ClientConnectionMethod, CommunicationProtocolImpl, DeviceLinkStatus,
    IncomingTransferEvent, ProtocolAuthenticationResult, ProtocolImplError, Server, ServerInfo,
    ServiceConnection, SignalingChannel, UpgradeCapability, UpgradeResponse,
};

#[cfg(any(test, feature = "test-util"))]
#[doc(hidden)]
pub use crate::connection::endpoint::{
    AuthenticatedRelationship, ChannelCloseSource, UnconfirmedRelationship,
};

// removed
#[cfg(any(test, feature = "test-util"))]
pub use crate::connection::endpoint::create_channel_manager_with_creator;
use crate::connection::manager::ConnectionManagerImpl;
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::medium::{ConnectionInfo, MediumManager};
use crate::{ConnectionHandle, ConnectionRequest, DiscoveryProtocol};
use async_trait::async_trait;
use crypto_provider::CryptoProvider;
use identity_codec::api::Codec;
#[cfg(any(test, feature = "test-util"))]
use mockall::automock;
use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::watch;
pub type Result<T> = std::result::Result<T, ConnectionError>;
/// Manages the lifecycle of connections, including initiating outgoing connections and handling
/// incoming connections from various sources.
#[async_trait]
#[cfg_attr(any(test, feature = "test-util"), automock)]
pub trait ConnectionManager: Send + Sync {
    /// Initiates an outgoing connection to a remote device.
    ///
    /// # Arguments
    ///
    /// * `device_unique_id` - The unique ID of the device to connect to.
    /// * `protocol` - The discovery protocol used to find the device.
    /// * `identity_handle` - An optional identity handle for secure connections.
    /// * `connection_request` - Specifies connection parameters, such as bandwidth requirements.
    async fn initiate_outgoing_connection(
        &self,
        device_unique_id: DeviceUniqueId,
        protocol: DiscoveryProtocol,
        identity_handle: Option<IdentityHandle>,
        connection_request: ConnectionRequest,
    ) -> Result<Box<dyn ConnectionHandle>>;
    /// Waits for and returns the next "virtual" incoming connection.
    ///
    /// A virtual connection is a logical connection established over a pre-existing physical link,
    /// typically initiated by a remote discoverer. This method allows a `BroadcastManager` to
    /// receive such connections that it did not initiate via a physical socket.
    ///
    /// This method should be called in a loop to process all incoming virtual connections.
    /// Returns `None` if the manager is shut down.
    async fn virtual_incoming_connection(
        &self,
    ) -> Option<(DiscoveryProtocol, Box<dyn ConnectionHandle>)>;
}
/// The communication protocol used for the connection.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default, Hash)]
pub enum CommunicationProtocol {
    /// Unified protocol.
    #[default]
    Unified,
}
impl From<&DiscoveryProtocol> for CommunicationProtocol {
    /// Converts a `DiscoveryProtocol` to a `CommunicationProtocol`.
    ///
    /// TODO: This is a temporary implementation that will be updated to support
    /// other communication protocols in the future.
    fn from(value: &DiscoveryProtocol) -> Self {
        match value {
            DiscoveryProtocol::Presence { .. } => CommunicationProtocol::Unified,
        }
    }
}
/// Represents errors that can occur during connection establishment.
#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum ConnectionError {
    #[error("The given device is either not valid, or no connection info is available.")]
    DeviceNotConnectable,
    #[error("Failed to connect: {info:?}, description: {description}")]
    ConnectionFailed { info: ConnectionInfo, description: String },
    #[error("An existing connection exists with given {protocol:?}")]
    /// An existing connection exists with given {protocol:?}
    ConnectionExists { protocol: DiscoveryProtocol },
    /// A service with the protocol already exists.
    #[error("A service with {protocol:?} already exists.")]
    DuplicatedServiceRequest { protocol: DiscoveryProtocol },
    // Control message exchange failed.
    #[error("Control message exchange failed: {description}")]
    ControlMessageError { description: String },
    #[allow(unused)]
    #[error("Connection is timed out")]
    ConnectionTimeout,
    /// A device received a connection from a connected peer.
    #[allow(unused)]
    #[error("A device received a connection from a connected peer.")]
    DuplicateIncomingConnection,
    /// Connection is aborted.
    #[allow(unused)]
    #[error("Connection is aborted.")]
    ConnectionAborted,
    // No matching service available.
    #[allow(unused)]
    #[error("An incoming connection requested a discovery protocol, that's registered.")]
    IncomingConnectionNoListener,
    // Failed to read/write message.
    #[allow(unused)]
    #[error("Read/write error.")]
    IoFailure,
    // Unexpected response from the peer.
    #[allow(unused)]
    #[error("Peer sends unexpected data")]
    UnexpectedData,
    // Connection is rejected by the remote device.
    #[allow(unused)]
    #[error("Peer rejected the connection.")]
    RemoteRejected,
}
pub fn create_connection_manager<C: CryptoProvider + Sync + 'static>(
    identity_codec: Arc<dyn Codec>,
    medium_manager: Arc<dyn MediumManager>,
    connection_info_listener: watch::Receiver<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
    registered_discovery_protocol_listener: watch::Receiver<HashSet<DiscoveryProtocol>>,
) -> ConnectionManagerImpl {
    create_connection_manager_with_creator::<
        crate::connection::endpoint::channel_manager::CommunicationProtocolImplCreatorImpl<C>,
    >(
        identity_codec,
        medium_manager,
        connection_info_listener,
        registered_discovery_protocol_listener,
    )
}

/// Creates a new `ConnectionManager` instance with a custom protocol creator.
pub fn create_connection_manager_with_creator<
    PC: crate::connection::endpoint::channel_manager::CommunicationProtocolImplCreator,
>(
    identity_codec: Arc<dyn Codec>,
    medium_manager: Arc<dyn MediumManager>,
    connection_info_listener: watch::Receiver<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
    registered_discovery_protocol_listener: watch::Receiver<HashSet<DiscoveryProtocol>>,
) -> ConnectionManagerImpl {
    let channel_manager = crate::connection::endpoint::create_channel_manager_with_creator::<PC>(
        identity_codec,
        medium_manager,
        connection_info_listener,
        registered_discovery_protocol_listener,
    );
    ConnectionManagerImpl::new(channel_manager)
}
#[allow(unused, unused_results, clippy::unwrap_used, clippy::panic)]
#[cfg(test)]
mod tests;
