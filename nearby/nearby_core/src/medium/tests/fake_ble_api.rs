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

use crate::fakes::{MockReader, MockWriter};
use async_trait::async_trait;
use ble::api::identifier::Identifier;
use ble::api::{
    AdvertiseError, AdvertiseHandle, AdvertiseRequest, BleApi, BleLibError, BleResult, BleState,
    Capabilities, L2capConnection, L2capConnectionError, L2capServer, ScanError, ScanHandle,
    ScanRequest,
};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::watch;
use tokio::sync::watch::Receiver;

static BLE_API: LazyLock<FakeBleApi> = LazyLock::new(FakeBleApi::new);

#[derive(Clone)]
pub(crate) struct FakeBleApi {
    inner: Arc<Mutex<FakeBleApiInner>>,
    ble_state: watch::Sender<BleState>,
    l2cap_connection_block: Arc<AtomicBool>,
}

struct FakeBleApiInner {
    last_func_calls: Vec<FuncCall>,
    start_scan_results: Vec<Result<Box<dyn ScanHandle>, ScanError>>,
    start_advertise_result: Option<Result<Box<dyn AdvertiseHandle>, AdvertiseError>>,
    start_l2cap_listening_result: Option<Result<Box<dyn L2capServer>, L2capConnectionError>>,
    connect_to_l2cap_server_result: Option<Result<Box<dyn L2capConnection>, L2capConnectionError>>,
    capabilities: Capabilities,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FuncCall {
    StartScan { request: ScanRequest },
    StartAdvertise { request: AdvertiseRequest },
    StartL2capListening,
    ConnectToL2capServer { identifier: Identifier, psm: u16 },
}

#[async_trait]
impl BleApi for FakeBleApi {
    fn get(_request_timeout: Duration) -> Result<Self, BleLibError>
    where
        Self: Sized,
    {
        Ok(BLE_API.clone())
    }

    fn clone_box(&self) -> Box<dyn BleApi> {
        Box::new(self.clone())
    }

    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(FuncCall::StartScan { request });
        inner.start_scan_results.pop().unwrap()
    }

    async fn start_advertise(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(FuncCall::StartAdvertise { request });
        inner.start_advertise_result.take().unwrap()
    }

    fn start_l2cap_listening(&self) -> Result<Box<dyn L2capServer>, L2capConnectionError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(FuncCall::StartL2capListening);
        inner.start_l2cap_listening_result.take().unwrap()
    }

    fn connect_to_ble_l2cap_server(
        &self,
        identifier: Identifier,
        psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(FuncCall::ConnectToL2capServer { identifier, psm });
        while self.l2cap_connection_block.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
        }

        inner.connect_to_l2cap_server_result.take().unwrap()
    }

    fn get_capabilities(&self) -> Capabilities {
        let inner = self.inner.lock().unwrap();
        inner.capabilities
    }

    fn get_state(&self) -> Result<BleState, BleLibError> {
        Ok(self.ble_state.borrow().clone())
    }

    fn settings_watch(&self) -> Result<Receiver<BleState>, BleLibError> {
        Ok(self.ble_state.subscribe())
    }

    fn connect_gatt(
        &self,
        _identifier: Identifier,
    ) -> Result<Box<dyn ble::api::GattClient>, ble::api::GattError> {
        Err(ble::api::GattError::PlatformError)
    }

    fn start_gatt_server(
        &self,
        _service: ble::api::GattService,
    ) -> Result<Box<dyn ble::api::GattServer>, ble::api::GattError> {
        Err(ble::api::GattError::PlatformError)
    }
}

impl FakeBleApi {
    pub(crate) fn new() -> Self {
        let (ble_state, _) = watch::channel(BleState::default());
        Self {
            inner: Arc::new(Mutex::new(FakeBleApiInner {
                last_func_calls: vec![],
                start_scan_results: vec![],
                start_advertise_result: None,
                start_l2cap_listening_result: None,
                connect_to_l2cap_server_result: None,
                capabilities: Capabilities { extended_adv_supported: true },
            })),
            ble_state,
            l2cap_connection_block: Arc::new(Default::default()),
        }
    }

    pub(crate) fn reset(&self) {
        *self.inner.lock().unwrap() = FakeBleApiInner {
            last_func_calls: vec![],
            start_scan_results: vec![],
            start_advertise_result: None,
            start_l2cap_listening_result: None,
            connect_to_l2cap_server_result: None,
            capabilities: Capabilities { extended_adv_supported: true },
        };
    }

