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

mod discovery;
mod l2cap;

use crate::api::identifier::{BleAddress, BleAddressType, Identifier};
use crate::api::uuids::BleUuid;
use crate::api::ScanError as ApiScanError;
use crate::api::{
    AdvertiseError, AdvertiseHandle, AdvertisePriority, AdvertiseRequest, BleApi, BleLibError,
    BleResult, BleState, Capabilities, GattClient, GattClientEvent, GattError, GattServer,
    GattServerEvent, GattService, GattStatus, GattWriteType, L2capConnection, L2capConnectionError,
    ScanHandle, ScanPriority, ScanRequest,
};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
pub use discovery::ble_ffi;
pub use discovery::ble_ffi::{
    ffi_advertise_result, FfiAdvertiseRequest, FfiAdvertiseResult, FfiScanRequest, FfiScanResult,
};
pub use discovery::{
    start_advertise, start_scan, stop_advertise, stop_scan, AdvertiseCallback,
    AdvertiseError as JniAdvertiseError, AdvertiseError as DiscoveryAdvertiseError,
    AdvertiseHandle as JniAdvertiseHandle, AdvertiseHandle as DiscoveryAdvertiseHandle,
    FfiScanHandle, ScanCallback, ScanError,
};
use jni::objects::{GlobalRef, JObject};
use jni::sys::jboolean;
use jni::{JNIEnv, JavaVM};
pub use l2cap::{
    create_l2cap_client_socket, start_l2cap_server, stop_l2cap_server, L2capError, L2capServer,
    L2capSocket,
};
use log::error;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::watch::Receiver;
use tokio::time::timeout;

/// Hold JVM and the reference to the object of BleFfi.
/// This is initialized by Java to call the FFI function
/// `Java_com_goog_android_nearby_bleffi_BleFfi_initRust`.
pub(crate) static BLE_ENV: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();

/// FFI function to initialize BLE in Rust.
/// This function must be called exactly once from the Java side.
/// # Arguments
///   * `env` - contains the JVM.
///   * `ble_ffi` - reference to the Java BleFfi object.
/// # Return
///   True if the initialization succeeds.
/// # Safety
/// The caller from Java must ensure `ble_ffi`.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfi_initRust(
    env: JNIEnv,
    ble_ffi: JObject,
) -> jboolean {
    if let Ok(jvm) = env.get_java_vm() {
        if let Ok(ble_ffi_ref) = env.new_global_ref(ble_ffi) {
            BLE_ENV.set((jvm, ble_ffi_ref)).is_ok().into()
        } else {
            false.into()
        }
    } else {
        false.into()
    }
}

fn parse_mac_address(addr: &str) -> Result<[u8; 6], ScanError> {
    let mut val = [0u8; 6];
    for (i, part) in addr.split(':').enumerate() {
        if let Some(element) = val.get_mut(i) {
            *element = u8::from_str_radix(part, 16).or(Err(ScanError::InvalidMacAddress))?;
        }
    }
    Ok(val)
}

fn convert_ffi_scan_result(
    ffi_result: FfiScanResult,
    service_uuid: BleUuid,
) -> Result<BleResult, ScanError> {
    let address = parse_mac_address(ffi_result.ble_address().to_str().unwrap_or_default())?;
    let identifier = Identifier::new(BleAddress::new(address, BleAddressType::Public));

    let mut data = HashMap::new();
    match ffi_result.scanDataType() {
        discovery::ble_ffi::ffi_scan_result::ScanDataType::ServiceData => {
            let _ = data.insert(service_uuid, ffi_result.data().to_vec());
        }
        discovery::ble_ffi::ffi_scan_result::ScanDataType::DeviceName => {
            // The fallback local name is Base64 URL-safe encoded to fit in BLE scan packets.
            let device_name = String::from_utf8(ffi_result.data().to_vec())
                .map_err(|_| ScanError::InvalidPayload)?;
            let decoded_data =
                STANDARD.decode(&device_name).map_err(|_| ScanError::InvalidPayload)?;
            let _ = data.insert(service_uuid, decoded_data);
        }
        // ScanDataType is an open proto-generated enum (represented as ScanDataType(i32) struct).
        // Wildcard match is mandatory to handle unknown values without compilation errors.
        _ => {}
    }

    Ok(BleResult {
        identifier,
        data,
        tx_power_level: Some(ffi_result.tx_power_level() as i16),
        rssi: Some(ffi_result.rssi() as i16),
    })
}

