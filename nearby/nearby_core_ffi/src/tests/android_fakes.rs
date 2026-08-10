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

use async_trait::async_trait;
use ble::platform::android::ffi::{
    AdvertisingError, AdvertisingEventFfi, AdvertisingHandleFfi, AdvertisingRequestFfi, BleFfi,
    L2capConnectionError, L2capConnectionToken, L2capServerFfi, ScanError, ScanEventFfi,
    ScanEventReceiver, ScanRequestFfi,
};
use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};

type L2capSocket = (mpsc::UnboundedSender<u8>, mpsc::UnboundedReceiver<u8>);

#[derive(Debug, Clone)]
pub(super) struct FakeBleFfi {
    inner: Arc<FakeBleFfiInner>,
}

#[derive(Debug)]
struct FakeBleFfiInner {
    scan_event_senders: Mutex<HashMap<u64, mpsc::Sender<ScanEventFfi>>>,
    adv_start_event_senders: Mutex<HashMap<u64, oneshot::Sender<AdvertisingEventFfi>>>,
    l2cap_servers: Mutex<HashMap<u16, mpsc::Sender<L2capConnectionToken>>>,
    l2cap_token_sockets: Mutex<HashMap<L2capConnectionToken, L2capSocket>>,
    l2cap_token_socket_reversed: Mutex<HashMap<L2capConnectionToken, L2capSocket>>,
    next_id: AtomicU64,
    psm_id: AtomicU16,
}

impl BleFfi for FakeBleFfi {
    fn start_scan(&self, _filter: ScanRequestFfi) -> Result<Arc<dyn ScanEventReceiver>, ScanError> {
        let new_receiver_id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = tokio::sync::mpsc::channel(1);
        let mut sender_map = self.inner.scan_event_senders.lock().unwrap();
        let _ = sender_map.insert(new_receiver_id, sender);
        Ok(Arc::new(FakeScanEventReceiver::new(receiver)))
    }

    fn start_advertising(
        &self,
        _request: AdvertisingRequestFfi,
    ) -> Result<Arc<dyn AdvertisingHandleFfi>, AdvertisingError> {
        let new_receiver_id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = oneshot::channel();
        let mut sender_map = self.inner.adv_start_event_senders.lock().unwrap();
        let _ = sender_map.insert(new_receiver_id, sender);
        Ok(Arc::new(FakeAdvertisingHandleFfi::new(receiver)))
    }

    fn start_l2cap_server(&self) -> Result<Arc<dyn L2capServerFfi>, L2capConnectionError> {
        let psm = self.inner.psm_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = tokio::sync::mpsc::channel(1);
        let mut sender_map = self.inner.l2cap_servers.lock().unwrap();
        let _ = sender_map.insert(psm, sender);
        Ok(Arc::new(FakeL2capServerFfi::new(psm, receiver)))
    }

    fn l2cap_connect(
        &self,
        _ble_address: String,
        _psm: u16,
    ) -> Result<L2capConnectionToken, L2capConnectionError> {
        Ok(self.create_l2cap_socket())
    }

    fn l2cap_read(
        &self,
        token: L2capConnectionToken,
        expect_size: u32,
    ) -> Result<Vec<u8>, L2capConnectionError> {
        let mut sockets = self.inner.l2cap_token_sockets.lock().unwrap();
        if let Some((_, receiver)) = sockets.get_mut(&token) {
            let mut buffer = vec![0; expect_size as usize];
            let size = 0u32;
            while size < expect_size {
                let limit = (expect_size - size) as usize;
                let read = receiver.blocking_recv_many(&mut buffer, limit);
                if read == 0 {
                    return Err(L2capConnectionError::ConnectionClosed);
                }
            }
            Ok(buffer)
        } else {
            Err(L2capConnectionError::ConnectionClosed)
        }
    }

    fn l2cap_write(
        &self,
        token: L2capConnectionToken,
        data: Vec<u8>,
    ) -> Result<(), L2capConnectionError> {
        let mut sockets = self.inner.l2cap_token_sockets.lock().unwrap();
        if let Some((sender, _)) = sockets.get_mut(&token) {
            for byte in data {
                sender.send(byte).map_err(|_| L2capConnectionError::ConnectionClosed)?;
            }
            Ok(())
        } else {
            Err(L2capConnectionError::ConnectionClosed)
        }
    }

    fn l2cap_flush(&self, _token: L2capConnectionToken) {}

    fn l2cap_close(&self, token: L2capConnectionToken) {
        let mut sockets = self.inner.l2cap_token_sockets.lock().unwrap();
        let _ = sockets.remove(&token);
    }

    fn connect_gatt(
        &self,
        _ble_address: String,
    ) -> Result<
        Arc<dyn ble::platform::android::ffi::GattClientFfi>,
        ble::platform::android::ffi::GattErrorFfi,
    > {
        Err(ble::platform::android::ffi::GattErrorFfi::PlatformError)
    }

