#![cfg(any(test, feature = "test-util"))]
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
//
//
use crate::connection::CommunicationProtocol;
use crate::medium::{
    BroadcastMedium, BroadcastMediumRequest, BroadcastPriority, BroadcastingActiveSockets,
    BroadcastingNetwork, ConnectionServerId, ConnectionServerInfo, ConnectionServerType,
    MediumCapability, MediumConnectionRequest, MediumError, MediumManager, MediumManagerExt,
    MediumScanPriority, Network, NetworkClientConfig, NetworkHostConfig, NetworkInfo, NetworkRole,
    NetworkType, PhysicalSocket, ScanEvent, ScanMedium,
};
use crate::{AlreadySubscribed, UserResolvableError};
use async_trait::async_trait;
use mdns::api::{
    MdnsDiscoveryError, MdnsDiscoveryEvent, MdnsDiscoveryHandle, MdnsDiscoveryRequest,
    MdnsRegistrationError, MdnsRegistrationHandle, MdnsRegistrationRequest,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::{mpsc, oneshot, watch, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;
struct FakeMediumManagerInner {
    last_func_calls: Vec<MediumManagerFuncCall>,
    start_mdns_discovery_results: Vec<Result<Box<dyn MdnsDiscoveryHandle>, MdnsDiscoveryError>>,
    start_mdns_registration_results:
        Vec<Result<Box<dyn MdnsRegistrationHandle>, MdnsRegistrationError>>,
    connect_results: Vec<Result<Box<dyn PhysicalSocket>, MediumError>>,
    connect_results_by_id: HashMap<Vec<u8>, Result<Box<dyn PhysicalSocket>, MediumError>>,
    host_network_results: Vec<Result<Box<dyn Network>, MediumError>>,
    join_network_results: Vec<Result<Box<dyn Network>, MediumError>>,
    discovered_devices_tx: mpsc::Sender<ScanEvent>,
    hosted_networks: Vec<NetworkInfo>,
    broadcasting_networks_receiver: Option<mpsc::Receiver<BroadcastingNetwork>>,
    active_server_sockets_receiver: Option<mpsc::Receiver<BroadcastingActiveSockets>>,
    connect_gate: Option<oneshot::Receiver<()>>,
    select_optimal_wifi_frequency_results: Vec<Result<u32, MediumError>>,
    available_wifi_mediums: Vec<NetworkType>,
    available_wifi_frequencies: Vec<u32>,
    connected_ap_frequency: Option<u32>,
    custom_capabilities: Option<Vec<MediumCapability>>,
}
#[derive(Debug, Clone)]
pub enum MediumManagerFuncCall {
    UpdateBroadcast {
        priority: BroadcastPriority,
        requests: Vec<BroadcastMediumRequest>,
    },
    UpdateConnectionServer {
        server_configs: HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>,
    },
    UpdateScan {
        priority: MediumScanPriority,
        mediums: HashSet<ScanMedium>,
    },
    StartMdnsDiscovery {
        request: MdnsDiscoveryRequest,
    },
    StopMdnsDiscovery,
    StartMdnsRegistration {
        request: MdnsRegistrationRequest,
    },
    StopMdnsRegistration,
    Connect {
        connection_request: MediumConnectionRequest,
    },
    HostNetwork {
        config: NetworkHostConfig,
    },
    JoinNetwork {
        config: NetworkClientConfig,
    },
    BroadcastingNetworks,
    ActiveServerSocket,
}
#[derive(Clone)]
pub struct FakeMediumManager {
    inner: Arc<Mutex<FakeMediumManagerInner>>,
    discovered_devices_rx: Arc<AsyncMutex<mpsc::Receiver<ScanEvent>>>,
}
impl FakeMediumManager {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(100);
        Self {
            inner: Arc::new(Mutex::new(FakeMediumManagerInner {
                last_func_calls: vec![],
                start_mdns_discovery_results: vec![],
                start_mdns_registration_results: vec![],
                connect_results: vec![],
                connect_results_by_id: HashMap::new(),
                host_network_results: vec![],
                join_network_results: vec![],
                discovered_devices_tx: tx,
                hosted_networks: vec![],
                broadcasting_networks_receiver: None,
                active_server_sockets_receiver: None,
                connect_gate: None,
                select_optimal_wifi_frequency_results: vec![],
                available_wifi_mediums: vec![],
                available_wifi_frequencies: vec![],
                connected_ap_frequency: None,
                custom_capabilities: None,
            })),
            discovered_devices_rx: Arc::new(AsyncMutex::new(rx)),
        }
    }
    pub fn reset(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.clear();
        inner.start_mdns_discovery_results.clear();
        inner.start_mdns_registration_results.clear();
        inner.connect_results.clear();
        inner.connect_results_by_id.clear();
        inner.host_network_results.clear();
        inner.join_network_results.clear();
        let (tx, rx) = mpsc::channel(100);
        inner.discovered_devices_tx = tx;
        let mut rx_lock =
            self.discovered_devices_rx.try_lock().expect("Reset called while scanning?");
        *rx_lock = rx;
        inner.hosted_networks.clear();
        inner.broadcasting_networks_receiver = None;
        inner.active_server_sockets_receiver = None;
        inner.connect_gate = None;
        inner.select_optimal_wifi_frequency_results.clear();
        inner.available_wifi_mediums.clear();
        inner.available_wifi_frequencies.clear();
        inner.connected_ap_frequency = None;
        inner.custom_capabilities = None;
    }
    pub fn inject_scan_event(&self, event: ScanEvent) {
        let tx = self.inner.lock().unwrap().discovered_devices_tx.clone();
        let _ = tx.try_send(event);
    }
    pub fn set_connect_result_for_id(
        &self,
        id: Vec<u8>,
        result: Result<Box<dyn PhysicalSocket>, MediumError>,
    ) {
        self.inner.lock().unwrap().connect_results_by_id.insert(id, result);
    }
    pub fn get_hosted_networks(&self) -> Vec<NetworkInfo> {
        self.inner.lock().unwrap().hosted_networks.clone()
    }
    pub fn call_log(&self) -> Vec<MediumManagerFuncCall> {
        let mut inner = self.inner.lock().unwrap();
        std::mem::take(&mut inner.last_func_calls)
    }
    pub fn last_func_call(&self) -> Option<MediumManagerFuncCall> {
        self.inner.lock().unwrap().last_func_calls.pop()
    }
    pub fn set_start_mdns_discovery_result(
        &self,
        result: Result<Box<dyn MdnsDiscoveryHandle>, MdnsDiscoveryError>,
    ) {
        self.inner.lock().unwrap().start_mdns_discovery_results.push(result);
    }
    pub fn set_start_mdns_registration_result(
        &self,
        result: Result<Box<dyn MdnsRegistrationHandle>, MdnsRegistrationError>,
    ) {
        self.inner.lock().unwrap().start_mdns_registration_results.push(result);
    }
    pub fn set_connect_result(&self, result: Result<Box<dyn PhysicalSocket>, MediumError>) {
        self.inner.lock().unwrap().connect_results.push(result);
    }
    pub fn set_host_network_result(&self, result: Result<Box<dyn Network>, MediumError>) {
        self.inner.lock().unwrap().host_network_results.push(result);
    }
    pub fn set_join_network_result(&self, result: Result<Box<dyn Network>, MediumError>) {
        self.inner.lock().unwrap().join_network_results.push(result);
    }
    pub fn set_broadcasting_networks_receiver(&self, rx: mpsc::Receiver<BroadcastingNetwork>) {
        self.inner.lock().unwrap().broadcasting_networks_receiver = Some(rx);
    }
    pub fn set_active_server_sockets_receiver(
        &self,
        rx: mpsc::Receiver<BroadcastingActiveSockets>,
    ) {
        self.inner.lock().unwrap().active_server_sockets_receiver = Some(rx);
    }
    pub fn set_connect_gate(&self, rx: oneshot::Receiver<()>) {
        self.inner.lock().unwrap().connect_gate = Some(rx);
    }
    pub fn set_select_optimal_wifi_frequency_result(&self, result: Result<u32, MediumError>) {
        self.inner.lock().unwrap().select_optimal_wifi_frequency_results.push(result);
    }
    pub fn set_available_wifi_mediums(&self, mediums: Vec<NetworkType>) {
        self.inner.lock().unwrap().available_wifi_mediums = mediums;
    }
    pub fn set_available_wifi_frequencies(&self, frequencies: Vec<u32>) {
        self.inner.lock().unwrap().available_wifi_frequencies = frequencies;
    }
    pub fn set_connected_ap_frequency(&self, frequency: Option<u32>) {
        self.inner.lock().unwrap().connected_ap_frequency = frequency;
    }
    pub fn set_custom_capabilities(&self, capabilities: Vec<MediumCapability>) {
        self.inner.lock().unwrap().custom_capabilities = Some(capabilities);
    }
}
#[async_trait]
impl MediumManager for FakeMediumManager {
    async fn update_broadcast(
        &self,
        priority: BroadcastPriority,
        requests: Vec<BroadcastMediumRequest>,
    ) -> Result<(), MediumError> {
        self.inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(MediumManagerFuncCall::UpdateBroadcast { priority, requests });
        Ok(())
    }
    async fn update_connection_server(
        &self,
        server_configs: HashMap<ConnectionServerId, (CommunicationProtocol, ConnectionServerType)>,
    ) -> Result<HashMap<ConnectionServerId, ConnectionServerInfo>, MediumError> {
        self.inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(MediumManagerFuncCall::UpdateConnectionServer { server_configs });
        Ok(HashMap::new())
    }
    fn supported_broadcast_mediums(&self) -> &[BroadcastMedium] {
        &[BroadcastMedium::BleLegacy]
    }
    fn supported_connection_server_types(&self) -> &[ConnectionServerType] {
        &[]
    }
    async fn update_scan(
        &self,
        priority: MediumScanPriority,
        mediums: HashSet<ScanMedium>,
    ) -> Result<(), MediumError> {
        self.inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(MediumManagerFuncCall::UpdateScan { priority, mediums });
        Ok(())
    }
    async fn scan_event(&self) -> Option<ScanEvent> {
        let mut rx = self.discovered_devices_rx.lock().await;
        rx.recv().await
    }
    fn supported_discovery_mediums(&self) -> &[ScanMedium] {
        &[ScanMedium::Ble]
    }
    fn user_resolvable_error(&self) -> watch::Receiver<Arc<HashSet<UserResolvableError>>> {
        let (_, rx) = watch::channel(Arc::new(HashSet::new()));
        rx
    }
    async fn connect(
        &self,
        connection_request: MediumConnectionRequest,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn PhysicalSocket>, MediumError> {
        let gate = {
            let mut inner = self.inner.lock().unwrap();
            println!("[FAKE_MEDIUM] connect called with request: {connection_request:?}");
            inner.last_func_calls.push(MediumManagerFuncCall::Connect {
                connection_request: connection_request.clone(),
            });
            inner.connect_gate.take()
        };
        if let Some(gate) = gate {
            tokio::select! {
                _ = gate => {},
                _ = cancellation_token.cancelled() => return Err(MediumError::OperationCancelled),
            }
        }
        let mut inner = self.inner.lock().unwrap();
        // Try specific ID first
        let id = match &connection_request {
            MediumConnectionRequest::BleGatt { identifier } => identifier.as_bytes().to_vec(),
            MediumConnectionRequest::BleL2cap { identifier, .. } => identifier.as_bytes().to_vec(),
        };
        if let Some(result) = inner.connect_results_by_id.remove(&id) {
            return result;
        }
        inner
            .connect_results
            .pop()
            .expect("FakeMediumManager::connect called but no result configured")
    }
    async fn host_network(
        &self,
        config: NetworkHostConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<Box<dyn Network>, MediumError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(MediumManagerFuncCall::HostNetwork { config });
        let result = inner
            .host_network_results
            .pop()
            .expect("FakeMediumManager::host_network called but no result configured");
        if let Ok(ref network) = result {
            inner.hosted_networks.push(network.network_info());
        }
        result
    }
    async fn join_network(
        &self,
        config: NetworkClientConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<Box<dyn Network>, MediumError> {
        let mut inner = self.inner.lock().unwrap();
        println!("[FAKE_MEDIUM] join_network called with config: {config:?}");
        inner.last_func_calls.push(MediumManagerFuncCall::JoinNetwork { config });
        inner
            .join_network_results
            .pop()
            .expect("FakeMediumManager::join_network called but no result configured")
    }
    fn broadcasting_networks(
        &self,
    ) -> Result<mpsc::Receiver<BroadcastingNetwork>, AlreadySubscribed> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(MediumManagerFuncCall::BroadcastingNetworks);
        if let Some(rx) = inner.broadcasting_networks_receiver.take() {
            Ok(rx)
        } else {
            // Return a dummy receiver to avoid panic if not configured
            let (_, rx) = mpsc::channel(1);
            Ok(rx)
        }
    }
    fn active_server_sockets(
        &self,
    ) -> Result<mpsc::Receiver<BroadcastingActiveSockets>, AlreadySubscribed> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(MediumManagerFuncCall::ActiveServerSocket);
        if let Some(rx) = inner.active_server_sockets_receiver.take() {
            Ok(rx)
        } else {
            // Return a dummy receiver to avoid panic if not configured
            let (_, rx) = mpsc::channel(1);
            Ok(rx)
        }
    }
    async fn get_available_wifi_mediums(&self) -> Result<Vec<NetworkType>, MediumError> {
        Ok(self.inner.lock().unwrap().available_wifi_mediums.clone())
    }
    async fn get_available_wifi_frequencies(
        &self,
        _network_type: NetworkType,
        _network_role: Option<NetworkRole>,
    ) -> Result<Vec<u32>, MediumError> {
        Ok(self.inner.lock().unwrap().available_wifi_frequencies.clone())
    }
    async fn select_optimal_wifi_frequency(
        &self,
        _network_type: NetworkType,
        _remote_frequencies: &[u32],
        _remote_ap_frequency: Option<u32>,
    ) -> Result<u32, MediumError> {
        self.inner.lock().unwrap().select_optimal_wifi_frequency_results.pop().unwrap_or(Ok(2412))
    }
    async fn get_connected_ap_frequency(&self) -> Result<Option<u32>, MediumError> {
        Ok(self.inner.lock().unwrap().connected_ap_frequency)
    }
}
#[async_trait]
impl MediumManagerExt for FakeMediumManager {
    async fn get_local_medium_capabilities(&self) -> Vec<MediumCapability> {
        let inner = self.inner.lock().unwrap();
        if let Some(custom) = &inner.custom_capabilities {
            return custom.clone();
        }

        // Default logic similar to real MediumManagerExt implementation
        let mut capabilities = Vec::new();
        if inner.available_wifi_mediums.contains(&NetworkType::WifiDirect) {
            capabilities.push(MediumCapability::WifiDirect {
                usable_channels: inner.available_wifi_frequencies.clone(),
                current_ap_frequency: inner.connected_ap_frequency,
            });
        }
        capabilities
    }
}
#[async_trait]
impl crate::ranging::RangingManager for FakeMediumManager {
    fn new_handle(
        &self,
        _device_unique_id: crate::discovery::DeviceUniqueId,
        _ranging_accuracy_requirement: crate::RangingAccuracyRequirement,
        _coarse_ranging_source: Option<mpsc::Receiver<crate::medium::Rssi>>,
    ) -> Box<dyn crate::ranging::RangingHandle> {
        unimplemented!()
    }
}
pub struct FakeMdnsDiscoveryHandle;
#[async_trait]
impl MdnsDiscoveryHandle for FakeMdnsDiscoveryHandle {
    fn events(&mut self) -> Result<UnboundedReceiver<MdnsDiscoveryEvent>, MdnsDiscoveryError> {
        todo!()
    }
    async fn stop_discovery(self: Box<Self>) -> Result<(), MdnsDiscoveryError> {
        todo!()
    }
}
pub struct FakeMdnsRegistrationHandle;
#[async_trait]
impl MdnsRegistrationHandle for FakeMdnsRegistrationHandle {
    async fn stop_registration(self: Box<Self>) -> Result<(), MdnsRegistrationError> {
        todo!()
    }
}
#[derive(Debug, Clone)]
pub struct FakeNetwork {
    network_info: NetworkInfo,
    teardown_called: Arc<Mutex<bool>>,
}
#[async_trait]
impl Network for FakeNetwork {
    fn network_info(&self) -> NetworkInfo {
        self.network_info.clone()
    }
    async fn teardown(&mut self) {
        *self.teardown_called.lock().unwrap() = true;
    }
}
impl FakeNetwork {
    pub fn new(network_info: NetworkInfo) -> Self {
        Self { network_info, teardown_called: Arc::new(Mutex::new(false)) }
    }
    pub fn is_teardown_called(&self) -> bool {
        *self.teardown_called.lock().unwrap()
    }
}
