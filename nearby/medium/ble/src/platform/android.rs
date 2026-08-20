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

/// FFI export needs to be public.
pub mod ffi;

use crate::api::identifier::{BleAddress, BleAddressType, Identifier};
use crate::api::uuids::BleUuid;
use crate::api::{
    AdvertiseError, AdvertiseHandle, AdvertiseRequest, BleApi, BleLibError, BleResult, BleState,
    Capabilities, GattClient, GattClientEvent, GattError, GattServer, GattServerEvent, GattService,
    L2capConnection, L2capConnectionError, L2capServer, ScanError, ScanHandle, ScanRequest,
};
use crate::platform::android::ffi::{
    AdvertisingEventFfi, AdvertisingHandleFfi, AdvertisingRequestFfi, GattCharacteristicFfi,
    GattCharacteristicPermissionsFfi, GattCharacteristicPropertiesFfi, GattClientEventFfi,
    GattClientFfi, GattConnectionStateFfi, GattDescriptorFfi, GattErrorFfi, GattServerEventFfi,
    GattServerFfi, GattServiceFfi, GattWriteTypeFfi, L2capConnectionToken, L2capServerFfi,
    ScanDataType, ScanEventFfi, ScanEventReceiver, ScanResultFfi,
};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use log::{info, warn};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::num::ParseIntError;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::sync::watch::Receiver;
use tokio::task::JoinHandle;

fn ble_uuid_from_vec(vec: &[u8]) -> BleUuid {
    match vec.len() {
        16 => {
            let mut bytes = [0u8; 16];
            bytes.copy_from_slice(vec);
            BleUuid::Uuid128(bytes)
        }
        _ => {
            warn!(
                "Invalid UUID length: {}, using nil UUID. Only 16-byte UUIDs are supported.",
                vec.len()
            );
            BleUuid::Uuid128([0; 16])
        }
    }
}

static BLE: OnceLock<Arc<dyn ffi::BleFfi>> = OnceLock::new();

/// Sets up the BLE FFI.
///
/// This function is called by the FFI layer to provide the Android implementation of the `BleFfi`
/// trait. It should be called before any other BLE operations are performed.
pub fn setup_ble(ble: Arc<dyn ffi::BleFfi>) {
    info!("Initializing BLE Android dependencies");
    _ = BLE.set(ble);
}

/// Android implementation of the `BleApi`.
pub(crate) struct AndroidBle {}

#[async_trait]
impl BleApi for AndroidBle {
    fn get(_request_timeout: Duration) -> Result<Self, BleLibError>
    where
        Self: Sized,
    {
        Ok(Self {})
    }

    fn clone_box(&self) -> Box<dyn BleApi> {
        Box::new(AndroidBle {})
    }

    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError> {
        #[allow(clippy::expect_used)]
        let ble = BLE.get().expect("Android BLE not initialized");
        let uuid = request.scan_filter.uuid.uuid;
        info!("AndroidBle starting scan for BLE UUID: {:?}", uuid);
        let event_receiver =
            ble.start_scan(request.into()).map_err(|_| ScanError::FailedToStart)?;
        info!("AndroidBle successfully started scan for BLE UUID: {:?}", uuid);
        Ok(Box::new(ScanHandleImpl::new(uuid, event_receiver)))
    }

