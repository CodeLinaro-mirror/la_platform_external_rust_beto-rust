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

use crate::platform::android::ffi::{
    AdvertisingError, AdvertisingEventFfi, AdvertisingHandleFfi, AdvertisingRequestFfi, BleFfi,
    GattClientFfi, GattErrorFfi, GattServerFfi, GattServiceFfi, L2capConnectionError,
    L2capConnectionToken, L2capServerFfi, ScanError, ScanEventFfi, ScanEventReceiver,
    ScanRequestFfi,
};
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::{oneshot, Mutex as AsyncMutex};

#[derive(Debug, Clone)]
pub(crate) struct FakeBleFfi {
    inner: Arc<Mutex<FakeBleFfiInner>>,
}

#[derive(Debug)]
struct FakeBleFfiInner {
    start_scan_result: Option<Result<Arc<dyn ScanEventReceiver>, ScanError>>,
    start_advertising_result: Option<Result<Arc<dyn AdvertisingHandleFfi>, AdvertisingError>>,
    start_l2cap_server_result: Option<Result<Arc<dyn L2capServerFfi>, L2capConnectionError>>,
    l2cap_connect_result: Option<Result<L2capConnectionToken, L2capConnectionError>>,
    l2cap_read_result: Option<Result<Vec<u8>, L2capConnectionError>>,
    l2cap_write_result: Option<Result<(), L2capConnectionError>>,
    last_func_call: Option<FuncCall>,
    connect_gatt_result: Option<Result<Arc<dyn GattClientFfi>, GattErrorFfi>>,
    start_gatt_server_result: Option<Result<Arc<dyn GattServerFfi>, GattErrorFfi>>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub(crate) enum FuncCall {
    StartScan { filter: ScanRequestFfi },
    StartAdvertising { request: AdvertisingRequestFfi },
    StartL2capServer,
    L2capConnect { ble_address: String, psm: u16 },
    L2capRead { token: L2capConnectionToken, expect_size: u32 },
    L2capWrite { token: L2capConnectionToken, data: Vec<u8> },
    L2capFlush { token: L2capConnectionToken },
    L2capClose { token: L2capConnectionToken },
    ConnectGatt { ble_address: String },
    StartGattServer { service: GattServiceFfi },
}

impl BleFfi for FakeBleFfi {
    fn start_scan(&self, filter: ScanRequestFfi) -> Result<Arc<dyn ScanEventReceiver>, ScanError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_call = Some(FuncCall::StartScan { filter });
        inner.start_scan_result.take().unwrap()
    }

    fn start_advertising(
        &self,
        request: AdvertisingRequestFfi,
    ) -> Result<Arc<dyn AdvertisingHandleFfi>, AdvertisingError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_call = Some(FuncCall::StartAdvertising { request });
        inner.start_advertising_result.take().unwrap()
    }

    fn start_l2cap_server(&self) -> Result<Arc<dyn L2capServerFfi>, L2capConnectionError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_call = Some(FuncCall::StartL2capServer);
        inner.start_l2cap_server_result.take().unwrap()
    }

    fn l2cap_connect(
        &self,
        ble_address: String,
        psm: u16,
    ) -> Result<L2capConnectionToken, L2capConnectionError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_call = Some(FuncCall::L2capConnect { ble_address, psm });
        inner.l2cap_connect_result.take().unwrap()
    }

    fn l2cap_read(
        &self,
        token: L2capConnectionToken,
        expect_size: u32,
    ) -> Result<Vec<u8>, L2capConnectionError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_call = Some(FuncCall::L2capRead { token, expect_size });
        inner.l2cap_read_result.take().unwrap()
    }

    fn l2cap_write(
        &self,
        token: L2capConnectionToken,
        data: Vec<u8>,
    ) -> Result<(), L2capConnectionError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_call = Some(FuncCall::L2capWrite { token, data });
        inner.l2cap_write_result.take().unwrap()
    }

    fn l2cap_flush(&self, token: L2capConnectionToken) {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_call = Some(FuncCall::L2capFlush { token });
    }

    fn l2cap_close(&self, token: L2capConnectionToken) {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_call = Some(FuncCall::L2capClose { token });
    }

    fn connect_gatt(&self, ble_address: String) -> Result<Arc<dyn GattClientFfi>, GattErrorFfi> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_call = Some(FuncCall::ConnectGatt { ble_address });
        inner.connect_gatt_result.take().unwrap()
    }

    fn start_gatt_server(
        &self,
        service: GattServiceFfi,
    ) -> Result<Arc<dyn GattServerFfi>, GattErrorFfi> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_call = Some(FuncCall::StartGattServer { service });
        inner.start_gatt_server_result.take().unwrap()
    }
}

