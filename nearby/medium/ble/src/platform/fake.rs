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

use crate::api::identifier::Identifier;
use crate::api::{
    AdvertiseError, AdvertiseHandle, AdvertiseRequest, BleApi, BleLibError, BleResult, BleState,
    Capabilities, GattClient, GattClientEvent, GattError, GattServer, GattServerEvent, GattService,
    L2capConnection, L2capConnectionError, L2capServer, ScanError, ScanHandle, ScanRequest,
};
use crate::FakeBle;
use async_trait::async_trait;
use log::{error, info};
use std::thread;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch::Receiver;

impl FakeBle {
    /// Set the expected [`ScanRequest`].
    /// This is used to verify the [`ScanRequest`] sent by start_scan().
    pub fn set_expected_request(&mut self, request: ScanRequest) {
        self.expected_request = request;
    }

    /// Set BLE scan result.
    pub fn set_scan_result(&self, result: BleResult) {
        if self.result_tx.send(result).is_err() {
            error!("Can't set scan result");
        }
    }
}

#[async_trait]
impl BleApi for crate::FakeBle {
    fn get(_request_timeout: Duration) -> Result<Self, BleLibError> {
        let (result_tx, result_rx) = crossbeam::channel::unbounded();
        Ok(Self { expected_request: ScanRequest::default(), result_tx, result_rx })
    }

    fn clone_box(&self) -> Box<dyn BleApi> {
        Box::new(self.clone())
    }

    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError> {
        if request != self.expected_request {
            Err(ScanError::FailedToStart)
        } else {
            Ok(Box::new(crate::FakeScanner::new(self.result_rx.clone())))
        }
    }

    async fn start_advertise(
        &self,
        _request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError> {
        todo!()
    }

    fn start_l2cap_listening(&self) -> Result<Box<dyn L2capServer>, L2capConnectionError> {
        todo!()
    }

    fn connect_to_ble_l2cap_server(
        &self,
        _identifier: Identifier,
        _psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        todo!()
    }

    fn get_capabilities(&self) -> Capabilities {
        todo!()
    }

    fn get_state(&self) -> Result<BleState, BleLibError> {
        todo!()
    }

    fn settings_watch(&self) -> Result<Receiver<BleState>, BleLibError> {
        todo!()
    }

    fn connect_gatt(&self, _identifier: Identifier) -> Result<Box<dyn GattClient>, GattError> {
        todo!()
    }

    fn start_gatt_server(&self, _service: GattService) -> Result<Box<dyn GattServer>, GattError> {
        todo!()
    }
}

impl crate::FakeScanner {
    fn new(result_rx: crossbeam::channel::Receiver<BleResult>) -> Self {
        info!("start fake BLE scan");
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<bool>();
        let (tx, rx) = mpsc::unbounded_channel();
        let _scan_thread = thread::spawn(move || loop {
            if let Ok(stop) = stop_rx.try_recv() {
                if stop {
                    break;
                }
            }
            if let Ok(result) = result_rx.recv() {
                info!("Fake BLE generates scan result: {result:?}");
                match tx.send(result) {
                    Ok(_) => {
                        info!("Sent a BLE advertisement to the client.")
                    }
                    Err(_) => {
                        error!("Caller should call stop_scanning().");
                    }
                }
            } else {
                info!("The caller stops setting results.");
                break;
            }
        });

        Self { stop_tx, receiver: Some(rx) }
    }
}

#[async_trait]
impl ScanHandle for crate::FakeScanner {
    fn events(&mut self) -> Result<UnboundedReceiver<BleResult>, ScanError> {
        match self.receiver.take() {
            Some(receiver) => Ok(receiver),
            None => Err(ScanError::ShouldBeCalledOnlyOnce),
        }
    }

    async fn stop_scanning(self: Box<Self>) -> Result<(), ScanError> {
        let _ = self.stop_tx.send(true);
        Ok(())
    }
}

pub struct FakeGattClient;

#[async_trait]
impl GattClient for FakeGattClient {
    async fn read_characteristic(
        &self,
        _characteristic: &crate::api::GattCharacteristic,
    ) -> Result<Vec<u8>, GattError> {
        todo!()
    }

    async fn write_characteristic(
        &self,
        _characteristic: &crate::api::GattCharacteristic,
        _data: &[u8],
        _write_type: crate::api::GattWriteType,
    ) -> Result<(), GattError> {
        todo!()
    }

    async fn set_characteristic_notification(
        &self,
        _characteristic: &crate::api::GattCharacteristic,
        _enable: bool,
    ) -> Result<(), GattError> {
        todo!()
    }

    async fn read_descriptor(
        &self,
        _descriptor: &crate::api::GattDescriptor,
    ) -> Result<Vec<u8>, GattError> {
        todo!()
    }

    async fn write_descriptor(
        &self,
        _descriptor: &crate::api::GattDescriptor,
        _data: &[u8],
    ) -> Result<(), GattError> {
        todo!()
    }

    fn get_services(&self) -> Result<Vec<GattService>, GattError> {
        todo!()
    }

    async fn disconnect(&self) -> Result<(), GattError> {
        todo!()
    }

    fn event(
        &mut self,
    ) -> Result<UnboundedReceiver<Result<GattClientEvent, GattError>>, GattError> {
        todo!()
    }
}

pub struct FakeGattServer;

#[async_trait]
impl GattServer for FakeGattServer {
    async fn notify_characteristic(
        &self,
        _client: Identifier,
        _characteristic: &crate::api::GattCharacteristic,
        _data: &[u8],
        _write_type: crate::api::GattWriteType,
    ) -> Result<(), GattError> {
        todo!()
    }

    async fn stop(self: Box<Self>) -> Result<(), GattError> {
        todo!()
    }

    async fn send_response(
        &self,
        _client: Identifier,
        _request_id: i32,
        _status: crate::api::GattStatus,
        _offset: i32,
        _value: Option<&[u8]>,
    ) -> Result<(), GattError> {
        todo!()
    }

    fn event(
        &mut self,
    ) -> Result<UnboundedReceiver<Result<GattServerEvent, GattError>>, GattError> {
        todo!()
    }

    fn get_services(&self) -> Result<Vec<GattService>, GattError> {
        // Return an empty Vec for the fake implementation
        Ok(Vec::new())
    }
}