    fn start_gatt_server(
        &self,
        _service: ble::platform::android::ffi::GattServiceFfi,
    ) -> Result<
        Arc<dyn ble::platform::android::ffi::GattServerFfi>,
        ble::platform::android::ffi::GattErrorFfi,
    > {
        Err(ble::platform::android::ffi::GattErrorFfi::PlatformError)
    }
}

impl FakeBleFfi {
    pub(super) fn new() -> Self {
        Self {
            inner: Arc::new(FakeBleFfiInner {
                scan_event_senders: Mutex::new(Default::default()),
                adv_start_event_senders: Mutex::new(Default::default()),
                l2cap_servers: Mutex::new(Default::default()),
                l2cap_token_sockets: Mutex::new(Default::default()),
                l2cap_token_socket_reversed: Mutex::new(Default::default()),
                next_id: Default::default(),
                psm_id: Default::default(),
            }),
        }
    }

    fn create_l2cap_socket(&self) -> L2capConnectionToken {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let token = L2capConnectionToken { id };
        let (sender, receiver) = mpsc::unbounded_channel();
        let (reverse_sender, reverse_receiver) = mpsc::unbounded_channel();
        let mut sockets = self.inner.l2cap_token_sockets.lock().unwrap();
        let _ = sockets.insert(token, (sender, reverse_receiver));
        let mut reverse_sockets = self.inner.l2cap_token_socket_reversed.lock().unwrap();
        let _ = reverse_sockets.insert(token, (reverse_sender, receiver));
        token
    }
}

#[derive(Debug)]
struct FakeScanEventReceiver {
    scan_event_receiver: AsyncMutex<mpsc::Receiver<ScanEventFfi>>,
    stopped: AtomicBool,
}

#[async_trait]
impl ScanEventReceiver for FakeScanEventReceiver {
    async fn event(&self) -> Option<ScanEventFfi> {
        let mut receiver = self.scan_event_receiver.lock().await;
        receiver.recv().await
    }

    fn stop_scan(&self) {
        if self.stopped.fetch_and(true, Ordering::SeqCst) {
            panic!("stopped scan, stopped and stopped twice");
        }
    }
}

impl FakeScanEventReceiver {
    fn new(scan_event_receiver: mpsc::Receiver<ScanEventFfi>) -> Self {
        Self {
            scan_event_receiver: AsyncMutex::new(scan_event_receiver),
            stopped: AtomicBool::new(false),
        }
    }
}

#[derive(Debug)]
struct FakeAdvertisingHandleFfi {
    start_event_receiver: AsyncMutex<Option<oneshot::Receiver<AdvertisingEventFfi>>>,
    stopped: AtomicBool,
}

#[async_trait]
impl AdvertisingHandleFfi for FakeAdvertisingHandleFfi {
    async fn event(&self) -> Option<AdvertisingEventFfi> {
        self.start_event_receiver.lock().await.take().unwrap().await.ok()
    }

    fn stop_advertising(&self) {
        if self.stopped.fetch_and(true, Ordering::SeqCst) {
            panic!("stopped adv, stopped and stopped twice");
        }
    }
}

impl FakeAdvertisingHandleFfi {
    fn new(start_event_receiver: oneshot::Receiver<AdvertisingEventFfi>) -> Self {
        Self {
            start_event_receiver: AsyncMutex::new(Some(start_event_receiver)),
            stopped: AtomicBool::new(false),
        }
    }
}

#[derive(Debug)]
struct FakeL2capServerFfi {
    connection_receiver: AsyncMutex<mpsc::Receiver<L2capConnectionToken>>,
    stopped: AtomicBool,
    psm: u16,
}

#[async_trait]
impl L2capServerFfi for FakeL2capServerFfi {
    fn psm(&self) -> u16 {
        self.psm
    }

    async fn incoming_connection(&self) -> Option<L2capConnectionToken> {
        self.connection_receiver.lock().await.recv().await
    }

    fn stop(&self) {
        if self.stopped.fetch_and(true, Ordering::SeqCst) {
            panic!("stopped L2CAP server, stopped and stopped twice");
        }
    }
}

impl FakeL2capServerFfi {
    fn new(psm: u16, connection_receiver: mpsc::Receiver<L2capConnectionToken>) -> Self {
        Self {
            connection_receiver: AsyncMutex::new(connection_receiver),
            stopped: AtomicBool::new(false),
            psm,
        }
    }
}

use wifi_aware::platform::android::ffi::{
    WifiAwareConnectionConfigFfi, WifiAwareDiscoveredPeersCallback, WifiAwareErrorFfi,
    WifiAwareFfi, WifiAwareIncomingConnectionsCallback, WifiAwareNetworkInfoFfi, WifiAwarePeerFfi,
    WifiAwarePublishConfigFfi, WifiAwareSubscribeConfigFfi,
};
use wifi_direct::platform::android::ffi::{WifiDirectErrorFfi, WifiDirectFfi};
use wifi_utilities::platform::android::ffi::{
    WifiInfraInfoListenerFfi, WifiOperationModeFfi, WifiUtilitiesFfi, WifiUtilityErrorFfi,
};

