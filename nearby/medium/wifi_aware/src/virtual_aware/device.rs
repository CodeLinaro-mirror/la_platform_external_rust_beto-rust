// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use super::{
    ConnectionRequest, PublishState, SubscribeState, VirtualWifiAwareDevice,
    VirtualWifiAwareDeviceState,
};
use crate::{
    WifiAwareConnection, WifiAwareConnectionConfig, WifiAwareError, WifiAwareMedium,
    WifiAwareNetworkInfo, WifiAwarePeer, WifiAwarePublishConfig, WifiAwarePublishHandle,
    WifiAwareSubscribeConfig, WifiAwareSubscribeHandle,
};
use async_trait::async_trait;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

/// Simulated active NDP connection.
#[derive(Clone, Debug)]
pub struct VirtualWifiAwareConnection {
    /// Connection config used to establish this link.
    pub config: WifiAwareConnectionConfig,
    /// Network metadata for this connection.
    pub network_info: WifiAwareNetworkInfo,
}

#[async_trait]
impl WifiAwareConnection for VirtualWifiAwareConnection {
    fn connection_config(&self) -> &WifiAwareConnectionConfig {
        &self.config
    }

    fn network_info(&self) -> &WifiAwareNetworkInfo {
        &self.network_info
    }

    async fn disconnect(self: Box<Self>) -> Result<(), WifiAwareError> {
        Ok(())
    }
}

/// Simulated publish session handle.
pub struct VirtualWifiAwarePublishHandle {
    pub(super) service_name: String,
    pub(super) device_state: Arc<Mutex<VirtualWifiAwareDeviceState>>,
    pub(super) state_tx: Arc<Mutex<watch::Sender<VirtualWifiAwareDeviceState>>>,
    pub(super) incoming_rx: Mutex<Option<mpsc::Receiver<Box<dyn WifiAwareConnection>>>>,
}

#[async_trait]
impl WifiAwarePublishHandle for VirtualWifiAwarePublishHandle {
    fn incoming_connections(
        &mut self,
    ) -> Result<mpsc::Receiver<Box<dyn WifiAwareConnection>>, WifiAwareError> {
        self.incoming_rx.lock().unwrap().take().ok_or(WifiAwareError::NotAvailable)
    }

    async fn stop_publishing(self: Box<Self>) -> Result<(), WifiAwareError> {
        let mut state = self.device_state.lock().unwrap();
        let _ = state.publishes.remove(&self.service_name);
        let _ = self.state_tx.lock().unwrap().send(state.clone());
        Ok(())
    }
}

/// Simulated subscribe session handle.
pub struct VirtualWifiAwareSubscribeHandle {
    pub(super) service_name: String,
    pub(super) device_state: Arc<Mutex<VirtualWifiAwareDeviceState>>,
    pub(super) state_tx: Arc<Mutex<watch::Sender<VirtualWifiAwareDeviceState>>>,
    pub(super) discovered_rx: Mutex<Option<mpsc::Receiver<WifiAwarePeer>>>,
}

#[async_trait]
impl WifiAwareSubscribeHandle for VirtualWifiAwareSubscribeHandle {
    fn discovered_peers(&mut self) -> Result<mpsc::Receiver<WifiAwarePeer>, WifiAwareError> {
        self.discovered_rx.lock().unwrap().take().ok_or(WifiAwareError::NotAvailable)
    }

    async fn stop_subscribing(self: Box<Self>) -> Result<(), WifiAwareError> {
        let mut state = self.device_state.lock().unwrap();
        let _ = state.subscribes.remove(&self.service_name);
        let _ = self.state_tx.lock().unwrap().send(state.clone());
        Ok(())
    }
}

/// Virtual implementation of `WifiAwareMedium` representing a single device.
#[derive(Clone, Debug)]
pub struct VirtualWifiAwareMedium {
    id: u64,
    local_ip: Arc<Mutex<Option<IpAddr>>>,
    state_tx: Arc<Mutex<watch::Sender<VirtualWifiAwareDeviceState>>>,
    state_rx: watch::Receiver<VirtualWifiAwareDeviceState>,
    shared_state: Arc<Mutex<VirtualWifiAwareDeviceState>>,
}