    async fn start_advertise(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError> {
        #[allow(clippy::expect_used)]
        let ble = BLE.get().expect("Android BLE not initialized");
        let request_ffi: AdvertisingRequestFfi =
            request.try_into().map_err(|_| AdvertiseError::FailedToStart)?;
        info!("AndroidBle starting advertise for service UUID: {:?}", request_ffi.service_uuid);
        let handle =
            ble.start_advertising(request_ffi).map_err(|_| AdvertiseError::FailedToStart)?;
        let Some(event) = handle.event().await else { return Err(AdvertiseError::FailedToStart) };
        if event == AdvertisingEventFfi::StartFailure {
            warn!("AndroidBle advertise failed to start");
            return Err(AdvertiseError::FailedToStart);
        }
        info!("AndroidBle successfully started advertise");
        Ok(Box::new(AdvertiseHandleImpl { handle }))
    }

    fn start_l2cap_listening(&self) -> Result<Box<dyn L2capServer>, L2capConnectionError> {
        #[allow(clippy::expect_used)]
        let ble = BLE.get().expect("Android BLE not initialized");
        let server =
            ble.start_l2cap_server().map_err(|_| L2capConnectionError::ServerStartFailure)?;
        Ok(Box::new(L2capServerImpl::new(server)))
    }

    fn connect_to_ble_l2cap_server(
        &self,
        identifier: Identifier,
        psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        #[allow(clippy::expect_used)]
        let ble = BLE.get().expect("Android BLE not initialized");
        let address = identifier.ble_address().to_ble_address_string();
        let token =
            ble.l2cap_connect(address, psm).map_err(|_| L2capConnectionError::FailedToConnect)?;
        Ok(Box::new(L2capConnectionImpl::new(token)))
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

    fn connect_gatt(&self, identifier: Identifier) -> Result<Box<dyn GattClient>, GattError> {
        #[allow(clippy::expect_used)]
        let ble = BLE.get().expect("Android BLE not initialized");
        let address = identifier.ble_address().to_ble_address_string();
        let client_ffi = ble.connect_gatt(address).map_err(GattError::from)?;
        Ok(Box::new(GattClientImpl::new(client_ffi)))
    }

    fn start_gatt_server(&self, service: GattService) -> Result<Box<dyn GattServer>, GattError> {
        #[allow(clippy::expect_used)]
        let ble = BLE.get().expect("Android BLE not initialized");
        let service_ffi: GattServiceFfi = service.into();
        let server_ffi = ble.start_gatt_server(service_ffi).map_err(GattError::from)?;
        Ok(Box::new(GattServerImpl::new(server_ffi)))
    }
}

impl From<GattErrorFfi> for GattError {
    fn from(error: GattErrorFfi) -> Self {
        match error {
            GattErrorFfi::DeviceNotFound => GattError::DeviceNotFound,
            GattErrorFfi::ServiceNotFound => GattError::ServiceNotFound,
            GattErrorFfi::CharacteristicNotFound => GattError::CharacteristicNotFound,
            GattErrorFfi::DescriptorNotFound => GattError::DescriptorNotFound,
            GattErrorFfi::OperationNotPermitted => GattError::OperationNotPermitted,
            GattErrorFfi::BluetoothDisabled => GattError::BluetoothDisabled,
            GattErrorFfi::ConnectionTimeout => GattError::ConnectionTimeout,
            GattErrorFfi::InsufficientAuthentication => GattError::InsufficientAuthentication,
            GattErrorFfi::InsufficientAuthorization => GattError::InsufficientAuthorization,
            GattErrorFfi::ServiceAlreadyExists => GattError::ServiceAlreadyExists,
            GattErrorFfi::CharacteristicAlreadyExists => GattError::CharacteristicAlreadyExists,
            GattErrorFfi::PlatformError => GattError::PlatformError,
            GattErrorFfi::ServerStartFailed => GattError::ServerStartFailed,
            GattErrorFfi::ServerStopFailed => GattError::ServerStopFailed,
            GattErrorFfi::SubscriptionFailed => GattError::SubscriptionFailed,
            GattErrorFfi::NotificationFailed => GattError::NotificationFailed,
            GattErrorFfi::ReadFailed => GattError::ReadFailed,
            GattErrorFfi::WriteFailed => GattError::WriteFailed,
            GattErrorFfi::InvalidHandle => GattError::InvalidHandle,
            GattErrorFfi::InternalError => GattError::InternalError,
        }
    }
}

impl From<crate::api::GattStatus> for ffi::GattStatusFfi {
    fn from(status: crate::api::GattStatus) -> Self {
        match status {
            crate::api::GattStatus::Success => ffi::GattStatusFfi::Success,
            crate::api::GattStatus::Failure => ffi::GattStatusFfi::Failure,
        }
    }
}

impl From<ffi::GattStatusFfi> for crate::api::GattStatus {
    fn from(status: ffi::GattStatusFfi) -> Self {
        match status {
            ffi::GattStatusFfi::Success => crate::api::GattStatus::Success,
            ffi::GattStatusFfi::Failure => crate::api::GattStatus::Failure,
        }
    }
}

// API to FFI conversions
impl From<crate::api::GattCharacteristicProperties> for GattCharacteristicPropertiesFfi {
    fn from(props: crate::api::GattCharacteristicProperties) -> Self {
        GattCharacteristicPropertiesFfi { bits: props.bits() }
    }
}

impl From<crate::api::GattCharacteristicPermissions> for GattCharacteristicPermissionsFfi {
    fn from(perms: crate::api::GattCharacteristicPermissions) -> Self {
        GattCharacteristicPermissionsFfi { bits: perms.bits() }
    }
}

impl From<crate::api::GattDescriptor> for GattDescriptorFfi {
    fn from(desc: crate::api::GattDescriptor) -> Self {
        GattDescriptorFfi {
            handle: desc.handle.unwrap_or(0),
            char_handle: desc.char_handle.unwrap_or(0),
            uuid: desc.uuid.to_bytes().to_vec(),
            permissions: desc.permissions.into(),
        }
    }
}

impl From<crate::api::GattCharacteristic> for GattCharacteristicFfi {
    fn from(char: crate::api::GattCharacteristic) -> Self {
        GattCharacteristicFfi {
            handle: char.handle.unwrap_or(0),
            service_handle: char.service_handle.unwrap_or(0),
            uuid: char.uuid.to_bytes().to_vec(),
            properties: char.properties.into(),
            permissions: char.permissions.into(),
            descriptors: char.descriptors.into_iter().map(|d| d.into()).collect(),
        }
    }
}

impl From<crate::api::GattService> for GattServiceFfi {
    fn from(service: crate::api::GattService) -> Self {
        GattServiceFfi {
            handle: service.handle.unwrap_or(0),
            uuid: service.uuid.to_bytes().to_vec(),
            characteristics: service.characteristics.into_iter().map(|c| c.into()).collect(),
            is_primary: service.is_primary.unwrap_or(false),
        }
    }
}

// FFI to API conversions
impl From<GattCharacteristicPermissionsFfi> for crate::api::GattCharacteristicPermissions {
    fn from(perms: GattCharacteristicPermissionsFfi) -> Self {
        crate::api::GattCharacteristicPermissions::from_bits_truncate(perms.bits)
    }
}

impl From<GattCharacteristicPropertiesFfi> for crate::api::GattCharacteristicProperties {
    fn from(props: GattCharacteristicPropertiesFfi) -> Self {
        crate::api::GattCharacteristicProperties::from_bits_truncate(props.bits)
    }
}

impl From<GattDescriptorFfi> for crate::api::GattDescriptor {
    fn from(desc: GattDescriptorFfi) -> Self {
        crate::api::GattDescriptor {
            handle: Some(desc.handle),
            char_handle: Some(desc.char_handle),
            uuid: ble_uuid_from_vec(&desc.uuid),
            permissions: desc.permissions.into(),
        }
    }
}

impl From<GattCharacteristicFfi> for crate::api::GattCharacteristic {
    fn from(char: GattCharacteristicFfi) -> Self {
        crate::api::GattCharacteristic {
            handle: Some(char.handle),
            service_handle: Some(char.service_handle),
            uuid: ble_uuid_from_vec(&char.uuid),
            properties: char.properties.into(),
            permissions: char.permissions.into(),
            descriptors: char.descriptors.into_iter().map(|d| d.into()).collect(),
        }
    }
}

impl From<GattServiceFfi> for crate::api::GattService {
    fn from(service: GattServiceFfi) -> Self {
        crate::api::GattService {
            uuid: ble_uuid_from_vec(&service.uuid),
            characteristics: service.characteristics.into_iter().map(|c| c.into()).collect(),
            handle: Some(service.handle),
            is_primary: Some(service.is_primary),
        }
    }
}

/// Implementation of `ScanHandle` for Android.
///
/// This struct is responsible for managing a BLE scan session. It holds the FFI event receiver,
/// a task for listening to scan results, and a channel for forwarding the results to the client.
struct ScanHandleImpl {
    event_receiver: Arc<dyn ScanEventReceiver>,
    result_listening_task: JoinHandle<()>,
    scan_result_receiver: Option<UnboundedReceiver<BleResult>>,
}

#[async_trait]
impl ScanHandle for ScanHandleImpl {
    fn events(&mut self) -> Result<UnboundedReceiver<BleResult>, ScanError> {
        self.scan_result_receiver.take().ok_or(ScanError::ShouldBeCalledOnlyOnce)
    }

    async fn stop_scanning(self: Box<Self>) -> Result<(), ScanError> {
        self.event_receiver.stop_scan();
        Ok(())
    }
}

impl Drop for ScanHandleImpl {
    fn drop(&mut self) {
        self.event_receiver.stop_scan();
        self.result_listening_task.abort();
    }
}

impl ScanHandleImpl {
    /// Creates a new `ScanHandleImpl`.
    ///
    /// This function initializes the scan result channel and starts a task to listen for scan
    /// events from the FFI.
    fn new(ble_uuid: BleUuid, event_receiver: Arc<dyn ScanEventReceiver>) -> Self {
        let (scan_result_sender, scan_result_receiver) = mpsc::unbounded_channel();

        let result_listening_task =
            Self::listen_to_scan_events(ble_uuid, event_receiver.clone(), scan_result_sender);

        Self {
            event_receiver,
            result_listening_task,
            scan_result_receiver: Some(scan_result_receiver),
        }
    }

    /// Listens to scan events from the FFI and forwards them to the `scan_result_sender`.
    ///
    /// This function runs in a separate task and continuously polls for scan events. It converts
    /// the FFI scan results to the `BleResult` type and sends them through the channel.
    fn listen_to_scan_events(
        ble_uuid: BleUuid,
        event_receiver: Arc<dyn ScanEventReceiver>,
        scan_result_sender: UnboundedSender<BleResult>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            info!("ScanHandleImpl: starting listening to scan events for BLE UUID {:?}", ble_uuid);
            while let Some(event) = event_receiver.event().await {
                match event {
                    ScanEventFfi::Result(result) => {
                        info!(
                            "ScanHandleImpl: received scan event result from address: {}",
                            result.ble_address
                        );
                        let Some(ble_result) = Self::convert_result(ble_uuid, result) else {
                            continue;
                        };
                        if scan_result_sender.send(ble_result).is_err() {
                            warn!("Failed to send result");
                            break;
                        }
                    }
                    ScanEventFfi::StartFailure => {
                        warn!("ScanHandleImpl received ScanEventFfi::StartFailure");
                        break;
                    }
                }
            }
        })
    }

