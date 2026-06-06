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
//
//

use crate::fakes::virtual_env::VirtualEnvironment;
use async_trait::async_trait;
use ble::api::identifier::Identifier;
use ble::api::{
    AdvertiseError, AdvertiseHandle, AdvertiseRequest, AdvertisingState, BleApi, BleLibError,
    BleResult, BleState, Capabilities, GattClient, GattClientEvent, GattError, GattServer,
    GattServerEvent, GattService, GattStatus, GattWriteType, L2capConnection, L2capConnectionError,
    L2capServer, ScanError, ScanHandle, ScanRequest, ScanningState,
};
use log::{info, warn};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{
    mpsc::{self, unbounded_channel, UnboundedReceiver},
    watch,
};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::NetworkIO;
use unified_protocol_common::UdpSocket;
use wifi_aware::{
    WifiAwareConfig, WifiAwareError, WifiAwareMedium, WifiAwareNetworkInfo, WifiAwarePeer,
};

// -----------------------------------------------------------------------------
// Virtual Network IO
// -----------------------------------------------------------------------------

tokio::task_local! {
    /// The virtual IP address assigned to the current simulated device task.
    pub static CURRENT_DEVICE_IP: std::net::IpAddr;
}

pub struct VirtualNetworkIO {}

#[async_trait]
impl NetworkIO for VirtualNetworkIO {
    async fn bind_udp_socket(
        &self,
        addr: SocketAddr,
    ) -> Result<Arc<dyn UdpSocket>, std::io::Error> {
        let local_ip = CURRENT_DEVICE_IP.try_with(|ip| *ip).unwrap_or(addr.ip());
        let bind_addr = SocketAddr::new(local_ip, addr.port());
        let socket = tokio::net::UdpSocket::bind(bind_addr).await?;
        Ok(Arc::new(socket))
    }

    async fn bind_and_connect(
        &self,
        local_addr: SocketAddr,
        remote_addr: SocketAddr,
    ) -> Result<Arc<dyn UdpSocket>, std::io::Error> {
        let local_ip = CURRENT_DEVICE_IP.try_with(|ip| *ip).unwrap_or(local_addr.ip());
        let bind_addr = SocketAddr::new(local_ip, local_addr.port());
        let socket = tokio::net::UdpSocket::bind(bind_addr).await?;
        socket.connect(remote_addr).await?;
        Ok(Arc::new(socket))
    }
}

// -----------------------------------------------------------------------------
// Virtual BLE Implementation
// -----------------------------------------------------------------------------

#[derive(Clone)]
pub struct VirtualBleApi {
    env: Arc<VirtualEnvironment>,
    id: Identifier,
    state: watch::Receiver<BleState>,
}

impl VirtualBleApi {
    pub fn new(env: Arc<VirtualEnvironment>, id: Identifier) -> Self {
        let (tx, rx) =
            watch::channel(BleState { advertise: AdvertisingState::On, scan: ScanningState::On });
        let env_clone = env.clone();
        let id_clone = id;
        tokio::spawn(async move {
            env_clone.register_ble_device_state(id_clone, tx).await;
        });
        Self { env, id, state: rx }
    }

    pub fn id(&self) -> &Identifier {
        &self.id
    }
}

#[async_trait]
impl BleApi for VirtualBleApi {
    fn get(_timeout: Duration) -> Result<Self, BleLibError> {
        Err(BleLibError::Internal("Use new()".to_string()))
    }