impl VirtualWifiAwareMedium {
    /// Creates a new `VirtualWifiAwareMedium` instance.
    pub fn new(id: u64) -> Self {
        let (state_tx, state_rx) = watch::channel(VirtualWifiAwareDeviceState::default());
        Self {
            id,
            local_ip: Arc::new(Mutex::new(None)),
            state_tx: Arc::new(Mutex::new(state_tx)),
            state_rx,
            shared_state: Arc::new(Mutex::new(VirtualWifiAwareDeviceState::default())),
        }
    }
}

impl VirtualWifiAwareDevice for VirtualWifiAwareMedium {
    fn id(&self) -> u64 {
        self.id
    }

    fn local_ip(&self) -> IpAddr {
        self.local_ip
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 1)))
    }

    fn set_ip(&self, ip: IpAddr) {
        *self.local_ip.lock().unwrap_or_else(|e| e.into_inner()) = Some(ip);
    }

    fn state_rx(&self) -> watch::Receiver<VirtualWifiAwareDeviceState> {
        self.state_rx.clone()
    }

    fn clear_connection_requests(&self) {
        let mut state = self.shared_state.lock().unwrap();
        state.connection_requests.clear();
        let _ = self.state_tx.lock().unwrap().send(state.clone());
    }
}

#[async_trait]
impl WifiAwareMedium for VirtualWifiAwareMedium {
    async fn start_publishing(
        &mut self,
        config: WifiAwarePublishConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<Box<dyn WifiAwarePublishHandle>, WifiAwareError> {
        let (conn_tx, conn_rx) = mpsc::channel(100);
        let mut state = self.shared_state.lock().unwrap();

        let connection_config = Some(WifiAwareConnectionConfig {
            password: config.password.clone(),
            port: config.port.unwrap_or(0),
            pairing_config: config.pairing_config.clone(),
        });
        let publish = PublishState {
            service_name: config.service_name.clone(),
            service_info: config.service_info,
            port: config.port,
            connection_config,
            connection_tx: conn_tx,
        };

        let _ = state.publishes.insert(config.service_name.clone(), publish);
        let _ = self.state_tx.lock().unwrap().send(state.clone());

        Ok(Box::new(VirtualWifiAwarePublishHandle {
            service_name: config.service_name,
            device_state: self.shared_state.clone(),
            state_tx: self.state_tx.clone(),
            incoming_rx: Mutex::new(Some(conn_rx)),
        }))
    }

    async fn start_subscribing(
        &mut self,
        config: WifiAwareSubscribeConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<Box<dyn WifiAwareSubscribeHandle>, WifiAwareError> {
        let (peer_tx, peer_rx) = mpsc::channel(100);
        let mut state = self.shared_state.lock().unwrap();

        let subscribe = SubscribeState { service_name: config.service_name.clone(), peer_tx };

        let _ = state.subscribes.insert(config.service_name.clone(), subscribe);
        let _ = self.state_tx.lock().unwrap().send(state.clone());

        Ok(Box::new(VirtualWifiAwareSubscribeHandle {
            service_name: config.service_name,
            device_state: self.shared_state.clone(),
            state_tx: self.state_tx.clone(),
            discovered_rx: Mutex::new(Some(peer_rx)),
        }))
    }

    async fn connect_to_publisher(
        &mut self,
        peer: &WifiAwarePeer,
        config: WifiAwareConnectionConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<Box<dyn WifiAwareConnection>, WifiAwareError> {
        let (resp_tx, mut resp_rx) = mpsc::channel(1);

        {
            let mut state = self.shared_state.lock().unwrap();
            state.connection_requests.push(ConnectionRequest {
                peer_handle_id: peer.peer_handle_id,
                port: config.port,
                config,
                response_tx: resp_tx,
            });
            let _ = self.state_tx.lock().unwrap().send(state.clone());
        }

        resp_rx.recv().await.ok_or(WifiAwareError::OperationCancelled)?
    }

    async fn shutdown(&mut self) -> Result<(), WifiAwareError> {
        let mut state = self.shared_state.lock().unwrap();
        state.publishes.clear();
        state.subscribes.clear();
        state.connection_requests.clear();
        let _ = self.state_tx.lock().unwrap().send(state.clone());
        Ok(())
    }
}