    /// Converts a `ScanResultFfi` to a `BleResult`.
    ///
    /// This function parses the BLE address and extracts the service data or device name from the
    /// scan result.
    fn convert_result(ble_uuid: BleUuid, result: ScanResultFfi) -> Option<BleResult> {
        let address = Self::parse_address(&result.ble_address)?;
        let data = match result.data_type {
            ScanDataType::ServiceData => result.data,
            ScanDataType::DeviceName => {
                let device_name = String::from_utf8(result.data).ok()?;
                // Align with Unified Protocol spec: decode the fallback device name from standard
                // Base64 (reconciling with the broadcaster's encoding).
                STANDARD.decode(&device_name).ok()?
            }
        };

        Some(BleResult {
            identifier: Identifier::new(address),
            data: HashMap::from([(ble_uuid, data)]),
            tx_power_level: result.tx_power_level.into(),
            rssi: result.rssi.into(),
        })
    }

    /// Converts Android BLE address string like "00:11:22:33:FF:EE" to bytes.
    fn parse_address(address: &str) -> Option<BleAddress> {
        let bytes: Result<Vec<u8>, ParseIntError> =
            address.split(':').map(|hex| u8::from_str_radix(hex, 16)).collect();
        let Ok(bytes) = bytes else { return None };
        let bytes: [u8; 6] = bytes.try_into().ok()?;
        Some(BleAddress::new(bytes, BleAddressType::Random))
    }
}

