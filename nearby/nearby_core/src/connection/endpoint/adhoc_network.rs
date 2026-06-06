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

//! Manages an ad-hoc network, which can be shared by multiple connections to the same device.
//!
//! This manager simplifies the process of creating and tearing down a network by keeping track
//! of the active handles. The network is established on the first request and torn down only after
//! all handles have been dropped.

use crate::connection::endpoint::protocol::{
    CommunicationProtocolImpl, IncomingConnectionReceiver, ProtocolImplError, Server,
};
use crate::medium::{
    ConnectionMedium, MediumError, MediumManager, Network, NetworkClientConfig, NetworkHostConfig,
    NetworkRole,
};
use crate::AlreadySubscribed;
use log::warn;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, watch, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;

/// A handle to a shared ad-hoc network.
///
/// When the last handle is dropped, the network will be torn down.
#[allow(unused)]
pub(in crate::connection::endpoint) struct AdhocNetworkHandle {
    network_context: Arc<NetworkContext>,
    /// Notifies the manager when this handle is dropped.
    _drop_notifier: oneshot::Sender<()>,
}

impl std::fmt::Debug for AdhocNetworkHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdhocNetworkHandle").field("medium", &self.medium()).finish()
    }
}

impl AdhocNetworkHandle {
    pub(in crate::connection::endpoint) fn network(&self) -> Arc<AsyncMutex<Box<dyn Network>>> {
        self.network_context.network.clone()
    }

    pub(in crate::connection::endpoint) fn request(&self) -> &NetworkRequest {
        &self.network_context.request
    }

    pub(in crate::connection::endpoint) fn medium(&self) -> ConnectionMedium {
        match self.network_context.request {
            NetworkRequest::Client(NetworkClientConfig::WifiDirect { .. }) => {
                ConnectionMedium::WifiDirect { network_role: NetworkRole::Client }
            }
            NetworkRequest::Host(NetworkHostConfig::WifiDirect { .. }) => {
                ConnectionMedium::WifiDirect { network_role: NetworkRole::Host }
            }
        }
    }

    #[allow(dead_code)]
    pub(in crate::connection::endpoint) async fn host_server(
        &self,
    ) -> Result<SocketAddr, ProtocolImplError> {
        let mut server_lock = self.network_context.server.lock().await;
        if let Some(server) = &mut *server_lock {
            Ok(server.local_addr())
        } else {
            let mut server = self
                .network_context
                .protocol_impl
                .setup_server_by_network(self.network_context.network.clone())
                .await?;
            #[allow(clippy::expect_used)]
            let incoming_connections =
                server.incoming_connections().expect("First subscription, never fails.");
            if self
                .network_context
                .incoming_connection_sender
                .send((self.network_context.request.medium(), incoming_connections))
                .await
                .is_err()
            {
                warn!("Failed to pass incoming connection receiver to channel manager.");
            }
            let local_addr = server.local_addr();
            *server_lock = Some(server);
            Ok(local_addr)
        }
    }
}

/// Manages the lifecycle of a shared ad-hoc network.
#[allow(unused)]
pub(crate) struct AdhocNetworkManager {
    medium_manager: Arc<dyn MediumManager>,
    protocol_impl: Arc<dyn CommunicationProtocolImpl>,
    network_context: Option<Arc<NetworkContext>>,
    handle_count: usize,
    active_network_request_sender: watch::Sender<Option<NetworkRequest>>,
    incoming_connection_sender: mpsc::Sender<(ConnectionMedium, IncomingConnectionReceiver)>,
    incoming_connection_receiver:
        Option<mpsc::Receiver<(ConnectionMedium, IncomingConnectionReceiver)>>,
}

struct NetworkContext {
    network: Arc<AsyncMutex<Box<dyn Network>>>,
    request: NetworkRequest,
    server: AsyncMutex<Option<Box<dyn Server>>>,
    protocol_impl: Arc<dyn CommunicationProtocolImpl>,
    #[allow(dead_code)]
    incoming_connection_sender: mpsc::Sender<(ConnectionMedium, IncomingConnectionReceiver)>,
}

/// Specifies the type of network request.
#[allow(unused)]
#[derive(Clone, Debug, PartialEq)]
pub(in crate::connection::endpoint) enum NetworkRequest {
    /// A request to join a network as a client.
    Client(NetworkClientConfig),
    /// A request to host a new network.
    Host(NetworkHostConfig),
}

impl NetworkRequest {
    fn medium(&self) -> ConnectionMedium {
        match self {
            NetworkRequest::Client(config) => match config {
                NetworkClientConfig::WifiDirect { .. } => {
                    ConnectionMedium::WifiDirect { network_role: NetworkRole::Client }
                }
            },
            NetworkRequest::Host(config) => match config {
                NetworkHostConfig::WifiDirect { .. } => {
                    ConnectionMedium::WifiDirect { network_role: NetworkRole::Host }
                }
            },
        }
    }
}