struct JniScanCallback {
    sender: UnboundedSender<BleResult>,
    service_uuid: BleUuid,
}

impl ScanCallback for JniScanCallback {
    fn on_result(&self, result: Result<FfiScanResult, ScanError>) {
        if let Ok(ffi_result) = result {
            if ffi_result.error_code() == discovery::ble_ffi::ffi_scan_result::ErrorCode::ScanOk {
                match convert_ffi_scan_result(ffi_result, self.service_uuid) {
                    Ok(ble_result) => {
                        if self.sender.send(ble_result).is_err() {
                            error!("Failed to send scan result");
                        }
                    }
                    Err(e) => error!("Failed to convert scan result: {e:?}"),
                }
            } else {
                error!("BLE scan error code: {:?}", ffi_result.error_code());
            }
        } else {
            error!("BLE scan error: {:?}", result.err());
        }
    }
}

struct JniAdvertiseCallback {
    sender: UnboundedSender<Result<(), AdvertiseError>>,
}

impl AdvertiseCallback for JniAdvertiseCallback {
    fn on_result(&self, result: Result<(), JniAdvertiseError>) {
        let api_result = result.map_err(|e| match e {
            JniAdvertiseError::BleEnvEmpty => {
                AdvertiseError::InternalError("BleEnvEmpty".to_string())
            }
            JniAdvertiseError::JniFail(e) => AdvertiseError::InternalError(e.to_string()),
            JniAdvertiseError::ProtoFail(e) => AdvertiseError::InternalError(e.to_string()),
            JniAdvertiseError::ProtoSerialize(e) => AdvertiseError::InternalError(e.to_string()),
            JniAdvertiseError::AdvertiseFail(code) => match code {
                ffi_advertise_result::ErrorCode::AdvertiseFailedDataTooLarge => {
                    AdvertiseError::InternalError("Data too large".to_string())
                }
                ffi_advertise_result::ErrorCode::AdvertiseFailedTooManyAdvertisers => {
                    AdvertiseError::TooManyAdvertisers
                }
                ffi_advertise_result::ErrorCode::AdvertiseFailedAlreadyStarted => {
                    AdvertiseError::FailedToStart
                }
                ffi_advertise_result::ErrorCode::AdvertiseFailedInternalError => {
                    AdvertiseError::FailedToStart
                }
                ffi_advertise_result::ErrorCode::AdvertiseFailedFeatureUnsupported => {
                    AdvertiseError::FeatureUnsupported
                }
                _ => AdvertiseError::FailedToStart,
            },
            JniAdvertiseError::NullHandle => AdvertiseError::FailedToStart,
        });
        let _ = self.sender.send(api_result);
    }
}

/// A handle to a JNI scan.
pub struct JniScanHandle {
    /// The FFI handle.
    pub ffi_handle: discovery::FfiScanHandle,
    /// The receiver for scan results.
    pub receiver: Option<UnboundedReceiver<BleResult>>,
}

#[async_trait]
impl ScanHandle for JniScanHandle {
    fn events(&mut self) -> Result<UnboundedReceiver<BleResult>, ApiScanError> {
        self.receiver.take().ok_or(ApiScanError::ShouldBeCalledOnlyOnce)
    }

    async fn stop_scanning(self: Box<Self>) -> Result<(), ApiScanError> {
        stop_scan(self.ffi_handle).map_err(|_| ApiScanError::FailedToStop)
    }
}

/// A handle to a JNI advertisement.

/// L2capServer Jni implementation.
pub struct JniL2capServer {
    /// The inner L2CAP server.
    pub server: L2capServer,
    incoming_connection_receiver: Option<UnboundedReceiver<Box<dyn crate::api::L2capConnection>>>,
    incoming_connection_task: tokio::task::JoinHandle<()>,
    runtime: Option<tokio::runtime::Runtime>,
}

