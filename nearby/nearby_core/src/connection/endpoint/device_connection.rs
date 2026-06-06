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

pub(super) mod device_connection_impl;
pub(super) mod incoming;
pub(super) mod outgoing;
use crate::connection::endpoint::adhoc_network::AdhocNetworkManager;
use crate::connection::endpoint::protocol::{
    CommunicationProtocolImpl, ProtocolAuthenticationResult, ServiceConnection,
};
use crate::connection::endpoint::{
    AuthenticationChannelResult, ConnectionStatusChange, EndpointRequest, InitialChannelResult,
};
use crate::connection::ConnectionError;
use crate::medium::{ConnectionInfo, ConnectionMedium, MediumManager, NetworkRole};
use crate::{
    AlreadySubscribed, ConnectionConstraints, ConnectionTopologyConstraints, DiscoveryProtocol,
};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{mpsc, watch};

/// A trait representing a connection to a device that can manage multiple multiplexed endpoints.
///
/// Implementations of this trait handle the low-level details of establishing and maintaining
/// a connection that supports multiple virtual channels (endpoints).
#[async_trait]
pub(crate) trait DeviceConnection: Send + Sync + Sized + 'static {
    /// Creates a new outgoing connection to a remote device.
    ///
    /// This initiates a physical or logical link that can subsequently support multiple endpoints.
    ///
    /// # Arguments
    ///
    /// * `protocol_impl` - The protocol implementation to use.
    /// * `medium_manager` - Access to physical mediums.
    /// * `connection_info_list_receiver` - Receiver for discovered connection info (e.g. mDNS).
    /// * `adhoc_network_manager` - Manager for ad-hoc network resources.
    fn new(
        protocol_impl: Arc<dyn CommunicationProtocolImpl>,
        medium_manager: Arc<dyn MediumManager>,
        connection_info_list_receiver: watch::Receiver<Vec<ConnectionInfo>>,
        adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
        migration_lock: Arc<AsyncMutex<()>>,
    ) -> Self;

    /// Adds a new virtual endpoint to the existing connection.
    ///
    /// If successful, this returns a result that allows the caller to complete the
    /// handshake and start using the channel.
    async fn add_endpoint(
        &mut self,
        request: EndpointRequest,
    ) -> Result<InitialChannelResult, ConnectionError>;

    /// Updates the bandwidth requirement for a specific discovery protocol.
    async fn update_connection_constraints(
        &mut self,
        discovery_protocol: DiscoveryProtocol,
        connection_constraints: ConnectionConstraints,
        is_incoming_connection: bool,
    ) -> Result<(), ConnectionError>;

    async fn add_incoming_endpoint(
        &mut self,
        connection_medium: ConnectionMedium,
        service_connection: Box<dyn ServiceConnection>,
        auth_result: ProtocolAuthenticationResult,
    ) -> AuthenticationChannelResult;

    /// Returns a receiver for notifications when individual virtual channels (endpoints) are closed or status changed.
    fn endpoint_status_receiver(
        &mut self,
    ) -> Result<mpsc::Receiver<(DiscoveryProtocol, ConnectionStatusChange)>, AlreadySubscribed>;

    /// Returns a watch receiver for the logical lifecycle state of the device outgoing connection.
    fn outgoing_connection_state(&self) -> watch::Receiver<DeviceConnectionState>;

    /// Returns a watch receiver for the logical lifecycle state of the device incoming connection.
    fn incoming_connection_state(&self) -> watch::Receiver<DeviceConnectionState>;
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum DeviceConnectionState {
    Active,
    Inactive,
}

impl ConnectionMedium {
    /// Checks if the medium satisfies the given connection constraints.
    pub(crate) fn meet_constraints(&self, connection_constraints: ConnectionConstraints) -> bool {
        match connection_constraints {
            ConnectionConstraints::LowBandwidth => true,
            ConnectionConstraints::HighBandwidth { mobility, topology, .. } => {
                if *self == ConnectionMedium::WifiAware {
                    return true;
                }
                match topology {
                    ConnectionTopologyConstraints::ManyToMany => {
                        *self == ConnectionMedium::WifiAware
                            || (*self == ConnectionMedium::WifiLan && !mobility)
                    }
                    ConnectionTopologyConstraints::HostRoleRequired => {
                        *self == ConnectionMedium::WifiAware
                            || *self
                                == ConnectionMedium::WifiDirect { network_role: NetworkRole::Host }
                            || (*self == ConnectionMedium::WifiLan) && !mobility
                    }
                    ConnectionTopologyConstraints::None => {
                        (*self == ConnectionMedium::WifiLan) && !mobility
                            || matches!(
                                self,
                                ConnectionMedium::WifiAware | ConnectionMedium::WifiDirect { .. }
                            )
                    }
                }
            }
        }
    }

    /// Returns true if the medium provides high bandwidth (e.g., WiFi).
    pub(crate) fn high_bandwidth(&self) -> bool {
        matches!(
            self,
            ConnectionMedium::WifiLan
                | ConnectionMedium::WifiAware
                | ConnectionMedium::WifiDirect { .. }
        )
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used, unused, clippy::panic, unused_results)]
#[cfg(test)]
mod tests;
