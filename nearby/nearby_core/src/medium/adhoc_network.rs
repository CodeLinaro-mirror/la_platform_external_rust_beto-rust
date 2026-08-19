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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

mod handles;
pub mod manager;

pub use manager::AdhocNetworkManagerImpl;

use crate::medium::{
    ConnectionMedium, DefaultIncomingConnectionListener, IncomingConnectionListener, MediumError,
    Network, NetworkRole, ServerSocket,
};

use async_trait::async_trait;
use log::warn;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::IOContext;

/// Credentials for connecting to an ad-hoc Wi-Fi network.
#[derive(Clone, PartialEq, Eq)]
pub enum AdhocWifiCredentials {
    WifiDirect { ssid: String, password: String, frequency: u32 },
    WifiAware { service_name: String, password: Option<String>, port: u16 },
}

impl std::fmt::Debug for AdhocWifiCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WifiDirect { ssid, password: _, frequency } => f
                .debug_struct("WifiDirect")
                .field("ssid", ssid)
                .field("password", &"[REDACTED]")
                .field("frequency", frequency)
                .finish(),
            Self::WifiAware { service_name, password, port } => f
                .debug_struct("WifiAware")
                .field("service_name", service_name)
                .field("password", &password.as_ref().map(|_| "[REDACTED]"))
                .field("port", port)
                .finish(),
        }
    }
}

#[derive(Clone)]
pub struct AdhocNetworkHandle {
    pub(crate) network_context: Arc<NetworkContext>,
}

pub(super) const SERVER_SOCKET_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

fn start_timeout_task(active_sender: watch::Sender<bool>) -> JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(SERVER_SOCKET_TIMEOUT).await;
        let _ = active_sender.send(false);
    })
}

impl std::fmt::Debug for AdhocNetworkHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdhocNetworkHandle").field("medium", &self.medium()).finish()
    }
}

impl AdhocNetworkHandle {
    #[allow(dead_code)]
    pub fn network(&self) -> Arc<AsyncMutex<Box<dyn Network>>> {
        self.network_context.network.clone()
    }

    #[allow(dead_code)]
    pub fn request(&self) -> Option<&NetworkRequest> {
        self.network_context.request.as_ref()
    }

    pub fn medium(&self) -> ConnectionMedium {
        match &self.network_context.request {
            Some(request) => request.medium(),
            None => ConnectionMedium::WifiAware,
        }
    }

    /// Returns the associated `IOContext`.
    #[allow(dead_code)]
    pub fn io_context(&self) -> &IOContext {
        &self.network_context.io_context
    }

    #[allow(dead_code)]
    pub async fn host_server(&self) -> Result<SocketAddr, MediumError> {
        let mut server_lock = self.network_context.server.lock().await;
        if let Some(socket_info) = &mut *server_lock {
            socket_info.active_state_update_task.abort();
            let _ = socket_info.active_state_sender.send(true);
            socket_info.active_state_update_task =
                start_timeout_task(socket_info.active_state_sender.clone());
            Ok(socket_info.socket_addr)
        } else {
            let mut network = self.network_context.network.lock().await;
            network.wait_for_connection().await?;
            let socket = if let Some(socket) = network.take_bound_socket() {
                socket
            } else {
                let local_addr = network.network_info().get_socket_address(0);
                self.network_context
                    .io_context
                    .network_io()
                    .bind_udp_socket(local_addr)
                    .map_err(|e| MediumError::ConnectionFailed(e.to_string()))?
            };

            let local_addr =
                socket.local_addr().map_err(|e| MediumError::ConnectionFailed(e.to_string()))?;
            let (active_state_sender, active_state) = watch::channel(true);
            let handle = start_timeout_task(active_state_sender.clone());

            let listener: Box<dyn IncomingConnectionListener> =
                Box::new(AdhocIncomingConnectionListener {
                    inner: DefaultIncomingConnectionListener {
                        server_socket: Some(ServerSocket::Udp(socket)),
                        medium: self.medium(),
                        active_state,
                    },
                    _network_context: self.network_context.clone(),
                });

            if self.network_context.incoming_connection_sender.send(listener).await.is_err() {
                warn!("Failed to pass incoming connection receiver to channel manager.");
            }

            *server_lock = Some(SocketInfo {
                socket_addr: local_addr,
                active_state_sender,
                active_state_update_task: handle,
            });
            Ok(local_addr)
        }
    }
}

struct AdhocIncomingConnectionListener {
    inner: DefaultIncomingConnectionListener,
    _network_context: Arc<NetworkContext>,
}

#[async_trait]
impl IncomingConnectionListener for AdhocIncomingConnectionListener {
    fn take_server_socket(&mut self) -> Option<ServerSocket> {
        self.inner.take_server_socket()
    }
    fn medium(&self) -> ConnectionMedium {
        self.inner.medium()
    }
    fn active_state(&self) -> watch::Receiver<bool> {
        self.inner.active_state()
    }
    async fn stop(&mut self) {
        self.inner.stop().await;
    }
}

/// Manages the lifecycle of a shared ad-hoc network.
#[async_trait]
#[cfg_attr(test, mockall::automock)]
pub trait AdhocNetworkManager: Send + Sync {
    /// Returns the current state of the ad-hoc network.
    #[allow(unused)]
    async fn state(&self) -> AdhocNetworkState;

    /// Requests access to the ad-hoc network.
    async fn request_network(
        &self,
        request: NetworkRequest,
        cancellation_token: CancellationToken,
    ) -> Result<AdhocNetworkHandle, MediumError>;