    pub(crate) fn last_func_call(&self) -> Option<FuncCall> {
        self.inner.lock().unwrap().last_func_calls.pop()
    }

    pub(crate) fn set_start_scan_result(&self, result: Result<Box<dyn ScanHandle>, ScanError>) {
        self.inner.lock().unwrap().start_scan_results.push(result);
    }

    pub(crate) fn set_start_advertise_result(
        &self,
        result: Result<Box<dyn AdvertiseHandle>, AdvertiseError>,
    ) {
        self.inner.lock().unwrap().start_advertise_result = Some(result);
    }

    pub(crate) fn set_start_l2cap_listening_result(
        &self,
        result: Result<Box<dyn L2capServer>, L2capConnectionError>,
    ) {
        self.inner.lock().unwrap().start_l2cap_listening_result = Some(result);
    }

    pub(crate) fn set_connect_to_l2cap_server_result(
        &self,
        result: Result<Box<dyn L2capConnection>, L2capConnectionError>,
    ) {
        self.inner.lock().unwrap().connect_to_l2cap_server_result = Some(result);
    }

    pub(crate) fn block_l2cap_connection(&self) {
        self.l2cap_connection_block.store(true, Ordering::SeqCst);
    }

    pub(crate) fn unblock_l2cap_connection(&self) {
        self.l2cap_connection_block.store(false, Ordering::SeqCst);
    }

    pub(crate) fn set_capabilities(&self, capabilities: Capabilities) {
        self.inner.lock().unwrap().capabilities = capabilities;
    }
    pub(crate) fn update_ble_state(&self, ble_state: BleState) {
        self.ble_state.send(ble_state).unwrap();
    }
}

pub(crate) struct FakeScanHandle {
    event_receiver: Option<UnboundedReceiver<BleResult>>,
}

#[async_trait]
impl ScanHandle for FakeScanHandle {
    fn events(&mut self) -> Result<UnboundedReceiver<BleResult>, ScanError> {
        self.event_receiver.take().ok_or(ScanError::ShouldBeCalledOnlyOnce)
    }

    async fn stop_scanning(self: Box<Self>) -> Result<(), ScanError> {
        Ok(())
    }
}

impl FakeScanHandle {
    pub(crate) fn new() -> (Self, UnboundedSender<BleResult>) {
        let (event_sender, event_receiver) = unbounded_channel();
        (Self { event_receiver: Some(event_receiver) }, event_sender)
    }
}

pub(crate) struct FakeAdvertiseHandle {}

#[async_trait]
impl AdvertiseHandle for FakeAdvertiseHandle {
    async fn stop_advertising(self: Box<Self>) -> Result<(), AdvertiseError> {
        Ok(())
    }
}

pub(crate) struct FakeL2capServer {
    psm: u16,
    incoming_connection_receiver: Option<UnboundedReceiver<Box<dyn L2capConnection>>>,
}

impl L2capServer for FakeL2capServer {
    fn incoming_connections(
        &mut self,
    ) -> Result<UnboundedReceiver<Box<dyn L2capConnection>>, L2capConnectionError> {
        self.incoming_connection_receiver.take().ok_or(L2capConnectionError::AlreadySubscribed)
    }

    fn psm(&self) -> u16 {
        self.psm
    }

    fn stop(self: Box<Self>) {}
}

impl FakeL2capServer {
    pub(crate) fn new(psm: u16) -> (Self, UnboundedSender<Box<dyn L2capConnection>>) {
        let (event_sender, event_receiver) = unbounded_channel();
        (Self { psm, incoming_connection_receiver: Some(event_receiver) }, event_sender)
    }
}

pub(crate) struct FakeL2capConnection {
    reader: Option<MockReader>,
    writer: Option<MockWriter>,
}

impl L2capConnection for FakeL2capConnection {
    fn close(self: Box<Self>) {}

    fn reader(&mut self) -> Result<Box<dyn Read + Send + Sync + 'static>, L2capConnectionError> {
        let mock_reader = self.reader.take().ok_or(L2capConnectionError::AlreadySubscribed)?;
        Ok(Box::new(mock_reader))
    }

    fn writer(&mut self) -> Result<Box<dyn Write + Send + Sync + 'static>, L2capConnectionError> {
        let mock_writer = self.writer.take().ok_or(L2capConnectionError::AlreadySubscribed)?;
        Ok(Box::new(mock_writer))
    }
}

impl FakeL2capConnection {
    pub(crate) fn new(reader: MockReader, writer: MockWriter) -> Self {
        Self { reader: Some(reader), writer: Some(writer) }
    }
}
