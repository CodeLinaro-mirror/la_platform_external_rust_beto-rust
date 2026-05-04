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
#![allow(unsafe_code, unused_variables)]

use crate::api::identifier::Identifier;
use crate::api::uuids::BleUuid;
pub use crate::api::{
    AdvertiseError, AdvertiseHandle, AdvertisePriority, AdvertiseRequest, BleApi, BleLibError,
    BleResult, BleState, Capabilities, GattClient, GattError, GattServer, GattServerEvent,
    GattService, GattStatus, GattWriteType, L2capConnection, L2capConnectionError, L2capServer,
    ScanError, ScanHandle, ScanPriority, ScanRequest,
};
use async_trait::async_trait;
use jni::objects::GlobalRef;
use jni::JavaVM;
use std::io::{Read, Write};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

mod discovery;
mod l2cap;
use discovery::ble_ffi;

pub use discovery::ble_ffi::{
    ffi_advertise_result, ffi_scan_result, FfiAdvertiseRequest, FfiAdvertiseResult,
    FfiScanRequest, FfiScanResult,
};
pub use discovery::{
    start_advertise, start_scan, stop_advertise, stop_scan, AdvertiseCallback,
    AdvertiseError as JniAdvertiseError, AdvertiseHandle as JniAdvertiseHandle, ScanCallback,
    ScanError as JniScanError, ScanHandle as JniScanHandle,
};
pub use l2cap::{
    create_l2cap_client_socket, start_l2cap_server, stop_l2cap_server, L2capError,
    L2capServer as JniL2capServer, L2capSocket,
};

/// Hold JVM and the reference to the object of BleFfi.
/// This is initialized by Java to call the FFI function
/// `Java_com_goog_android_nearby_bleffi_BleFfi_initRust`.
pub(crate) static BLE_ENV: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();

/// JNI implementation of `BleApi`.
pub struct JniBle {
    #[allow(dead_code)]
    request_timeout: Duration,
}

#[async_trait]
impl BleApi for JniBle {
    fn get(request_timeout: Duration) -> Result<Self, BleLibError> {
        Ok(JniBle { request_timeout })
    }

    fn clone_box(&self) -> Box<dyn BleApi> {
        Box::new(JniBle { request_timeout: self.request_timeout })
    }

    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError> {
        let (tx, rx) = unbounded_channel();
        let ble_uuid = request.scan_filter.uuid.uuid;

        let callback = JniScanCallback { tx, ble_uuid };
        let proto_request = convert_scan_request(request)?;

        let handle_wrapper = tokio::task::spawn_blocking(move || {
            let handle = discovery::start_scan(proto_request, callback)
                .map_err(|e| {
                    log::error!("discovery::start_scan failed internally with error: {e:?}");
                    ScanError::FailedToStart
                })?;
            Ok(JniScanHandleWrapper { handle, receiver: Some(rx) })
        })
        .await
        .map_err(|_| ScanError::FailedToStart)?
        .map_err(|e: ScanError| e)?;

        Ok(Box::new(handle_wrapper))
    }