/// Implementation of `AdvertiseHandle` for Android.
///
/// This struct is responsible for managing a BLE advertising session. It holds the FFI advertising
/// handle, which is used to stop the advertising.
struct AdvertiseHandleImpl {
    handle: Arc<dyn AdvertisingHandleFfi>,
}

#[async_trait]
impl AdvertiseHandle for AdvertiseHandleImpl {
    async fn stop_advertising(self: Box<Self>) -> Result<(), AdvertiseError> {
        self.handle.stop_advertising();
        Ok(())
    }
}

struct L2capServerImpl {
    server: Arc<dyn L2capServerFfi>,
    incoming_connection_receiver: Option<UnboundedReceiver<Box<dyn L2capConnection>>>,
    incoming_connection_task: JoinHandle<()>,
}

impl Drop for L2capServerImpl {
    fn drop(&mut self) {
        self.incoming_connection_task.abort();
    }
}

impl L2capServer for L2capServerImpl {
    fn incoming_connections(
        &mut self,
    ) -> Result<UnboundedReceiver<Box<dyn L2capConnection>>, L2capConnectionError> {
        self.incoming_connection_receiver.take().ok_or(L2capConnectionError::AlreadySubscribed)
    }

    fn psm(&self) -> u16 {
        self.server.psm()
    }