impl crate::api::L2capServer for JniL2capServer {
    fn incoming_connections(
        &mut self,
    ) -> Result<UnboundedReceiver<Box<dyn crate::api::L2capConnection>>, L2capConnectionError> {
        self.incoming_connection_receiver.take().ok_or(L2capConnectionError::AlreadySubscribed)
    }

    fn psm(&self) -> u16 {
        match self.server.get_psm() {
            Ok(psm) => psm as u16,
            Err(e) => {
                error!("Failed to get PSM: {:?}", e);
                0
            }
        }
    }

    fn stop(mut self: Box<Self>) {
        self.incoming_connection_task.abort();
        let runtime = self.runtime.take();
        if let Err(err) = self.server.close() {
            error!("Close L2CAP server with error: {:?}", err);
        }
        if let Some(rt) = runtime {
            // `JniL2capServer` started a dedicated Runtime to accept connection,
            // which needs to be shutdown together with the server.
            // Note, in this case, the `incoming_connection_task` was a spawn_blocking task, and
            // `incoming_connection_task.abort()` is a noop.
            rt.shutdown_timeout(Duration::from_millis(500));
        }
    }
}

/// L2capConnection JNI implementation.
pub struct JniL2capConnection {
    /// The inner L2CAP socket.
    pub socket: L2capSocket,
    has_reader: bool,
    has_writer: bool,
}

impl crate::api::L2capConnection for JniL2capConnection {
    fn close(self: Box<Self>) {
        if let Err(err) = self.socket.close() {
            error!("Failed to close connection: {}", err);
        }
    }

    fn reader(&mut self) -> Result<Box<dyn Read + Send + Sync + 'static>, L2capConnectionError> {
        if self.has_reader {
            return Err(L2capConnectionError::AlreadySubscribed);
        }
        self.has_reader = true;
        Ok(Box::new(self.socket.clone()))
    }

    fn writer(&mut self) -> Result<Box<dyn Write + Send + Sync + 'static>, L2capConnectionError> {
        if self.has_writer {
            return Err(L2capConnectionError::AlreadySubscribed);
        }
        self.has_writer = true;
        Ok(Box::new(self.socket.clone()))
    }
}

/// JNI implementation of the `BleApi`.
pub struct JniBle {}

#[async_trait]
impl BleApi for JniBle {
    fn get(_request_timeout: Duration) -> Result<Self, BleLibError>
    where
        Self: Sized,
    {
        if BLE_ENV.get().is_some() {
            Ok(JniBle {})
        } else {
            Err(BleLibError::Internal(String::from("BLE_ENV is not initialized from Java")))
        }
    }

    fn clone_box(&self) -> Box<dyn BleApi> {
        Box::new(JniBle {})
    }

    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ApiScanError> {
        let mut ffi_request = FfiScanRequest::new();
        let uuid = request.scan_filter.uuid.uuid;
        ffi_request.set_uuid(
            uuid.to_uuid()
                .map_err(|_| ApiScanError::InternalError("Invalid UUID".to_string()))?
                .to_string(),
        );

        let priority = match request.scan_priority {
            ScanPriority::LowLatency => discovery::ble_ffi::ffi_scan_request::Priority::LowLatency,
            ScanPriority::Balanced => discovery::ble_ffi::ffi_scan_request::Priority::Balanced,
            ScanPriority::LowPower => discovery::ble_ffi::ffi_scan_request::Priority::LowPower,
            ScanPriority::Passive => discovery::ble_ffi::ffi_scan_request::Priority::Passive,
        };
        ffi_request.set_priority(priority);
        if let Some(service_data) = request.scan_filter.service_data {
            ffi_request.set_service_data(service_data.into_iter());
        }
        if let Some(service_data_mask) = request.scan_filter.service_data_mask {
            ffi_request.set_service_data_mask(service_data_mask);
        }

        let (tx, rx) = unbounded_channel();
        let callback = JniScanCallback { sender: tx, service_uuid: uuid };

        let ffi_handle =
            start_scan(ffi_request, callback).map_err(|_| ApiScanError::FailedToStart)?;

        Ok(Box::new(JniScanHandle { ffi_handle, receiver: Some(rx) }))
    }