impl AdhocNetworkManager {
    /// Creates a new `AdhocNetworkManager`.
    pub(in crate::connection::endpoint) fn new(
        medium_manager: Arc<dyn MediumManager>,
        protocol_impl: Arc<dyn CommunicationProtocolImpl>,
    ) -> Self {
        let (incoming_connection_sender, incoming_connection_receiver) = mpsc::channel(64);
        Self {
            medium_manager,
            protocol_impl,
            network_context: None,
            handle_count: 0,
            active_network_request_sender: Default::default(),
            incoming_connection_sender,
            incoming_connection_receiver: Some(incoming_connection_receiver),
        }
    }

    /// Returns the currently active network, if any.
    #[allow(unused)]
    pub(in crate::connection::endpoint) fn network(
        &self,
    ) -> Option<Arc<AsyncMutex<Box<dyn Network>>>> {
        self.network_context.as_ref().map(|ctx| ctx.network.clone())
    }

    pub(in crate::connection::endpoint) fn incoming_connection_receiver(
        &mut self,
    ) -> Result<mpsc::Receiver<(ConnectionMedium, IncomingConnectionReceiver)>, AlreadySubscribed>
    {
        self.incoming_connection_receiver.take().ok_or(AlreadySubscribed {})
    }

    /// Requests access to the ad-hoc network.
    ///
    /// If a network is not already active, a new one will be created based on the provided
    /// `request`. If a network is already active, this method returns an error.
    ///
    /// # Arguments
    ///
    /// * `manager`: The shared `AdhocNetworkManager` instance.
    /// * `request`: The configuration for either hosting or joining a network.
    ///
    /// # Returns
    ///
    /// A `Result` containing the `AdhocNetworkHandle` or a `MediumError` if the request fails
    /// or a network is already active.
    #[allow(unused)]
    pub(in crate::connection::endpoint) async fn request_network(
        manager: Arc<AsyncMutex<Self>>,
        request: NetworkRequest,
        cancellation_token: CancellationToken,
    ) -> Result<AdhocNetworkHandle, MediumError> {
        let mut lock = manager.lock().await;

        if lock.network_context.is_some() {
            return Err(MediumError::InvalidState);
        }

        let network_result = match &request {
            NetworkRequest::Client(config) => {
                lock.medium_manager.join_network(config.clone(), cancellation_token).await
            }
            NetworkRequest::Host(config) => {
                lock.medium_manager.host_network(config.clone(), cancellation_token).await
            }
        };

        match network_result {
            Ok(network) => {
                let network = Arc::new(AsyncMutex::new(network));
                lock.active_network_request_sender.send_modify(|m| *m = Some(request.clone()));
                let network_context = Arc::new(NetworkContext {
                    network,
                    request,
                    server: Default::default(),
                    protocol_impl: lock.protocol_impl.clone(),
                    incoming_connection_sender: lock.incoming_connection_sender.clone(),
                });
                lock.network_context = Some(network_context.clone());
                lock.handle_count += 1;

                let (tx, rx) = oneshot::channel();
                let manager_clone = manager.clone();
                #[allow(clippy::let_underscore_future)]
                let _ = tokio::spawn(async move {
                    let _ = rx.await;
                    Self::decrement_handle_count(manager_clone).await;
                });

                Ok(AdhocNetworkHandle { network_context, _drop_notifier: tx })
            }
            Err(e) => Err(e),
        }
    }

    /// Requests access to an already existing ad-hoc network.
    ///
    /// # Arguments
    ///
    /// * `manager`: The shared `AdhocNetworkManager` instance.
    ///
    /// # Returns
    ///
    /// An `Option` containing the `AdhocNetworkHandle` if a network is active, or `None` otherwise.
    #[allow(unused)]
    pub(in crate::connection::endpoint) async fn request_existing_network(
        manager: Arc<AsyncMutex<Self>>,
    ) -> Option<AdhocNetworkHandle> {
        let mut lock = manager.lock().await;
        let network_context = lock.network_context.as_ref()?.clone();
        lock.handle_count += 1;
        let (tx, rx) = oneshot::channel();

        let manager_clone = manager.clone();
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            let _ = rx.await;
            Self::decrement_handle_count(manager_clone).await;
        });

        Some(AdhocNetworkHandle { network_context, _drop_notifier: tx })
    }

    async fn decrement_handle_count(manager: Arc<AsyncMutex<Self>>) {
        let mut lock = manager.lock().await;
        lock.handle_count -= 1;
        if lock.handle_count == 0 {
            if let Some(network_context) = lock.network_context.take() {
                lock.active_network_request_sender.send_modify(|m| *m = None);
                if let Some(mut server) = network_context.server.lock().await.take() {
                    server.teardown().await;
                }
                let mut network = network_context.network.lock().await;
                network.teardown().await;
            }
        }
    }
}