    fn stop(self: Box<Self>) {
        self.server.stop();
    }
}

impl L2capServerImpl {
    fn new(server: Arc<dyn L2capServerFfi>) -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        let incoming_connection_task = Self::monitor_incoming_connections(server.clone(), sender);
        Self { server, incoming_connection_receiver: Some(receiver), incoming_connection_task }
    }

    fn monitor_incoming_connections(
        server: Arc<dyn L2capServerFfi>,
        sender: UnboundedSender<Box<dyn L2capConnection>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(token) = server.incoming_connection().await {
                if sender.send(Box::new(L2capConnectionImpl::new(token))).is_err() {
                    warn!("Failed to send incoming connection");
                    break;
                }
            }
        })
    }
}

struct L2capConnectionImpl {
    token: L2capConnectionToken,
    reader: Option<L2capReader>,
    writer: Option<L2capWriter>,
}

impl Drop for L2capConnectionImpl {
    fn drop(&mut self) {
        info!("Closing L2cap connection");
        #[allow(clippy::expect_used)]
        let ble = BLE.get().expect("Android BLE not initialized");
        ble.l2cap_close(self.token);
    }
}

struct L2capReader {
    token: L2capConnectionToken,
}

impl Read for L2capReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        #[allow(clippy::expect_used)]
        let ble = BLE.get().expect("Android BLE not initialized");
        let data = ble.l2cap_read(self.token, buf.len() as u32).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Failed to read from device")
        })?;
        // SAFETY: data read should always less than or equal to the size given.
        #[allow(clippy::expect_used)]
        let writable_buf =
            buf.get_mut(..data.len()).expect("Write buffer size should be larger than data.");
        writable_buf.copy_from_slice(&data);
        Ok(data.len())
    }
}

struct L2capWriter {
    token: L2capConnectionToken,
}

impl Write for L2capWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        #[allow(clippy::expect_used)]
        let ble = BLE.get().expect("Android BLE not initialized");
        let data: Vec<u8> = buf.to_vec();
        ble.l2cap_write(self.token, data).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Failed to write to device")
        })?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        #[allow(clippy::expect_used)]
        let ble = BLE.get().expect("Android BLE not initialized");
        ble.l2cap_flush(self.token);
        Ok(())
    }
}

impl L2capConnection for L2capConnectionImpl {
    fn close(self: Box<Self>) {
        // Self will be dropped, and connection will be closed.
    }

    fn reader(&mut self) -> Result<Box<dyn Read + Send + Sync + 'static>, L2capConnectionError> {
        let reader = self.reader.take().ok_or(L2capConnectionError::AlreadySubscribed)?;
        Ok(Box::new(reader))
    }

    fn writer(&mut self) -> Result<Box<dyn Write + Send + Sync + 'static>, L2capConnectionError> {
        let writer = self.writer.take().ok_or(L2capConnectionError::AlreadySubscribed)?;
        Ok(Box::new(writer))
    }
}