    async fn start_advertise(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError> {
        let (tx, mut rx) = unbounded_channel();
        let callback = JniAdvertiseCallback { tx };
        let proto_request = convert_advertise_request(request)?;

        let handle_wrapper = tokio::task::spawn_blocking(move || {
            let handle = discovery::start_advertise(proto_request, callback)
                .map_err(|_| AdvertiseError::FailedToStart)?;
            Ok(JniAdvertiseHandleWrapper { handle })
        })
        .await
        .map_err(|_| AdvertiseError::FailedToStart)?
        .map_err(|e: AdvertiseError| e)?;

        // Wait for start success
        match rx.recv().await {
            Some(Ok(())) => Ok(Box::new(handle_wrapper)),
            Some(Err(e)) => Err(e),
            None => Err(AdvertiseError::FailedToStart),
        }
    }

    fn start_l2cap_listening(&self) -> Result<Box<dyn L2capServer>, L2capConnectionError> {
        Ok(Box::new(DummyL2capServer))
    }

    fn connect_to_ble_l2cap_server(
        &self,
        _identifier: Identifier,
        _psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        Err(L2capConnectionError::FailedToConnect)
    }

    fn get_capabilities(&self) -> Capabilities {
        Capabilities { extended_adv_supported: false }
    }

    fn get_state(&self) -> Result<BleState, BleLibError> {
        Ok(BleState::default())
    }

    fn settings_watch(&self) -> Result<tokio::sync::watch::Receiver<BleState>, BleLibError> {
        let (_, rx) = tokio::sync::watch::channel(BleState::default());
        Ok(rx)
    }

    fn connect_gatt(&self, _identifier: Identifier) -> Result<Box<dyn GattClient>, GattError> {
        Err(GattError::DeviceNotFound)
    }

    fn start_gatt_server(&self, _service: GattService) -> Result<Box<dyn GattServer>, GattError> {
        Err(GattError::ServerStartFailed)
    }
}

struct JniScanCallback {
    tx: tokio::sync::mpsc::UnboundedSender<BleResult>,
    ble_uuid: BleUuid,
}

impl discovery::ScanCallback for JniScanCallback {
    fn on_result(&self, result: Result<FfiScanResult, discovery::ScanError>) {
        if let Ok(proto_result) = result {
            if let Some(ble_result) = convert_proto_scan_result(proto_result, self.ble_uuid) {
                let _ = self.tx.send(ble_result);
            }
        }
    }
}

struct JniAdvertiseCallback {
    tx: tokio::sync::mpsc::UnboundedSender<Result<(), AdvertiseError>>,
}

impl discovery::AdvertiseCallback for JniAdvertiseCallback {
    fn on_result(&self, result: Result<(), discovery::AdvertiseError>) {
        match result {
            Ok(()) => {
                let _ = self.tx.send(Ok(()));
            }
            Err(e) => {
                let api_err = match e {
                    discovery::AdvertiseError::BleEnvEmpty => AdvertiseError::FailedToStart,
                    discovery::AdvertiseError::JniFail(_) => AdvertiseError::FailedToStart,
                    discovery::AdvertiseError::ProtoError(_) => AdvertiseError::FailedToStart,
                    discovery::AdvertiseError::AdvertiseFail(err_code) => {
                        AdvertiseError::InternalError(format!("{:?}", err_code))
                    }
                };
                let _ = self.tx.send(Err(api_err));
            }
        }
    }
}

fn convert_scan_request(request: ScanRequest) -> Result<FfiScanRequest, ScanError> {
        let mut proto_request = FfiScanRequest::new();
        proto_request.set_uuid(request.scan_filter.uuid.uuid.to_string());
        proto_request.set_priority(match request.scan_priority {
            ScanPriority::LowLatency => ble_ffi::ffi_scan_request::Priority::LowLatency,
            ScanPriority::Balanced => ble_ffi::ffi_scan_request::Priority::Balanced,
            ScanPriority::LowPower => ble_ffi::ffi_scan_request::Priority::LowPower,
            ScanPriority::Passive => ble_ffi::ffi_scan_request::Priority::Passive,
        });
        Ok(proto_request)
    }

fn convert_advertise_request(request: AdvertiseRequest) -> Result<FfiAdvertiseRequest, AdvertiseError> {
    let mut proto_request = FfiAdvertiseRequest::new();
    let (uuid, data) = request.data.iter().next().ok_or(AdvertiseError::FailedToStart)?;
    proto_request.set_uuid(uuid.to_string());
    proto_request.set_data(data.clone());
    proto_request.set_is_connectable(request.is_connectable);
    proto_request.set_priority(match request.priority {
        AdvertisePriority::LowLatency => ble_ffi::ffi_advertise_request::Priority::LowLatency,
        AdvertisePriority::Balanced => ble_ffi::ffi_advertise_request::Priority::Balanced,
        AdvertisePriority::LowPower => ble_ffi::ffi_advertise_request::Priority::LowPower,
    });
    Ok(proto_request)
}

fn convert_proto_scan_result(
    proto_result: FfiScanResult,
    ble_uuid: BleUuid,
) -> Option<BleResult> {
    use crate::api::identifier::{BleAddress, BleAddressType};

    let error_code = proto_result.as_view().error_code();
    if error_code != ffi_scan_result::ErrorCode::ScanOk {
        return None;
    }

    let address_str = proto_result.as_view().ble_address().to_str().ok()?;
    let address_bytes: Result<Vec<u8>, std::num::ParseIntError> = address_str
        .split(':')
        .map(|hex| u8::from_str_radix(hex, 16))
        .collect();
    let address_array: [u8; 6] = address_bytes.ok()?.try_into().ok()?;

    let proto_data = proto_result.as_view().data();
    let data = match proto_result.as_view().scanDataType() {
        ffi_scan_result::ScanDataType::ServiceData => proto_data.to_vec(),
        ffi_scan_result::ScanDataType::DeviceName => {
            let device_name = String::from_utf8(proto_data.to_vec()).ok()?;
            ascii85::decode(&device_name).ok()?
        }
        _ => return None,
    };

    Some(BleResult {
        identifier: Identifier::new(BleAddress::new(address_array, BleAddressType::Random)),
        data: std::collections::HashMap::from([(ble_uuid, data)]),
        tx_power_level: Some(proto_result.as_view().tx_power_level() as i16),
        rssi: Some(proto_result.as_view().rssi() as i16),
    })
}

struct JniScanHandleWrapper {
    handle: JniScanHandle,
    receiver: Option<UnboundedReceiver<BleResult>>,
}

unsafe impl Send for JniScanHandleWrapper {}
unsafe impl Sync for JniScanHandleWrapper {}

#[async_trait]
impl ScanHandle for JniScanHandleWrapper {
    fn events(&mut self) -> Result<UnboundedReceiver<BleResult>, ScanError> {
        self.receiver.take().ok_or(ScanError::ShouldBeCalledOnlyOnce)
    }
    async fn stop_scanning(self: Box<Self>) -> Result<(), ScanError> {
        tokio::task::spawn_blocking(move || {
            discovery::stop_scan(self.handle)
        })
        .await
        .map_err(|_| ScanError::InternalError("Task join failed".to_string()))?
        .map_err(|_| ScanError::InternalError("Stop scan JNI failed".to_string()))
    }
}

struct JniAdvertiseHandleWrapper {
    handle: JniAdvertiseHandle,
}

unsafe impl Send for JniAdvertiseHandleWrapper {}
unsafe impl Sync for JniAdvertiseHandleWrapper {}

#[async_trait]
impl AdvertiseHandle for JniAdvertiseHandleWrapper {
    async fn stop_advertising(self: Box<Self>) -> Result<(), AdvertiseError> {
        tokio::task::spawn_blocking(move || {
            discovery::stop_advertise(self.handle)
        })
        .await
        .map_err(|_| AdvertiseError::InternalError("Task join failed".to_string()))?
        .map_err(|_| AdvertiseError::InternalError("Stop advertise JNI failed".to_string()))
    }
}

// Dummy implementations for L2CAP and GATT
struct DummyL2capServer;
impl L2capServer for DummyL2capServer {
    fn incoming_connections(
        &mut self,
    ) -> Result<UnboundedReceiver<Box<dyn L2capConnection>>, L2capConnectionError> {
        let (_, rx) = unbounded_channel();
        Ok(rx)
    }
    fn psm(&self) -> u16 {
        0
    }
    fn stop(self: Box<Self>) {}
}

struct DummyGattServer;
#[async_trait]
impl GattServer for DummyGattServer {
    async fn notify_characteristic(
        &self,
        client: Identifier,
        _characteristic: &crate::api::GattCharacteristic,
        _data: &[u8],
        _write_type: crate::api::GattWriteType,
    ) -> Result<(), GattError> {
        Err(GattError::PlatformError)
    }
    async fn stop(self: Box<Self>) -> Result<(), GattError> {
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
        Err(GattError::PlatformError)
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
}

#[allow(dead_code)]
struct DummyGattClient;
#[async_trait]
impl GattClient for DummyGattClient {
    async fn read_characteristic(
        &self,
        _characteristic: &crate::api::GattCharacteristic,
    ) -> Result<Vec<u8>, GattError> {
        Err(GattError::PlatformError)
    }