    fn clone_box(&self) -> Box<dyn BleApi> {
        Box::new(self.clone())
    }

    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError> {
        let filter_uuid = request.scan_filter.uuid.uuid;
        println!(
            "[VirtualBleApi] start_scan called for {:?} filtering for {:?}",
            self.id, filter_uuid
        );
        let (tx, events_rx) = unbounded_channel();

        let id_clone = self.id;
        let env_clone = self.env.clone();

        // Pull model: periodically query the environment for active advertisements.
        let handle = tokio::spawn(async move {
            let mut count = 0;
            loop {
                let existing = env_clone.get_active_ble_advertisements().await;
                for adv in existing {
                    if adv.advertiser_id == id_clone {
                        continue;
                    }
                    if let Some(_data) = adv.data.get(&filter_uuid) {
                        count += 1;
                        let res = BleResult {
                            identifier: adv.advertiser_id,
                            data: adv.data.clone(),
                            tx_power_level: Some(-10),
                            rssi: Some(-50 - (count % 10) as i16),
                        };
                        if tx.send(res).is_err() {
                            return;
                        }
                    }
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        });

        Ok(Box::new(VirtualScanHandle { receiver: Some(events_rx), tasks: vec![handle] }))
    }

    async fn start_advertise(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError> {
        let mut uuid_data = HashMap::new();
        for (uuid, data) in &request.data {
            println!(
                "[VirtualBleApi] start_advertise: id={:?}, uuid={:?}, data_len={:?}",
                self.id,
                uuid,
                data.len()
            );
            uuid_data.insert(*uuid, data.clone());
        }

        // Simulating legacy/extended based on data size.
        let is_legacy = uuid_data.values().map(|v| v.len()).sum::<usize>() <= 24;

        self.env.start_ble_advertising(self.id, uuid_data, is_legacy).await;
        Ok(Box::new(VirtualAdvertiseHandle { env: self.env.clone(), id: self.id }))
    }

    fn start_l2cap_listening(&self) -> Result<Box<dyn L2capServer>, L2capConnectionError> {
        println!("[VirtualBleApi] start_l2cap_listening called for {:?}", self.id);
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|_| L2capConnectionError::ServerStartFailure)?;
        let port =
            listener.local_addr().map_err(|_| L2capConnectionError::ServerStartFailure)?.port();

        println!("[VirtualBleApi] L2CAP Server bound to port {} for {:?}", port, self.id);
        let env_clone = self.env.clone();
        let id_clone = self.id;
        tokio::spawn(async move {
            env_clone.register_ble_l2cap_port(id_clone, port).await;
        });

        Ok(Box::new(VirtualL2capServer { listener }))
    }

    fn connect_to_ble_l2cap_server(
        &self,
        identifier: Identifier,
        _psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        let env = self.env.clone();
        let id = identifier;

        let port = tokio::task::block_in_place(|| {
            let handle = tokio::runtime::Handle::current();
            handle.block_on(async move {
                for _i in 0..50 {
                    if let Some(p) = env.get_ble_l2cap_port_sync(&id) {
                        return Some(p);
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                None
            })
        })
        .ok_or(L2capConnectionError::FailedToConnect)?;

        info!("[VirtualBleApi] Connecting to L2CAP (TCP) port {port} for {identifier:?}");
        let addr = SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 1)), port);

        let stream = tokio::task::block_in_place(|| TcpStream::connect(addr)).map_err(|e| {
            warn!("[VirtualBleApi] L2CAP connect failed: {e}");
            L2capConnectionError::FailedToConnect
        })?;

        stream.set_nodelay(true).map_err(|_| L2capConnectionError::FailedToConnect)?;

        Ok(Box::new(VirtualL2capConnection { stream, reader_taken: false, writer_taken: false }))
    }

    fn get_capabilities(&self) -> Capabilities {
        Capabilities { extended_adv_supported: true }
    }

    fn get_state(&self) -> Result<BleState, BleLibError> {
        Ok(self.state.borrow().clone())
    }

    fn settings_watch(&self) -> Result<watch::Receiver<BleState>, BleLibError> {
        Ok(self.state.clone())
    }

    fn connect_gatt(&self, _id: Identifier) -> Result<Box<dyn GattClient>, GattError> {
        Ok(Box::new(VirtualGattClient))
    }

    fn start_gatt_server(&self, _service: GattService) -> Result<Box<dyn GattServer>, GattError> {
        Ok(Box::new(VirtualGattServer))
    }
}

pub struct VirtualScanHandle {
    receiver: Option<UnboundedReceiver<BleResult>>,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for VirtualScanHandle {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

#[async_trait]
impl ScanHandle for VirtualScanHandle {
    fn events(&mut self) -> Result<UnboundedReceiver<BleResult>, ScanError> {
        self.receiver.take().ok_or(ScanError::FailedToStart)
    }
    async fn stop_scanning(self: Box<Self>) -> Result<(), ScanError> {
        // Drop will abort tasks
        Ok(())
    }
}

pub struct VirtualAdvertiseHandle {
    env: Arc<VirtualEnvironment>,
    id: Identifier,
}
#[async_trait]
impl AdvertiseHandle for VirtualAdvertiseHandle {
    async fn stop_advertising(self: Box<Self>) -> Result<(), AdvertiseError> {
        self.env.stop_ble_advertising(&self.id).await;
        Ok(())
    }
}

pub struct VirtualL2capServer {
    listener: TcpListener,
}
#[async_trait]
impl L2capServer for VirtualL2capServer {
    fn incoming_connections(
        &mut self,
    ) -> Result<UnboundedReceiver<Box<dyn L2capConnection>>, L2capConnectionError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let listener =
            self.listener.try_clone().map_err(|_| L2capConnectionError::ServerStartFailure)?;
        let _ = listener.set_nonblocking(true);
        tokio::task::spawn_blocking(move || {
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nodelay(true);
                        let conn = VirtualL2capConnection {
                            stream,
                            reader_taken: false,
                            writer_taken: false,
                        };
                        let boxed_conn: Box<dyn L2capConnection> = Box::new(conn);
                        if tx.send(boxed_conn).is_err() {
                            break;
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        // Check if the channel is closed
                        if tx.is_closed() {
                            break;
                        }
                        continue;
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(rx)
    }
    fn psm(&self) -> u16 {
        1234
    }
    fn stop(self: Box<Self>) {}
}

pub struct VirtualGattClient;

#[async_trait]
impl GattClient for VirtualGattClient {
    async fn read_characteristic(
        &self,
        _c: &ble::api::GattCharacteristic,
    ) -> Result<Vec<u8>, GattError> {
        Err(GattError::PlatformError)
    }
    async fn write_characteristic(
        &self,
        _c: &ble::api::GattCharacteristic,
        _d: &[u8],
        _t: GattWriteType,
    ) -> Result<(), GattError> {
        Ok(())
    }
    async fn set_characteristic_notification(
        &self,
        _c: &ble::api::GattCharacteristic,
        _e: bool,
    ) -> Result<(), GattError> {
        Ok(())
    }
    async fn read_descriptor(&self, _d: &ble::api::GattDescriptor) -> Result<Vec<u8>, GattError> {
        Err(GattError::PlatformError)
    }
    async fn write_descriptor(
        &self,
        _d: &ble::api::GattDescriptor,
        _data: &[u8],
    ) -> Result<(), GattError> {
        Ok(())
    }
    fn get_services(&self) -> Result<Vec<GattService>, GattError> {
        Ok(vec![])
    }
    async fn disconnect(&self) -> Result<(), GattError> {
        Ok(())
    }
    fn event(
        &mut self,
    ) -> Result<UnboundedReceiver<Result<GattClientEvent, GattError>>, GattError> {
        let (_, rx) = unbounded_channel();
        Ok(rx)
    }
}

pub struct VirtualGattServer;

#[async_trait]
impl GattServer for VirtualGattServer {
    async fn notify_characteristic(
        &self,
        _client: Identifier,
        _characteristic: &ble::api::GattCharacteristic,
        _data: &[u8],
        _write_type: GattWriteType,
    ) -> Result<(), GattError> {
        Ok(())
    }
    async fn send_response(
        &self,
        _client: Identifier,
        _request_id: i32,
        _status: GattStatus,
        _offset: i32,
        _value: Option<&[u8]>,
    ) -> Result<(), GattError> {
        Ok(())
    }
    fn event(
        &mut self,
    ) -> Result<UnboundedReceiver<Result<GattServerEvent, GattError>>, GattError> {
        let (_, rx) = unbounded_channel();
        Ok(rx)
    }
    fn get_services(&self) -> Result<Vec<GattService>, GattError> {
        Ok(vec![])
    }
    async fn stop(self: Box<Self>) -> Result<(), GattError> {
        Ok(())
    }
}

// -----------------------------------------------------------------------------
// Virtual Wi-Fi Utilities
// -----------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct VirtualWifiMediumUtilities;

#[async_trait]
impl wifi_utilities::WifiMediumUtilities for VirtualWifiMediumUtilities {
    fn is_wifi_enabled(&self) -> bool {
        true
    }
    async fn is_p2p_supported(&self) -> bool {
        true
    }
    async fn is_aware_supported(&self) -> bool {
        false
    }
    fn get_available_frequencies(
        &self,
        _mode: wifi_utilities::WifiOperationMode,
    ) -> Result<Vec<u32>, wifi_utilities::WifiUtilityError> {
        Ok(vec![2412, 5180])
    }
    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, wifi_utilities::WifiUtilityError> {
        Ok(None)
    }
    fn get_scan_frequencies(
        &self,
    ) -> Result<std::collections::HashMap<u32, u32>, wifi_utilities::WifiUtilityError> {
        Ok(std::collections::HashMap::new())
    }
}

// -----------------------------------------------------------------------------
// NetworkApi Implementation
// -----------------------------------------------------------------------------

pub struct VirtualNetworkApi {
    #[allow(dead_code)]
    env: Arc<VirtualEnvironment>,
    #[allow(dead_code)]
    local_ip: IpAddr,
}

impl VirtualNetworkApi {
    pub fn new(env: Arc<VirtualEnvironment>, local_ip: IpAddr) -> Self {
        Self { env, local_ip }
    }
}

use ip_network::api::{NetworkApi, NetworkError, NetworkHandle, NetworkLibError, NetworkRequest};

#[async_trait]
impl NetworkApi for VirtualNetworkApi {
    fn get() -> Result<Self, NetworkLibError>
    where
        Self: Sized,
    {
        Err(NetworkLibError::Internal("Not supported".to_string()))
    }

    async fn request_network(
        &self,
        _request: NetworkRequest,
    ) -> Result<Box<dyn NetworkHandle>, NetworkError> {
        Err(NetworkError::OperationFailed("Not implemented".to_string()))
    }
}

// -----------------------------------------------------------------------------
// Virtual Wi-Fi Direct Medium
// -----------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct VirtualWifiDirectMedium {
    #[allow(dead_code)]
    env: Arc<VirtualEnvironment>,
    pub local_ip: IpAddr,
    pub create_group_calls: Arc<AtomicU32>,
    pub fail_create_group: Arc<std::sync::atomic::AtomicBool>,
}

impl VirtualWifiDirectMedium {
    pub fn new(env: Arc<VirtualEnvironment>, local_ip: IpAddr) -> Self {
        Self {
            env,
            local_ip,
            create_group_calls: Arc::new(AtomicU32::new(0)),
            fail_create_group: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    pub fn set_fail_create_group(&self, fail: bool) {
        self.fail_create_group.store(fail, Ordering::SeqCst);
    }
}

#[async_trait]
impl wifi_direct::WifiDirectMedium for VirtualWifiDirectMedium {
    async fn create_group(
        &mut self,
        _config: wifi_direct::WifiDirectGroupConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<wifi_direct::WifiDirectGroupCreateResult, wifi_direct::WifiDirectError> {
        self.create_group_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_create_group.load(Ordering::SeqCst) {
            return Err(wifi_direct::WifiDirectError::OperationFailed);
        }
        Ok(wifi_direct::WifiDirectGroupCreateResult {
            ssid: "VirtualSSID".to_string(),
            passphrase: "password".to_string(),
            owner_ip_addr: self.local_ip,
            frequency_mhz: 5180,
            group_token: wifi_direct::WifiDirectGroupToken(1),
        })
    }

    async fn connect_to_group(
        &mut self,
        _join_request: wifi_direct::WifiDirectGroupJoinRequest,
        _cancellation_token: CancellationToken,
    ) -> Result<wifi_direct::WifiDirectClientNetworkInfo, wifi_direct::WifiDirectError> {
        Ok(wifi_direct::WifiDirectClientNetworkInfo {
            interface_name: "p2p0".to_string(),
            interface_ip_addr: self.local_ip,
            group_token: wifi_direct::WifiDirectGroupToken(1),
        })
    }

    async fn remove_group(
        &mut self,
        _token: wifi_direct::WifiDirectGroupToken,
    ) -> Result<(), wifi_direct::WifiDirectError> {
        Ok(())
    }
}

// -----------------------------------------------------------------------------
// Virtual Wi-Fi Aware Medium
// -----------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct VirtualWifiAwareMedium {
    #[allow(dead_code)]
    env: Arc<VirtualEnvironment>,
    #[allow(dead_code)]
    local_ip: IpAddr,
}

impl VirtualWifiAwareMedium {
    pub fn new(env: Arc<VirtualEnvironment>, local_ip: IpAddr) -> Self {
        Self { env, local_ip }
    }
}

#[async_trait]
impl WifiAwareMedium for VirtualWifiAwareMedium {
    async fn start_publishing(
        &mut self,
        _config: WifiAwareConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<(), WifiAwareError> {
        Ok(())
    }

    async fn stop_publishing(&mut self) -> Result<(), WifiAwareError> {
        Ok(())
    }

    async fn start_accepting_connections(
        &mut self,
        _config: WifiAwareConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<mpsc::Receiver<WifiAwareNetworkInfo>, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn establish_nan_data_path(
        &mut self,
        _config: WifiAwareConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<WifiAwareNetworkInfo, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn stop_accepting_connections(&mut self) -> Result<(), WifiAwareError> {
        Ok(())
    }

    async fn start_subscribing(
        &mut self,
        _config: WifiAwareConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<WifiAwarePeer, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn stop_subscribing(&mut self) -> Result<(), WifiAwareError> {
        Ok(())
    }

    async fn initiate_connection(
        &mut self,
        _peer: WifiAwarePeer,
        _config: WifiAwareConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<WifiAwareNetworkInfo, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn stop_connection(&mut self) -> Result<(), WifiAwareError> {
        Ok(())
    }

    async fn shutdown(&mut self) -> Result<(), WifiAwareError> {
        Ok(())
    }
}

// -----------------------------------------------------------------------------
// L2CAP Connection (TCP Adapter)
// -----------------------------------------------------------------------------

pub struct VirtualL2capConnection {
    pub stream: TcpStream,
    pub reader_taken: bool,
    pub writer_taken: bool,
}

impl ble::api::L2capConnection for VirtualL2capConnection {
    fn reader(&mut self) -> Result<Box<dyn Read + Send + Sync + 'static>, L2capConnectionError> {
        if self.reader_taken {
            return Err(L2capConnectionError::AlreadySubscribed);
        }
        let s = self.stream.try_clone().map_err(|_| L2capConnectionError::FailedToConnect)?;
        self.reader_taken = true;
        Ok(Box::new(s))
    }

    fn writer(&mut self) -> Result<Box<dyn Write + Send + Sync + 'static>, L2capConnectionError> {
        if self.writer_taken {
            return Err(L2capConnectionError::AlreadySubscribed);
        }
        let s = self.stream.try_clone().map_err(|_| L2capConnectionError::FailedToConnect)?;
        self.writer_taken = true;
        Ok(Box::new(s))
    }

    fn close(self: Box<Self>) {}
}