impl L2capConnectionImpl {
    fn new(token: L2capConnectionToken) -> Self {
        L2capConnectionImpl {
            token,
            reader: Some(L2capReader { token }),
            writer: Some(L2capWriter { token }),
        }
    }
}

struct GattClientImpl {
    ffi: Arc<dyn GattClientFfi>,
    event_task: Option<JoinHandle<()>>,
}

impl GattClientImpl {
    fn new(ffi: Arc<dyn GattClientFfi>) -> Self {
        Self { ffi, event_task: None }
    }
}

impl Drop for GattClientImpl {
    fn drop(&mut self) {
        if let Some(task) = self.event_task.take() {
            task.abort();
        }
    }
}

#[async_trait]
impl GattClient for GattClientImpl {
    async fn read_characteristic(
        &self,
        characteristic: &crate::api::GattCharacteristic,
    ) -> Result<Vec<u8>, GattError> {
        let handle = characteristic.handle.ok_or(GattError::InvalidHandle)?;
        self.ffi
            .read_characteristic(handle, characteristic.uuid.to_bytes().to_vec())
            .await
            .map_err(GattError::from)
    }

    async fn write_characteristic(
        &self,
        characteristic: &crate::api::GattCharacteristic,
        data: &[u8],
        write_type: crate::api::GattWriteType,
    ) -> Result<(), GattError> {
        let handle = characteristic.handle.ok_or(GattError::InvalidHandle)?;
        self.ffi
            .write_characteristic(
                handle,
                characteristic.uuid.to_bytes().to_vec(),
                data.to_vec(),
                write_type.into(),
            )
            .await
            .map_err(GattError::from)
    }

    async fn set_characteristic_notification(
        &self,
        characteristic: &crate::api::GattCharacteristic,
        enable: bool,
    ) -> Result<(), GattError> {
        let handle = characteristic.handle.ok_or(GattError::InvalidHandle)?;
        self.ffi
            .set_characteristic_notification(
                handle,
                characteristic.uuid.to_bytes().to_vec(),
                enable,
            )
            .await
            .map_err(GattError::from)
    }

    async fn read_descriptor(
        &self,
        descriptor: &crate::api::GattDescriptor,
    ) -> Result<Vec<u8>, GattError> {
        let handle = descriptor.handle.ok_or(GattError::InvalidHandle)?;
        self.ffi
            .read_descriptor(handle, descriptor.uuid.to_bytes().to_vec())
            .await
            .map_err(GattError::from)
    }

    async fn write_descriptor(
        &self,
        descriptor: &crate::api::GattDescriptor,
        data: &[u8],
    ) -> Result<(), GattError> {
        let handle = descriptor.handle.ok_or(GattError::InvalidHandle)?;
        self.ffi
            .write_descriptor(handle, descriptor.uuid.to_bytes().to_vec(), data.to_vec())
            .await
            .map_err(GattError::from)
    }

    fn get_services(&self) -> Result<Vec<GattService>, GattError> {
        let services_ffi = self.ffi.get_services().map_err(GattError::from)?;
        Ok(services_ffi.into_iter().map(|s| s.into()).collect())
    }

    async fn disconnect(&self) -> Result<(), GattError> {
        self.ffi.disconnect().await.map_err(GattError::from)
    }

    fn event(
        &mut self,
    ) -> Result<UnboundedReceiver<Result<GattClientEvent, GattError>>, GattError> {
        // Abort existing task if any
        if let Some(task) = self.event_task.take() {
            task.abort();
        }
        let (sender, receiver) = mpsc::unbounded_channel();
        let ffi = self.ffi.clone();
        let task = tokio::spawn(async move {
            loop {
                match ffi.event().await {
                    Some(event_ffi) => {
                        if sender.send(Ok(event_ffi.into())).is_err() {
                            warn!("Failed to send GattClientEvent");
                            break;
                        }
                    }
                    None => {
                        warn!("GATT client event stream closed.");
                        break;
                    }
                }
            }
        });
        self.event_task = Some(task);
        Ok(receiver)
    }
}