    async fn start_advertise(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn crate::api::AdvertiseHandle>, AdvertiseError> {
        let (tx, mut rx) = unbounded_channel();
        let callback = JniAdvertiseCallback { sender: tx };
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

    fn start_l2cap_listening(
        &self,
    ) -> Result<Box<dyn crate::api::L2capServer>, L2capConnectionError> {
        let server = start_l2cap_server().map_err(|_| L2capConnectionError::ServerStartFailure)?;
        let server_clone = server.clone();

        let (sender, receiver) = unbounded_channel();

        let accept_loop = async move {
            loop {
                let server_for_blocking = server_clone.clone();
                let socket_result =
                    tokio::task::spawn_blocking(move || server_for_blocking.accept()).await;

                match socket_result {
                    Ok(Ok(socket)) => {
                        let conn =
                            JniL2capConnection { socket, has_reader: false, has_writer: false };
                        let connection: Box<dyn crate::api::L2capConnection> = Box::new(conn);
                        if sender.send(connection).is_err() {
                            break;
                        }
                    }
                    Ok(Err(e)) => {
                        error!("Accept failed: {:?}", e);
                        break;
                    }
                    Err(e) => {
                        error!("Join error: {:?}", e);
                        break;
                    }
                }
            }
        };

        let (task, runtime) = match tokio::runtime::Handle::try_current() {
            // Reuse the Tokio Runtime if start_l2cap_listening() is called from an async runtime.
            Ok(handle) => (handle.spawn(accept_loop), None),
            // Otherwise, start a new thread to wait and accept incoming L2CAP connections.
            // Note, we have to start a new thread to wait for incoming connections in this case
            // to avoid blocking the caller.
            Err(_) => {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| L2capConnectionError::ServerStartFailure)?;
                let task = rt.spawn(accept_loop);
                (task, Some(rt))
            }
        };

        Ok(Box::new(JniL2capServer {
            server,
            incoming_connection_receiver: Some(receiver),
            incoming_connection_task: task,
            runtime: runtime,
        }))
    }

    fn connect_to_ble_l2cap_server(
        &self,
        identifier: Identifier,
        psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        let mac_address = identifier.ble_address().to_ble_address_string();
        let socket = create_l2cap_client_socket(&mac_address, psm as i32)
            .map_err(|_| L2capConnectionError::FailedToConnect)?;
        socket.connect().map_err(|_| L2capConnectionError::FailedToConnect)?;
        Ok(Box::new(JniL2capConnection { socket, has_reader: false, has_writer: false }))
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
        Err(GattError::ServerStartFailed)
    }
}

fn convert_advertise_request(
    request: AdvertiseRequest,
) -> Result<FfiAdvertiseRequest, AdvertiseError> {
    let mut proto_request = FfiAdvertiseRequest::new();
    let (uuid, data) = request.data.iter().next().ok_or(AdvertiseError::FailedToStart)?;
    proto_request.set_uuid(uuid.to_string());
    proto_request.set_data(data.clone());
    proto_request.set_is_connectable(request.is_connectable);
    proto_request.set_is_extended(request.is_extended_adv);
    proto_request.set_priority(match request.priority {
        AdvertisePriority::LowLatency => ble_ffi::ffi_advertise_request::Priority::LowLatency,
        AdvertisePriority::Balanced => ble_ffi::ffi_advertise_request::Priority::Balanced,
        AdvertisePriority::LowPower => ble_ffi::ffi_advertise_request::Priority::LowPower,
    });
    Ok(proto_request)
}

struct JniAdvertiseHandleWrapper {
    handle: discovery::AdvertiseHandle,
}

unsafe impl Send for JniAdvertiseHandleWrapper {}
unsafe impl Sync for JniAdvertiseHandleWrapper {}

#[async_trait]
impl crate::api::AdvertiseHandle for JniAdvertiseHandleWrapper {
    async fn stop_advertising(self: Box<Self>) -> Result<(), AdvertiseError> {
        tokio::task::spawn_blocking(move || discovery::stop_advertise(self.handle))
            .await
            .map_err(|_| AdvertiseError::InternalError("Task join failed".to_string()))?
            .map_err(|_| AdvertiseError::InternalError("Stop advertise JNI failed".to_string()))
    }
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
