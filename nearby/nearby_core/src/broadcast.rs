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

mod engine;
pub(crate) mod fast_init_scan;
pub(crate) mod manager;
pub(crate) mod wakeup_scan;

use crate::connection::CommunicationProtocol;
use crate::medium::{ConnectionServerId, ConnectionServerType, MediumError};
use crate::{
    BroadcastHandle, BroadcastRequest, DataElement, DeviceCapability, DiscoveryProtocol, ServiceId,
    VisibilityScope,
};
use async_trait::async_trait;
use identity_codec::errors::EncodingWithVisibilityError;
#[cfg(test)]
use mockall::automock;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use thiserror::Error;
use tokio::sync::watch;

pub(crate) type BroadcastEngineImpl = engine::BroadcastEngineImpl;

/// A specialized `Result` type for broadcast operations.
pub type Result<T> = std::result::Result<T, BroadcastError>;

/// Manages the creation and lifecycle of broadcast handles.
#[cfg_attr(test, automock)]
#[async_trait]
pub(crate) trait BroadcastManager: Send + Sync {
    /// Creates a new broadcast handle for the given request.
    async fn new_handle(&self, request: BroadcastRequest) -> Result<Box<dyn BroadcastHandle>>;

    /// Returns a `watch::Receiver` that notifies of changes to the set of registered
    /// `DiscoveryProtocol`s.
    ///
    /// This allows other parts of the system to stay synchronized with the protocols that are
    /// currently being broadcast.
    #[allow(unused)]
    fn registered_protocols(&self) -> watch::Receiver<HashSet<DiscoveryProtocol>>;
}

/// Defines the possible errors that can occur during a broadcast operation.
#[derive(Debug, Error)]
pub(crate) enum BroadcastError {
    /// The requested discovery protocol is already registered.
    #[error("Protocol already exists: {protocol:?}")]
    ExistingProtocol { protocol: DiscoveryProtocol },
    /// On Apple platforms, only a single broadcast handle is allowed at any time.
    #[cfg(feature = "apple")]
    #[error("Only a single broadcast handle is allowed at any time.")]
    OnlySingleHandleAllowed,
    /// Broadcasts on Apple platforms must use a public visibility scope.
    #[cfg(feature = "apple")]
    #[error("Broadcasts on Apple platforms must use a public visibility scope.")]
    ApplePublicVisibilityRequired,
    /// An error occurred while updating the broadcast mediums.
    #[error("Failed to update the broadcast mediums: {0}")]
    BroadcastMediumUpdateFailure(MediumError),
    /// An error occurred while configuring the connection server.
    #[error("Failed to config the connection server: {0}")]
    ServerConfigFailure(MediumError),
    /// An error occurred while encoding the advertisement bytes.
    #[error("Failed to create advertisement bytes: {0}")]
    IdentityCodec(#[from] EncodingWithVisibilityError),
}

/// Defines the internal interface for a broadcast engine.
///
/// This engine is responsible for handling the low-level details of broadcasting,
/// such as managing advertisements and listening for incoming physical connections.
#[async_trait]
#[cfg_attr(test, automock)]
pub(crate) trait BroadcastEngine: Send + Sync {
    /// Sets or updates the broadcast request for the engine.
    ///
    /// This method configures the engine with the specific advertisements to broadcast,
    /// including service IDs, data elements, and service IDs for different visibility scopes.
    async fn set_request(&self, request: BroadcastEngineRequest) -> Result<()>;

    /// Initiates a broadcast to facilitate a bandwidth upgrade.
    #[allow(dead_code)]
    async fn broadcast_bandwidth_upgrade(&self) -> Result<()>;

    /// Informs the engine that a Fast Initiation advertisement has been detected.
    async fn fast_init_detected(&self, service_ids: HashSet<ServiceId>);

    /// Informs the engine that a Fast Initiation advertisement is no longer detected.
    async fn fast_init_not_detected(&self);
}

/// A request that encapsulates all the information needed by the `BroadcastEngine`.
///
/// This struct aggregates broadcast configurations for both Nearby Presence and
/// legacy Nearby Connections protocols.
#[derive(Eq, PartialEq, Clone, Debug, Default)]
pub(crate) struct BroadcastEngineRequest {
    /// A map from `VisibilityScope` to the specific broadcast details for that identity.
    /// This is used for the Nearby Presence protocol.
    pub(crate) services: HashMap<VisibilityScope, BroadcastEngineRequestPerIdentity>,

    /// The capabilities of the device, which can be included in the advertisement.
    pub(crate) device_capabilities: HashSet<DeviceCapability>,
}

impl BroadcastEngineRequest {
    pub(crate) fn is_empty(&self) -> bool {
        self.services.is_empty()
    }
}

/// Defines the broadcast parameters for a single visibility scope (identity).
#[derive(Eq, PartialEq, Clone, Debug)]
pub(crate) struct BroadcastEngineRequestPerIdentity {
    /// A set of service IDs to be advertised.
    pub(crate) services: HashSet<ServiceId>,
    /// A set of `DataElement`s to be included in the advertisement for this identity.
    pub(crate) data_elements: HashSet<DataElement>,
}

fn server_id(
    protocol: CommunicationProtocol,
    server_type: ConnectionServerType,
) -> ConnectionServerId {
    let mut hasher = DefaultHasher::new();
    protocol.hash(&mut hasher);
    server_type.hash(&mut hasher);
    ConnectionServerId(hasher.finish())
}
#[allow(unused_results)]
#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests;