// Conversion for GattWriteType
impl From<crate::api::GattWriteType> for GattWriteTypeFfi {
    fn from(write_type: crate::api::GattWriteType) -> Self {
        match write_type {
            crate::api::GattWriteType::WithResponse => GattWriteTypeFfi::WithResponse,
            crate::api::GattWriteType::WithoutResponse => GattWriteTypeFfi::WithoutResponse,
        }
    }
}

impl From<GattConnectionStateFfi> for crate::api::GattConnectionState {
    fn from(state: GattConnectionStateFfi) -> Self {
        match state {
            GattConnectionStateFfi::Connected => crate::api::GattConnectionState::Connected,
            GattConnectionStateFfi::Disconnected => crate::api::GattConnectionState::Disconnected,
        }
    }
}

impl From<GattClientEventFfi> for crate::api::GattClientEvent {
    fn from(event: GattClientEventFfi) -> Self {
        match event {
            GattClientEventFfi::Notification { handle, uuid, data } => {
                crate::api::GattClientEvent::Notification {
                    handle,
                    uuid: ble_uuid_from_vec(&uuid),
                    data,
                }
            }
            GattClientEventFfi::MtuChanged { mtu } => {
                crate::api::GattClientEvent::MtuChanged { mtu: mtu as usize }
            }
            GattClientEventFfi::ConnectionStateChanged { state } => {
                crate::api::GattClientEvent::ConnectionStateChanged { state: state.into() }
            }
            GattClientEventFfi::ServicesDiscovered => {
                crate::api::GattClientEvent::ServicesDiscovered
            }
        }
    }
}

struct GattServerImpl {
    ffi: Arc<dyn GattServerFfi>,
    event_task: Option<JoinHandle<()>>,
}

impl GattServerImpl {
    fn new(ffi: Arc<dyn GattServerFfi>) -> Self {
        Self { ffi, event_task: None }
    }
}

impl Drop for GattServerImpl {
    fn drop(&mut self) {
        if let Some(task) = self.event_task.take() {
            task.abort();
        }
    }
}

#[async_trait]
impl GattServer for GattServerImpl {
    async fn notify_characteristic(
        &self,
        client: Identifier,
        characteristic: &crate::api::GattCharacteristic,
        data: &[u8],
        write_type: crate::api::GattWriteType,
    ) -> Result<(), GattError> {
        let handle = characteristic.handle.ok_or(GattError::InvalidHandle)?;
        let ble_address = client.ble_address().to_ble_address_string();
        self.ffi
            .notify_characteristic(
                ble_address,
                handle,
                characteristic.uuid.to_bytes().to_vec(),
                data.to_vec(),
                write_type.into(),
            )
            .await
            .map_err(GattError::from)
    }

    async fn stop(self: Box<Self>) -> Result<(), GattError> {
        self.ffi.stop().await.map_err(GattError::from)
    }

    async fn send_response(
        &self,
        client: Identifier,
        request_id: i32,
        status: crate::api::GattStatus,
        offset: i32,
        value: Option<&[u8]>,
    ) -> Result<(), GattError> {
        let ble_address = client.ble_address().to_ble_address_string();
        self.ffi
            .send_response(
                ble_address,
                request_id,
                status.into(),
                offset,
                value.map(|v| v.to_vec()),
            )
            .await
            .map_err(GattError::from)
    }

    fn get_services(&self) -> Result<Vec<GattService>, GattError> {
        let services_ffi = self.ffi.get_services().map_err(GattError::from)?;
        Ok(services_ffi.into_iter().map(|s| s.into()).collect())
    }

    fn event(
        &mut self,
    ) -> Result<UnboundedReceiver<Result<GattServerEvent, GattError>>, GattError> {
        // Abort existing task if any
        if let Some(task) = self.event_task.take() {
            task.abort();
        }
        let (sender, receiver) = mpsc::unbounded_channel();
        let ffi = self.ffi.clone();
        let task = tokio::spawn(async move {
            loop {
                match ffi.event().await {
                    Some(event_ffi) => {
                        if sender.send(Ok(event_ffi.into())).is_err() {
                            warn!("Failed to send GattServerEvent");
                            break;
                        }
                    }
                    None => {
                        warn!("GATT server event stream closed.");
                        break;
                    }
                }
            }
        });
        self.event_task = Some(task);
        Ok(receiver)
    }
}