    async fn write_characteristic(
        &self,
        _characteristic: &crate::api::GattCharacteristic,
        _data: &[u8],
        _write_type: GattWriteType,
    ) -> Result<(), GattError> {
        Err(GattError::PlatformError)
    }

    async fn set_characteristic_notification(
        &self,
        _characteristic: &crate::api::GattCharacteristic,
        _enable: bool,
    ) -> Result<(), GattError> {
        Err(GattError::PlatformError)
    }

    async fn read_descriptor(
        &self,
        _descriptor: &crate::api::GattDescriptor,
    ) -> Result<Vec<u8>, GattError> {
        Err(GattError::PlatformError)
    }

    async fn write_descriptor(
        &self,
        _descriptor: &crate::api::GattDescriptor,
        _data: &[u8],
    ) -> Result<(), GattError> {
        Err(GattError::PlatformError)
    }

    fn get_services(&self) -> Result<Vec<GattService>, GattError> {
        Ok(vec![])
    }

    async fn disconnect(&self) -> Result<(), GattError> {
        Ok(())
    }

    fn event(
        &mut self,
    ) -> Result<UnboundedReceiver<Result<crate::api::GattClientEvent, GattError>>, GattError> {
        let (_, rx) = unbounded_channel();
        Ok(rx)
    }
}

struct DummyL2capConnection;
impl Read for DummyL2capConnection {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        Ok(0)
    }
}
impl Write for DummyL2capConnection {
    fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
        Ok(0)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl L2capConnection for DummyL2capConnection {
    fn close(self: Box<Self>) {}
    fn reader(&mut self) -> Result<Box<dyn Read + Send + Sync + 'static>, L2capConnectionError> {
        Err(L2capConnectionError::AlreadySubscribed)
    }
    fn writer(&mut self) -> Result<Box<dyn Write + Send + Sync + 'static>, L2capConnectionError> {
        Err(L2capConnectionError::AlreadySubscribed)
    }
}