#[derive(Clone, Default)]
pub(super) struct FakeWifiAwareFfi {
    pub subscriber_callback:
        Arc<std::sync::Mutex<Option<Arc<dyn WifiAwareDiscoveredPeersCallback>>>>,
    pub publisher_callback:
        Arc<std::sync::Mutex<Option<Arc<dyn WifiAwareIncomingConnectionsCallback>>>>,
}

impl std::fmt::Debug for FakeWifiAwareFfi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeWifiAwareFfi").finish()
    }
}

#[async_trait]
impl WifiAwareFfi for FakeWifiAwareFfi {
    async fn start_publishing(
        &self,
        _config: WifiAwarePublishConfigFfi,
        callback: Arc<dyn WifiAwareIncomingConnectionsCallback>,
    ) -> Result<(), WifiAwareErrorFfi> {
        *self.publisher_callback.lock().unwrap() = Some(callback);
        Ok(())
    }
    async fn stop_publishing(&self, _service_name: String) -> Result<(), WifiAwareErrorFfi> {
        Ok(())
    }
    async fn accept_connection(
        &self,
        _peer_handle_id: i64,
        _config: WifiAwareConnectionConfigFfi,
    ) -> Result<WifiAwareNetworkInfoFfi, WifiAwareErrorFfi> {
        Err(WifiAwareErrorFfi::NotAvailable)
    }
    async fn stop_accepting_connections(&self) -> Result<(), WifiAwareErrorFfi> {
        Ok(())
    }
    async fn start_subscribing(
        &self,
        _config: WifiAwareSubscribeConfigFfi,
        callback: Arc<dyn WifiAwareDiscoveredPeersCallback>,
    ) -> Result<(), WifiAwareErrorFfi> {
        *self.subscriber_callback.lock().unwrap() = Some(callback);
        Ok(())
    }
    async fn stop_subscribing(&self, _service_name: String) -> Result<(), WifiAwareErrorFfi> {
        Ok(())
    }
    async fn initiate_connection(
        &self,
        _peer: WifiAwarePeerFfi,
        _config: WifiAwareConnectionConfigFfi,
    ) -> Result<WifiAwareNetworkInfoFfi, WifiAwareErrorFfi> {
        Err(WifiAwareErrorFfi::NotAvailable)
    }
    async fn stop_connection(&self) -> Result<(), WifiAwareErrorFfi> {
        Ok(())
    }
    async fn shutdown(&self) -> Result<(), WifiAwareErrorFfi> {
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct FakeWifiDirectFfi;

#[async_trait]
impl WifiDirectFfi for FakeWifiDirectFfi {
    async fn create_group(
        &self,
        _config: wifi_direct::platform::android::ffi::WifiDirectGroupConfigFfi,
    ) -> Result<
        wifi_direct::platform::android::ffi::WifiDirectGroupCreateResultFfi,
        WifiDirectErrorFfi,
    > {
        Err(WifiDirectErrorFfi::InvalidArgument)
    }

    async fn connect_to_group(
        &self,
        _group_owner: wifi_direct::platform::android::ffi::WifiDirectGroupJoinRequestFfi,
    ) -> Result<
        wifi_direct::platform::android::ffi::WifiDirectClientNetworkInfoFfi,
        WifiDirectErrorFfi,
    > {
        Err(WifiDirectErrorFfi::InvalidArgument)
    }

    async fn remove_group(&self, _group_token: u32) -> Result<(), WifiDirectErrorFfi> {
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct FakeWifiUtilitiesFfi;

#[async_trait]
impl WifiUtilitiesFfi for FakeWifiUtilitiesFfi {
    fn is_wifi_enabled(&self) -> bool {
        false
    }
    async fn is_p2p_supported(&self) -> bool {
        false
    }
    async fn is_aware_supported(&self) -> bool {
        false
    }
    fn get_available_frequencies(
        &self,
        _operation_mode: WifiOperationModeFfi,
    ) -> Result<Vec<u32>, WifiUtilityErrorFfi> {
        Err(WifiUtilityErrorFfi::NotAvailable)
    }
    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, WifiUtilityErrorFfi> {
        Err(WifiUtilityErrorFfi::NotAvailable)
    }
    fn get_connected_ap_ssid(&self) -> Result<Option<String>, WifiUtilityErrorFfi> {
        Err(WifiUtilityErrorFfi::NotAvailable)
    }
    fn subscribe_wifi_infra_info(
        &self,
        _listener: Arc<dyn WifiInfraInfoListenerFfi>,
    ) -> Result<(), WifiUtilityErrorFfi> {
        Err(WifiUtilityErrorFfi::NotAvailable)
    }
    fn get_scan_frequencies(&self) -> Result<HashMap<u32, u32>, WifiUtilityErrorFfi> {
        Err(WifiUtilityErrorFfi::NotAvailable)
    }
}
