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

use crate::medium::manager::wifi::WifiMediumApi;
use crate::medium::{MediumError, Network, NetworkInfo, NetworkRole, NetworkType};
use async_trait::async_trait;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::{IOContext, UdpSocket};
use wifi_direct::{WifiDirectGroupCreateResult, WifiDirectGroupToken};

// Struct to wrap the WifiDirectGroup from the wifi_direct crate
#[derive(Debug)]
pub(super) struct WifiDirectGroupHandle {
    pub(super) group: WifiDirectGroupCreateResult,
    pub(super) wifi_medium_api: Arc<AsyncMutex<WifiMediumApi>>,
    pub(super) io_context: IOContext,
}

#[async_trait]
impl Network for WifiDirectGroupHandle {
    fn network_info(&self) -> NetworkInfo {
        NetworkInfo {
            network_type: NetworkType::WifiDirect,
            network_role: NetworkRole::Host,
            ip_address: self.group.owner_ip_addr,
            scope_id: Some(self.group.scope_id as u32),
        }
    }

    fn create_udp_socket(&self, port: u16) -> std::io::Result<Arc<dyn UdpSocket>> {
        let addr = match self.group.owner_ip_addr {
            IpAddr::V6(ip) => {
                SocketAddr::V6(std::net::SocketAddrV6::new(ip, port, 0, self.group.scope_id as u32))
            }
            IpAddr::V4(ip) => SocketAddr::new(IpAddr::V4(ip), port),
        };
        self.io_context.network_io().bind_udp_socket(addr)
    }

    async fn teardown(&mut self) {
        let api = self.wifi_medium_api.lock().await;
        if let Err(e) = api.remove_wifi_direct_connection(self.group.group_token).await {
            log::error!("Failed to remove WifiDirect group: {e:?}");
        }
    }
}

// Struct to wrap the WifiDirectGroup for the client side
#[derive(Debug)]
pub(super) struct WifiDirectClientHandle {
    pub(super) wifi_medium_api: Arc<AsyncMutex<WifiMediumApi>>,
    pub(super) local_ip_addr: IpAddr,
    pub(super) scope_id: u16,
    pub(super) group_token: WifiDirectGroupToken,
    pub(super) io_context: IOContext,
}

#[async_trait]
impl Network for WifiDirectClientHandle {
    fn network_info(&self) -> NetworkInfo {
        NetworkInfo {
            network_type: NetworkType::WifiDirect,
            network_role: NetworkRole::Client,
            ip_address: self.local_ip_addr,
            scope_id: Some(self.scope_id as u32),
        }
    }

    fn create_udp_socket(&self, port: u16) -> std::io::Result<Arc<dyn UdpSocket>> {
        let addr = match self.local_ip_addr {
            IpAddr::V6(ip) => {
                SocketAddr::V6(std::net::SocketAddrV6::new(ip, port, 0, self.scope_id as u32))
            }
            IpAddr::V4(ip) => SocketAddr::new(IpAddr::V4(ip), port),
        };
        self.io_context.network_io().bind_udp_socket(addr)
    }

    async fn teardown(&mut self) {
        let api = self.wifi_medium_api.lock().await;
        // TODO: Use the correct group token.
        if let Err(e) = api.remove_wifi_direct_connection(self.group_token).await {
            log::error!("Failed to disconnect from WifiDirect group: {e:?}");
        }
    }
}

pub(super) struct WifiAwareNetworkHandle {
    pub(super) connection: Option<Box<dyn wifi_aware::WifiAwareConnection>>,
    pub(super) publish_handle: Option<Box<dyn wifi_aware::WifiAwarePublishHandle>>,
    pub(super) subscribe_handle: Option<Box<dyn wifi_aware::WifiAwareSubscribeHandle>>,
    pub(super) role: NetworkRole,
    pub(super) io_context: IOContext,
    pub(super) cancellation_token: CancellationToken,
}

impl std::fmt::Debug for WifiAwareNetworkHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WifiAwareNetworkHandle")
            .field("connection", &self.connection)
            .field(
                "publish_handle",
                &self.publish_handle.as_ref().map(|_| "WifiAwarePublishHandle"),
            )
            .field(
                "subscribe_handle",
                &self.subscribe_handle.as_ref().map(|_| "WifiAwareSubscribeHandle"),
            )
            .field("role", &self.role)
            .finish()
    }
}

#[async_trait]
impl Network for WifiAwareNetworkHandle {
    fn network_info(&self) -> NetworkInfo {
        if let Some(conn) = &self.connection {
            let info = conn.network_info();
            NetworkInfo {
                network_type: NetworkType::WifiAware,
                network_role: self.role,
                ip_address: info.local_ip_address,
                scope_id: Some(info.interface_index),
            }
        } else {
            NetworkInfo {
                network_type: NetworkType::WifiAware,
                network_role: self.role,
                ip_address: IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
                scope_id: None,
            }
        }
    }

    fn create_udp_socket(&self, port: u16) -> std::io::Result<Arc<dyn UdpSocket>> {
        let net_info = self.network_info();
        let addr = match net_info.ip_address {
            IpAddr::V6(ip) => SocketAddr::V6(std::net::SocketAddrV6::new(
                ip,
                port,
                0,
                net_info.scope_id.unwrap_or(0),
            )),
            IpAddr::V4(ip) => SocketAddr::new(IpAddr::V4(ip), port),
        };
        self.io_context.network_io().bind_udp_socket(addr)
    }

    fn take_bound_socket(&mut self) -> Option<Arc<dyn UdpSocket>> {
        None
    }

    async fn wait_for_connection(&mut self) -> Result<(), MediumError> {
        if self.connection.is_some() {
            return Ok(());
        }
        if let Some(publish_handle) = &mut self.publish_handle {
            let mut rx = publish_handle.incoming_connections().map_err(|e| {
                MediumError::InternalError(format!(
                    "Failed to listen for WifiAware connections: {e:?}"
                ))
            })?;
            tokio::select! {
                _ = self.cancellation_token.cancelled() => {
                    return Err(MediumError::ConnectionFailed("Cancelled".to_string()));
                }
                res = rx.recv() => {
                    if let Some(conn) = res {
                        self.connection = Some(conn);
                        return Ok(());
                    } else {
                        return Err(MediumError::ConnectionFailed("Channel closed".to_string()));
                    }
                }
            }
        }
        Err(MediumError::InvalidState)
    }

    fn peer_socket_address(&self) -> Option<SocketAddr> {
        self.connection.as_ref().map(|c| {
            let info = c.network_info();
            match info.peer_ip_address {
                IpAddr::V4(ip) => SocketAddr::new(IpAddr::V4(ip), info.port),
                IpAddr::V6(ip) => SocketAddr::V6(std::net::SocketAddrV6::new(
                    ip,
                    info.port,
                    0,
                    info.interface_index,
                )),
            }
        })
    }

    async fn teardown(&mut self) {
        if let Some(conn) = self.connection.take() {
            if let Err(e) = conn.disconnect().await {
                log::error!("Failed to disconnect WifiAware connection: {e:?}");
            }
        }
        if let Some(handle) = self.publish_handle.take() {
            if let Err(e) = handle.stop_publishing().await {
                log::error!("Failed to stop WifiAware publishing: {e:?}");
            }
        }
        if let Some(handle) = self.subscribe_handle.take() {
            if let Err(e) = handle.stop_subscribing().await {
                log::error!("Failed to stop WifiAware subscribing: {e:?}");
            }
        }
    }
}