impl FakeBleFfi {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(FakeBleFfiInner {
                start_scan_result: None,
                start_advertising_result: None,
                start_l2cap_server_result: None,
                l2cap_connect_result: None,
                l2cap_read_result: None,
                l2cap_write_result: None,
                last_func_call: None,
                connect_gatt_result: None,
                start_gatt_server_result: None,
            })),
        }
    }

    pub(crate) fn reset(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.start_scan_result = None;
        inner.start_advertising_result = None;
        inner.start_l2cap_server_result = None;
        inner.l2cap_connect_result = None;
        inner.l2cap_read_result = None;
        inner.l2cap_write_result = None;
        inner.last_func_call = None;
        inner.connect_gatt_result = None;
        inner.start_gatt_server_result = None;
    }

    pub(crate) fn set_start_scan_result(
        &self,
        result: Result<Arc<dyn ScanEventReceiver>, ScanError>,
    ) {
        let mut inner = self.inner.lock().unwrap();
        inner.start_scan_result = Some(result);
    }

    pub(crate) fn set_start_advertising_result(
        &self,
        result: Result<Arc<dyn AdvertisingHandleFfi>, AdvertisingError>,
    ) {
        let mut inner = self.inner.lock().unwrap();
        inner.start_advertising_result = Some(result);
    }

    pub(crate) fn set_start_l2cap_server_result(
        &self,
        result: Result<Arc<dyn L2capServerFfi>, L2capConnectionError>,
    ) {
        let mut inner = self.inner.lock().unwrap();
        inner.start_l2cap_server_result = Some(result);
    }

    pub(crate) fn set_l2cap_connect_result(
        &self,
        result: Result<L2capConnectionToken, L2capConnectionError>,
    ) {
        let mut inner = self.inner.lock().unwrap();
        inner.l2cap_connect_result = Some(result);
    }

    pub(crate) fn set_l2cap_read_result(&self, result: Result<Vec<u8>, L2capConnectionError>) {
        let mut inner = self.inner.lock().unwrap();
        inner.l2cap_read_result = Some(result);
    }

    pub(crate) fn set_l2cap_write_result(&self, result: Result<(), L2capConnectionError>) {
        let mut inner = self.inner.lock().unwrap();
        inner.l2cap_write_result = Some(result);
    }

    pub(crate) fn set_connect_gatt_result(
        &self,
        result: Result<Arc<dyn GattClientFfi>, GattErrorFfi>,
    ) {
        let mut inner = self.inner.lock().unwrap();
        inner.connect_gatt_result = Some(result);
    }

    pub(crate) fn set_start_gatt_server_result(
        &self,
        result: Result<Arc<dyn GattServerFfi>, GattErrorFfi>,
    ) {
        let mut inner = self.inner.lock().unwrap();
        inner.start_gatt_server_result = Some(result);
    }

    pub(crate) fn last_func_call(&self) -> Option<FuncCall> {
        let inner = self.inner.lock().unwrap();
        inner.last_func_call.clone()
    }
}