    /// Requests access to an already existing ad-hoc network.
    async fn request_existing_wfd_network(&self) -> Option<AdhocNetworkHandle>;

    /// Starts Wi-Fi Aware publishing.
    #[allow(dead_code)]
    async fn start_wifi_aware_publishing(
        &self,
        config: wifi_aware::WifiAwarePublishConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn wifi_aware::WifiAwarePublishHandle>, MediumError>;

    /// Starts Wi-Fi Aware subscribing.
    #[allow(dead_code)]
    async fn start_wifi_aware_subscribing(
        &self,
        config: wifi_aware::WifiAwareSubscribeConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn wifi_aware::WifiAwareSubscribeHandle>, MediumError>;

    /// Returns the lock to synchronize ad-hoc wifi operations.
    fn adhoc_wifi_lock(&self) -> Arc<AsyncMutex<()>>;
}

pub(crate) struct NetworkContext {
    pub(crate) network: Arc<AsyncMutex<Box<dyn Network>>>,
    pub(crate) request: Option<NetworkRequest>,
    pub(crate) server: Arc<AsyncMutex<Option<SocketInfo>>>,
    pub(crate) incoming_connection_sender: mpsc::Sender<Box<dyn IncomingConnectionListener>>,
    pub(crate) io_context: IOContext,
}

impl Drop for NetworkContext {
    fn drop(&mut self) {
        let network = self.network.clone();
        let server = self.server.clone();
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            if let Some(socket_info) = server.lock().await.take() {
                socket_info.active_state_update_task.abort();
                let _ = socket_info.active_state_sender.send(false);
            }
            let mut network = network.lock().await;
            network.teardown().await;
        });
    }
}

pub(crate) struct SocketInfo {
    pub(crate) socket_addr: SocketAddr,
    pub(crate) active_state_sender: watch::Sender<bool>,
    pub(crate) active_state_update_task: JoinHandle<()>,
}

/// Specifies the type of network request.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, PartialEq)]
#[allow(clippy::enum_variant_names)]
pub enum NetworkRequest {
    WifiDirectHost {
        ssid: String,
        password: String,
        frequency: Option<u32>,
    },
    WifiDirectClient {
        ssid: String,
        password: String,
        frequency: u32,
    },
    WifiAwareDataPathInitiator {
        peer_handle: wifi_aware::WifiAwarePeer,
        service_name: String,
        password: Option<String>,
        port: u16,
    },
    #[allow(dead_code)]
    WifiAwareDataPathResponder {
        service_name: String,
        password: Option<String>,
        port: u16,
    },
}

impl std::fmt::Debug for NetworkRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WifiDirectHost { ssid, password: _, frequency } => f
                .debug_struct("WifiDirectHost")
                .field("ssid", ssid)
                .field("password", &"[REDACTED]")
                .field("frequency", frequency)
                .finish(),
            Self::WifiDirectClient { ssid, password: _, frequency } => f
                .debug_struct("WifiDirectClient")
                .field("ssid", ssid)
                .field("password", &"[REDACTED]")
                .field("frequency", frequency)
                .finish(),
            Self::WifiAwareDataPathInitiator { peer_handle, service_name, password, port } => f
                .debug_struct("WifiAwareDataPathInitiator")
                .field("peer_handle", peer_handle)
                .field("service_name", service_name)
                .field("password", &password.as_ref().map(|_| "[REDACTED]"))
                .field("port", port)
                .finish(),
            Self::WifiAwareDataPathResponder { service_name, password, port } => f
                .debug_struct("WifiAwareDataPathResponder")
                .field("service_name", service_name)
                .field("password", &password.as_ref().map(|_| "[REDACTED]"))
                .field("port", port)
                .finish(),
        }
    }
}

impl NetworkRequest {
    pub fn medium(&self) -> ConnectionMedium {
        match self {
            NetworkRequest::WifiDirectHost { .. } => {
                ConnectionMedium::WifiDirect { network_role: NetworkRole::Host }
            }
            NetworkRequest::WifiDirectClient { .. } => {
                ConnectionMedium::WifiDirect { network_role: NetworkRole::Client }
            }
            NetworkRequest::WifiAwareDataPathInitiator { .. }
            | NetworkRequest::WifiAwareDataPathResponder { .. } => ConnectionMedium::WifiAware,
        }
    }

    pub fn credentials(&self) -> AdhocWifiCredentials {
        match self {
            NetworkRequest::WifiDirectHost { ssid, password, frequency } => {
                AdhocWifiCredentials::WifiDirect {
                    ssid: ssid.clone(),
                    password: password.clone(),
                    frequency: frequency.unwrap_or(0),
                }
            }
            NetworkRequest::WifiDirectClient { ssid, password, frequency } => {
                AdhocWifiCredentials::WifiDirect {
                    ssid: ssid.clone(),
                    password: password.clone(),
                    frequency: *frequency,
                }
            }
            NetworkRequest::WifiAwareDataPathInitiator { service_name, password, port, .. } => {
                AdhocWifiCredentials::WifiAware {
                    service_name: service_name.clone(),
                    password: password.clone(),
                    port: *port,
                }
            }
            NetworkRequest::WifiAwareDataPathResponder { service_name, password, port } => {
                AdhocWifiCredentials::WifiAware {
                    service_name: service_name.clone(),
                    password: password.clone(),
                    port: *port,
                }
            }
        }
    }
}

/// The current state of the ad-hoc network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdhocNetworkState {
    None,
    WifiAwareActive { is_publishing: bool, is_subscribing: bool, is_connected: bool },
    WifiDirectActive { is_group_owner: bool },
}