impl From<GattServerEventFfi> for crate::api::GattServerEvent {
    fn from(event: GattServerEventFfi) -> Self {
        match event {
            GattServerEventFfi::ClientConnectionStateChanged { ble_address, state } => {
                let client_addr =
                    ScanHandleImpl::parse_address(&ble_address).unwrap_or_else(|| {
                        warn!("Failed to parse BLE address from string: {ble_address}");
                        BleAddress::new([0; 6], BleAddressType::Public)
                    });
                crate::api::GattServerEvent::ClientConnectionStateChanged {
                    state: crate::api::GattServerConnectionState {
                        client: Identifier::new(client_addr),
                        state: state.into(),
                    },
                }
            }
            GattServerEventFfi::CharacteristicWriteRequest {
                ble_address,
                request_id,
                handle,
                uuid,
                offset,
                data,
            } => {
                let client_addr =
                    ScanHandleImpl::parse_address(&ble_address).unwrap_or_else(|| {
                        warn!("Failed to parse BLE address from string: {ble_address}");
                        BleAddress::new([0; 6], BleAddressType::Public)
                    });
                crate::api::GattServerEvent::CharacteristicWriteRequest {
                    client: Identifier::new(client_addr),
                    request_id,
                    handle,
                    uuid: ble_uuid_from_vec(&uuid),
                    offset,
                    data,
                }
            }
            GattServerEventFfi::CharacteristicReadRequest {
                ble_address,
                request_id,
                handle,
                uuid,
                offset,
            } => {
                let client_addr =
                    ScanHandleImpl::parse_address(&ble_address).unwrap_or_else(|| {
                        warn!("Failed to parse BLE address from string: {ble_address}");
                        BleAddress::new([0; 6], BleAddressType::Public)
                    });
                crate::api::GattServerEvent::CharacteristicReadRequest {
                    client: Identifier::new(client_addr),
                    request_id,
                    handle,
                    uuid: ble_uuid_from_vec(&uuid),
                    offset,
                }
            }
            GattServerEventFfi::DescriptorReadRequest {
                ble_address,
                request_id,
                handle,
                uuid,
                offset,
            } => {
                let client_addr =
                    ScanHandleImpl::parse_address(&ble_address).unwrap_or_else(|| {
                        warn!("Failed to parse BLE address from string: {ble_address}");
                        BleAddress::new([0; 6], BleAddressType::Public)
                    });
                crate::api::GattServerEvent::DescriptorReadRequest {
                    client: Identifier::new(client_addr),
                    request_id,
                    handle,
                    uuid: ble_uuid_from_vec(&uuid),
                    offset,
                }
            }
            GattServerEventFfi::DescriptorWriteRequest {
                ble_address,
                request_id,
                handle,
                uuid,
                offset,
                data,
            } => {
                let client_addr =
                    ScanHandleImpl::parse_address(&ble_address).unwrap_or_else(|| {
                        warn!("Failed to parse BLE address from string: {ble_address}");
                        BleAddress::new([0; 6], BleAddressType::Public)
                    });
                crate::api::GattServerEvent::DescriptorWriteRequest {
                    client: Identifier::new(client_addr),
                    request_id,
                    handle,
                    uuid: ble_uuid_from_vec(&uuid),
                    offset,
                    data,
                }
            }
            GattServerEventFfi::MtuChanged { ble_address, mtu } => {
                let client_addr =
                    ScanHandleImpl::parse_address(&ble_address).unwrap_or_else(|| {
                        warn!("Failed to parse BLE address from string: {ble_address}");
                        BleAddress::new([0; 6], BleAddressType::Public)
                    });
                crate::api::GattServerEvent::MtuChanged {
                    client: Identifier::new(client_addr),
                    mtu: mtu as usize,
                }
            }
        }
    }
}