#[derive(Debug)]
pub(crate) struct FakeScanEventReceiver {
    stopped: Mutex<bool>,
    scan_event_sender: UnboundedSender<ScanEventFfi>,
    scan_event_receiver: AsyncMutex<UnboundedReceiver<ScanEventFfi>>,
}

#[async_trait]
impl ScanEventReceiver for FakeScanEventReceiver {
    async fn event(&self) -> Option<ScanEventFfi> {
        self.scan_event_receiver.lock().await.recv().await
    }

    fn stop_scan(&self) {
        *self.stopped.lock().unwrap() = true;
    }
}

impl FakeScanEventReceiver {
    pub(crate) fn new() -> Self {
        let (scan_event_sender, scan_event_receiver) = tokio::sync::mpsc::unbounded_channel();
        Self {
            stopped: Mutex::new(false),
            scan_event_sender,
            scan_event_receiver: AsyncMutex::new(scan_event_receiver),
        }
    }

    pub(crate) fn send_scan_event(&self, event: ScanEventFfi) {
        self.scan_event_sender.send(event).unwrap();
    }

    pub(crate) fn is_stopped(&self) -> bool {
        *self.stopped.lock().unwrap()
    }
}

#[derive(Debug)]
pub(crate) struct FakeAdvertisingHandleFfi {
    result_sender: Mutex<Option<oneshot::Sender<AdvertisingEventFfi>>>,
    result_receiver: Mutex<Option<oneshot::Receiver<AdvertisingEventFfi>>>,
    stopped: Mutex<bool>,
}
#[async_trait]
impl AdvertisingHandleFfi for FakeAdvertisingHandleFfi {
    async fn event(&self) -> Option<AdvertisingEventFfi> {
        let receiver = self.result_receiver.lock().unwrap().take().unwrap();
        receiver.await.ok()
    }

    fn stop_advertising(&self) {
        *self.stopped.lock().unwrap() = true;
    }
}

impl FakeAdvertisingHandleFfi {
    pub(crate) fn new() -> Self {
        let (result_sender, result_receiver) = oneshot::channel();
        Self {
            result_sender: Mutex::new(Some(result_sender)),
            result_receiver: Mutex::new(Some(result_receiver)),
            stopped: Mutex::new(false),
        }
    }

    pub(crate) fn send_result(&self, result: AdvertisingEventFfi) {
        let sender = self.result_sender.lock().unwrap().take().unwrap();
        sender.send(result).unwrap();
    }

    pub(crate) fn is_stopped(&self) -> bool {
        *self.stopped.lock().unwrap()
    }
}

#[derive(Debug)]
pub(crate) struct FakeL2capServerFfi {
    psm: u16,
    stopped: Mutex<bool>,
    incoming_connection_sender: UnboundedSender<L2capConnectionToken>,
    incoming_connection_receiver: AsyncMutex<UnboundedReceiver<L2capConnectionToken>>,
}

#[async_trait]
impl L2capServerFfi for FakeL2capServerFfi {
    fn psm(&self) -> u16 {
        self.psm
    }

    async fn incoming_connection(&self) -> Option<L2capConnectionToken> {
        self.incoming_connection_receiver.lock().await.recv().await
    }

    fn stop(&self) {
        *self.stopped.lock().unwrap() = true;
    }
}

impl FakeL2capServerFfi {
    pub(crate) fn new(psm: u16) -> Self {
        let (incoming_connection_sender, incoming_connection_receiver) =
            tokio::sync::mpsc::unbounded_channel();
        Self {
            psm,
            stopped: Mutex::new(false),
            incoming_connection_sender,
            incoming_connection_receiver: AsyncMutex::new(incoming_connection_receiver),
        }
    }

    pub(crate) fn is_stopped(&self) -> bool {
        *self.stopped.lock().unwrap()
    }

    pub(crate) fn send_incoming_connection(&self, token: L2capConnectionToken) {
        self.incoming_connection_sender.send(token).unwrap();
    }
}
