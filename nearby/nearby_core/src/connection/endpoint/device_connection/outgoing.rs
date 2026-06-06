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

pub(in crate::connection::endpoint) mod device_link;
mod medium_select;
mod migrating;

use crate::connection::endpoint::adhoc_network::AdhocNetworkManager;
use crate::connection::endpoint::protocol::{ClientConnectionMethod, ServerInfo, SignalingChannel};
use crate::connection::ConnectionError;
use crate::medium::{ConnectionInfo, ConnectionMedium, MediumManager, PhysicalSocket};
use crate::ConnectionConstraints;
use async_trait::async_trait;
use std::cmp::PartialEq;
use std::sync::Arc;
use tokio::sync::{watch, Mutex as AsyncMutex};

#[allow(unused)]
#[async_trait]
pub(in crate::connection::endpoint) trait OutgoingDeviceLink:
    Send + Sync + 'static
{
    fn new(
        medium_manager: Arc<dyn MediumManager>,
        adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
        migration_lock: Arc<AsyncMutex<()>>,
        connection_info_list: Vec<ConnectionInfo>,
    ) -> Self;

    /// Updates the connection constraints that the link should attempt to satisfy.
    async fn update_constraints(
        &mut self,
        constraints: ConnectionConstraints,
    ) -> Result<(), ConnectionError>;

    /// Binds a signaling channel to this link, enabling migrations and upgrades.
    async fn bind_signaling_channel(
        &mut self,
        signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    );

    /// Notifies the link that the underlying medium has failed, potentially triggering reconnection.
    async fn notify_medium_failed(&mut self);

    /// Updates the list of available connection information.
    async fn update_connection_info(&mut self, connection_info_list: Vec<ConnectionInfo>);

    /// Returns a receiver for the current state of the outgoing link.
    fn state_receiver(&self) -> watch::Receiver<OutgoingDeviceLinkState>;

    /// Explicitly disconnects the link.
    async fn disconnect(&mut self);
}

#[allow(unused)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::connection::endpoint) enum OutgoingDeviceLinkState {
    /// No connection or negotiation in progress.
    #[default]
    None,
    Connecting,
    /// A physical connection is established. Ready for Service-level handshake.
    PhysicalLinkEstablished {
        medium: ConnectionMedium,
        client_connection_info: ClientConnectionInfo,
    },
    /// A signaling channel is bound. Ready for migrations/upgrades.
    Connected {
        medium: ConnectionMedium,
        client_connection_info: ClientConnectionInfo,
        best_effort: bool,
    },
    /// The link has failed.
    Failed {
        e: ConnectionError,
    },
}

#[allow(unused)]
#[derive(Clone)]
pub(in crate::connection::endpoint) enum ClientConnectionInfo {
    /// Connects using an existing physical socket.
    Socket(Arc<dyn PhysicalSocket>),
    ServerInfo(ServerInfo),
}

impl PartialEq for ClientConnectionInfo {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Socket(s1), Self::Socket(s2)) => Arc::ptr_eq(s1, s2),
            (Self::ServerInfo(i1), Self::ServerInfo(i2)) => i1 == i2,
            _ => false,
        }
    }
}

impl Eq for ClientConnectionInfo {}

impl std::fmt::Debug for ClientConnectionInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Socket(_) => f.debug_tuple("Socket").finish(),
            Self::ServerInfo(info) => f.debug_tuple("ServerInfo").field(info).finish(),
        }
    }
}

impl ClientConnectionInfo {
    #[allow(unused)]
    pub(in crate::connection::endpoint) fn to_client_connection_method(
        &self,
    ) -> ClientConnectionMethod {
        match self {
            ClientConnectionInfo::Socket(socket) => {
                ClientConnectionMethod::Socket { reader: socket.reader(), writer: socket.writer() }
            }
            ClientConnectionInfo::ServerInfo(server_info) => {
                ClientConnectionMethod::ServerInfo(*server_info)
            }
        }
    }
}
