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

use crate::api::{AdvertisePriority, AdvertiseRequest, ScanPriority, ScanRequest};
use async_trait::async_trait;
use std::sync::Arc;

/// A foreign interface for Bluetooth Low Energy (BLE) operations, providing
/// an abstraction over the platform-specific BLE APIs. This trait is implemented
/// on the Kotlin side and passed to the Rust core through `setup_dependencies`.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait BleFfi: Send + Sync + std::fmt::Debug {
    /// Starts a BLE scan with the given filter.
    ///
    /// On success, returns a `ScanEventReceiver` that can be used to retrieve
    /// scan events and manage the lifecycle of the scan session. On failure,
    /// returns a `ScanError`.
    fn start_scan(&self, filter: ScanRequestFfi) -> Result<Arc<dyn ScanEventReceiver>, ScanError>;

    /// Starts a BLE advertisement.
    fn start_advertising(
        &self,
        request: AdvertisingRequestFfi,
    ) -> Result<Arc<dyn AdvertisingHandleFfi>, AdvertisingError>;

    /// Starts an L2CAP server.
    fn start_l2cap_server(&self) -> Result<Arc<dyn L2capServerFfi>, L2capConnectionError>;

    /// Connects to the given remote device through L2CAP.
    fn l2cap_connect(
        &self,
        ble_address: String,
        psm: u16,
    ) -> Result<L2capConnectionToken, L2capConnectionError>;

    /// Reads data from an L2CAP connection.
    fn l2cap_read(
        &self,
        token: L2capConnectionToken,
        expect_size: u32,
    ) -> Result<Vec<u8>, L2capConnectionError>;

    /// Writes data to an L2CAP connection.
    fn l2cap_write(
        &self,
        token: L2capConnectionToken,
        data: Vec<u8>,
    ) -> Result<(), L2capConnectionError>;

    /// Flush all write data.
    fn l2cap_flush(&self, token: L2capConnectionToken);

    /// Closes the L2CAP connection.
    fn l2cap_close(&self, token: L2capConnectionToken);

    /// Connects to a GATT server on a remote device.
    fn connect_gatt(&self, ble_address: String) -> Result<Arc<dyn GattClientFfi>, GattErrorFfi>;

    /// Starts a GATT server.
    fn start_gatt_server(
        &self,
        service: GattServiceFfi,
    ) -> Result<Arc<dyn GattServerFfi>, GattErrorFfi>;
}

/// Errors that can occur when starting a scan.
#[derive(uniffi::Error, thiserror::Error, Debug)]
pub enum ScanError {
    /// The filter UUID is invalid: it needs to be 2, 4, or 16 bytes long.
    #[error("Scan Filter Uuid is invalid.")]
    InvalidScanFilterUuid,
    /// The scan failed to start.
    #[error("Scan failed to start.")]
    StartFailure,
}

/// A receiver for asynchronous BLE scan results.
///
/// This trait is designed to be called from Rust to receive events from the
/// Kotlin side. It manages the lifecycle of a single scan session, providing a
/// stream of events and a method to terminate the scan.
///
/// The `event` method is a `suspend` function on the Kotlin side, which allows
/// for an asynchronous, channel-based implementation. When the scan is no
/// longer needed, `stop_scan` must be called to release system resources.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait ScanEventReceiver: Send + Sync + std::fmt::Debug {
    /// Waits for the next scan event.
    ///
    /// Returns `Some(ScanEventFfi)` if an event is received, or `None` if the
    /// scan is stopped or the channel is closed.
    async fn event(&self) -> Option<ScanEventFfi>;

    /// Stops the BLE scan and cleans up associated resources.
    ///
    /// This method must be called when the scan is no longer needed to prevent
    /// resource leaks.
    fn stop_scan(&self);
}

/// A request to start a BLE scan, containing filters for the scan.
#[derive(uniffi::Record, Clone, Default, PartialEq, Debug, Eq)]
pub struct ScanRequestFfi {
    /// The UUID of the service to scan for. Can be a 2, 4, or 16-byte UUID.
    pub filter_uuid: Vec<u8>,
    /// The priority of the scan, which influences how aggressively the system
    /// scans for devices.
    pub priority: ScanPriorityFfi,
    /// Optional service data to filter for.
    pub service_data: Option<Vec<Vec<u8>>>,
    /// Optional service data mask.
    pub service_data_mask: Option<Vec<u8>>,
}

/// Defines the priority for a BLE scan, affecting power consumption and
/// latency.
#[derive(uniffi::Enum, Clone, Default, PartialEq, Debug, Eq)]
pub enum ScanPriorityFfi {
    /// Prioritizes low latency, potentially consuming more power. This is
    /// suitable for applications that need to discover devices quickly.
    #[default]
    LowLatency = 100,
    /// Offers a balance between connection latency and power consumption. This
    /// is the default and recommended for most applications.
    Balanced = 200,
    /// Prioritizes low power consumption, potentially increasing latency. This
    /// is ideal for long-running background scans.
    LowPower = 300,
    /// Passively listens for other scan results without initiating scans. This
    /// is the most power-efficient mode but may not discover all devices.
    Passive = 400,
}

/// Represents a scan-related event that is passed from the Kotlin side to Rust.
#[derive(uniffi::Enum, Clone, Debug)]
pub enum ScanEventFfi {
    /// A device was discovered that matches the scan filter.
    Result(ScanResultFfi),
    /// The scan failed to start, e.g., due to invalid parameters or system
    /// error.
    StartFailure,
}

/// Indicates the source of the scan data in a `ScanResultFfi`.
#[derive(uniffi::Enum, Copy, Clone, Debug, Eq, PartialEq)]
pub enum ScanDataType {
    /// The data was found in the service data field of the advertisement, which
    // is the preferred method for advertising custom data.
    ServiceData,
    /// The data was found in the device name field of the advertisement. This
    /// is used as a fallback if service data is not available.
    DeviceName,
}

/// Represents a single BLE scan result, containing information about a
/// discovered device.
#[derive(uniffi::Record, Clone, Debug)]
pub struct ScanResultFfi {
    /// The Bluetooth address of the discovered BLE device.
    pub ble_address: String,
    /// The advertised data, which can be either service data or the device
    /// name, depending on `data_type`.
    pub data: Vec<u8>,
    /// Specifies whether the data comes from the service data or device name
    /// field.
    pub data_type: ScanDataType,
    /// The transmission power level of the device in dBm, if available. This can
    /// be used to estimate the distance to the device.
    pub tx_power_level: i16,
    /// The received signal strength indicator (RSSI) in dBm. This is a measure
    /// of the signal strength at the receiver.
    pub rssi: i16,
}

/// A request to start a BLE advertisement.
#[derive(uniffi::Record, Clone, Default, PartialEq, Debug, Eq)]
pub struct AdvertisingRequestFfi {
    /// The UUID of the service to advertise. Can be a 2, 4, or 16-byte UUID.
    pub service_uuid: Vec<u8>,
    /// The data to advertise.
    pub data: Vec<u8>,
    /// The transmission power level for the advertisement.
    pub priority: AdvertisePriorityFfi,
    /// Legacy or extended advertising
    pub legacy: bool,
    /// Whether the advertisement should be connectable.
    pub is_connectable: bool,
}

/// Defines the transmission power level for a BLE advertisement.
#[derive(uniffi::Enum, Clone, Default, PartialEq, Debug, Eq)]
pub enum AdvertisePriorityFfi {
    /// Prioritizes low connection latency. This typically results in higher power consumption
    #[default]
    LowLatency,
    /// Offers a balance between connection latency and power consumption.
    Balanced,
    /// Prioritizes low power consumption. This typically results in less frequent advertising events.
    LowPower,
}

/// Errors that can occur when starting an advertisement.
#[derive(uniffi::Error, thiserror::Error, Debug)]
pub enum AdvertisingError {
    /// The service UUID is invalid: it needs to be 2, 4, or 16 bytes long.
    #[error("Advertising Service Uuid is invalid.")]
    InvalidServiceUuid,
    /// The advertising data is too long.
    #[error("Advertising data is too long.")]
    AdvertisingDataTooLong,
    /// The advertisement failed to start.
    #[error("Advertisement failed to start.")]
    StartFailure,
}

/// A handle for managing a BLE advertisement.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait AdvertisingHandleFfi: Send + Sync + std::fmt::Debug {
    /// Waits for the next advertising event.
    ///
    /// Returns `Some(AdvertisingEventFfi)` if an event is received, or `None` if the
    /// channel is closed.
    async fn event(&self) -> Option<AdvertisingEventFfi>;

    /// Stops the BLE advertisement.
    fn stop_advertising(&self);
}

/// Represents an advertising-related event that is passed from the Kotlin side to Rust.
#[derive(uniffi::Enum, Clone, Debug, Eq, PartialEq)]
pub enum AdvertisingEventFfi {
    /// The advertisement started successfully.
    StartSuccess,
    /// The advertisement failed to start.
    StartFailure,
}

impl From<ScanPriority> for ScanPriorityFfi {
    fn from(priority: ScanPriority) -> Self {
        match priority {
            ScanPriority::LowLatency => ScanPriorityFfi::LowLatency,
            ScanPriority::Balanced => ScanPriorityFfi::Balanced,
            ScanPriority::LowPower => ScanPriorityFfi::LowPower,
            ScanPriority::Passive => ScanPriorityFfi::Passive,
        }
    }
}

impl From<ScanRequest> for ScanRequestFfi {
    fn from(value: ScanRequest) -> Self {
        Self {
            filter_uuid: value.scan_filter.uuid.uuid.to_bytes().to_vec(),
            priority: value.scan_priority.into(),
            service_data: value.scan_filter.service_data,
            service_data_mask: value.scan_filter.service_data_mask,
        }
    }
}

impl TryFrom<AdvertiseRequest> for AdvertisingRequestFfi {
    type Error = ();

    fn try_from(value: AdvertiseRequest) -> Result<Self, Self::Error> {
        let priority = match value.priority {
            AdvertisePriority::LowLatency => AdvertisePriorityFfi::LowLatency,
            AdvertisePriority::Balanced => AdvertisePriorityFfi::Balanced,
            AdvertisePriority::LowPower => AdvertisePriorityFfi::LowPower,
        };
        let uuid = value.data.keys().next().ok_or(())?;
        let data = value.data.values().next().cloned().ok_or(())?;
        Ok(AdvertisingRequestFfi {
            service_uuid: uuid.to_bytes().to_vec(),
            data,
            priority,
            legacy: !value.is_extended_adv,
            is_connectable: value.is_connectable,
        })
    }
}

/// A handle for managing an L2CAP server.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait L2capServerFfi: Send + Sync + 'static + std::fmt::Debug {
    /// Returns the Protocol/Service Multiplexer (PSM) of the L2CAP server.
    fn psm(&self) -> u16;
    /// Waits for an incoming L2CAP connection.
    async fn incoming_connection(&self) -> Option<L2capConnectionToken>;
    /// Stops the L2CAP server.
    fn stop(&self);
}

/// A token representing an L2CAP connection.
#[derive(uniffi::Record, Clone, Copy, PartialEq, Debug, Eq, Hash)]
pub struct L2capConnectionToken {
    /// Id of the token.
    pub id: u64,
}

/// Errors that can occur with L2CAP connections.
#[derive(uniffi::Error, thiserror::Error, Debug)]
pub enum L2capConnectionError {
    /// The L2CAP server failed to start.
    #[error("L2cap Server failed to start.")]
    ServerStartFailure,
    /// Failed to connect to the remote device through L2CAP.
    #[error("Failed to connect to the remote device through L2CAP.")]
    FailedToConnect,
    /// The L2CAP connection was closed.
    #[error("L2CAP connection was closed.")]
    ConnectionClosed,
    /// The L2CAP connection timed out.
    #[error("L2CAP connection timed out.")]
    ConnectionTimeout,
    /// The packet size exceeds the maximum allowed size.
    #[error("Exceed maximum packet size")]
    ExceedMaxPacketSize,
    /// The socket was not found.
    #[error("Socket not found")]
    SocketNotFound,
    /// An I/O error occurred during the L2CAP connection.
    #[error("L2CAP IO error")]
    IoException,
}

/// Represents errors that can occur during GATT operations on the FFI layer.
#[derive(uniffi::Error, thiserror::Error, Debug, Clone, Eq, PartialEq)]
pub enum GattErrorFfi {
    /// The specified device could not be found.
    #[error("Device not found")]
    DeviceNotFound,
    /// The specified GATT service was not found on the device.
    #[error("Service not found")]
    ServiceNotFound,
    /// The specified GATT characteristic was not found in the service.
    #[error("Characteristic not found")]
    CharacteristicNotFound,
    /// The specified GATT descriptor was not found.
    #[error("Descriptor not found")]
    DescriptorNotFound,
    /// The requested operation is not permitted on the specified characteristic.
    #[error("Operation not permitted for characteristic")]
    OperationNotPermitted,
    /// Bluetooth is not enabled on the device.
    #[error("Bluetooth is not enabled on this device.")]
    BluetoothDisabled,
    /// The connection attempt to the device timed out.
    #[error("Connection timed out")]
    ConnectionTimeout,
    /// Insufficient authentication or encryption.
    #[error("Insufficient authentication or encryption")]
    InsufficientAuthentication,
    /// Insufficient authorization.
    #[error("Insufficient authorization")]
    InsufficientAuthorization,
    /// GATT service already exists.
    #[error("GATT service already exists")]
    ServiceAlreadyExists,
    /// GATT characteristic already exists.
    #[error("GATT characteristic already exists")]
    CharacteristicAlreadyExists,
    /// A platform-specific error occurred.
    #[error("Platform-specific error")]
    PlatformError,
    /// The GATT server failed to start.
    #[error("Failed to start GATT server.")]
    ServerStartFailed,
    /// The GATT server failed to stop.
    #[error("Failed to stop GATT server.")]
    ServerStopFailed,
    /// Failed to subscribe to characteristic notifications/indications.
    #[error("Subscription failed")]
    SubscriptionFailed,
    /// Failed to send notification/indication.
    #[error("Notification failed")]
    NotificationFailed,
    /// A GATT read operation failed.
    #[error("Read operation failed")]
    ReadFailed,
    /// A GATT write operation failed.
    #[error("Write operation failed")]
    WriteFailed,
    /// Invalid handle.
    #[error("Invalid handle")]
    InvalidHandle,
    /// An internal error occurred within the BLE library.
    #[error("Internal error")]
    InternalError,
}

/// Represents GATT status codes for FFI.
#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum GattStatusFfi {
    /// The operation was successful.
    Success,
    /// A general failure occurred.
    Failure,
}

/// FFI representation of GATT Characteristic Properties.
#[derive(uniffi::Record, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GattCharacteristicPropertiesFfi {
    /// A bitmask representing the properties of the characteristic (e.g., read, write, notify).
    pub bits: u8,
}

/// FFI representation of GATT Characteristic Permissions.
#[derive(uniffi::Record, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GattCharacteristicPermissionsFfi {
    /// A bitmask representing the permissions of the characteristic (e.g., read, write, encrypt).
    pub bits: u16,
}

/// FFI representation of a GATT Characteristic.
#[derive(uniffi::Record, Debug, Clone, Default, PartialEq, Eq)]
pub struct GattCharacteristicFfi {
    /// Platform-specific instance handle for this characteristic.
    pub handle: u32,
    /// Platform-specific instance handle of the service this characteristic belongs to.
    pub service_handle: u32,
    /// The UUID of the characteristic.
    pub uuid: Vec<u8>,
    /// The properties of the characteristic.
    pub properties: GattCharacteristicPropertiesFfi,
    /// The permissions for the characteristic.
    pub permissions: GattCharacteristicPermissionsFfi,
    /// Descriptors within this characteristic.
    pub descriptors: Vec<GattDescriptorFfi>,
}

/// FFI representation of a GATT Descriptor.
#[derive(uniffi::Record, Debug, Clone, Default, PartialEq, Eq)]
pub struct GattDescriptorFfi {
    /// Platform-specific instance handle for this descriptor.
    pub handle: u32,
    /// Platform-specific instance handle of the characteristic this descriptor belongs to.
    pub char_handle: u32,
    /// The UUID of the descriptor.
    pub uuid: Vec<u8>,
    /// The permissions for the descriptor.
    pub permissions: GattCharacteristicPermissionsFfi,
}

/// FFI representation of a GATT Service.
#[derive(uniffi::Record, Debug, Clone, Default, PartialEq, Eq)]
pub struct GattServiceFfi {
    /// Platform-specific instance handle for this service.
    pub handle: u32,
    /// The UUID of the service.
    pub uuid: Vec<u8>,
    /// Characteristics within this service.
    pub characteristics: Vec<GattCharacteristicFfi>,
    /// Whether the service is a primary service.
    pub is_primary: bool,
}

/// Represents the connection state of a GATT link for FFI.
#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum GattConnectionStateFfi {
    /// The device is connected.
    Connected,
    /// The device is disconnected.
    Disconnected,
}

/// Events that can be emitted by a GATT client for FFI.
#[derive(uniffi::Enum, Debug, Clone, PartialEq, Eq)]
pub enum GattClientEventFfi {
    /// A notification or indication was received from the server.
    Notification {
        /// Platform-specific instance handle of the characteristic.
        handle: u32,
        /// The UUID of the characteristic.
        uuid: Vec<u8>,
        /// The data received.
        data: Vec<u8>,
    },
    /// The MTU for the connection has changed.
    MtuChanged {
        /// The new MTU size.
        mtu: u32,
    },
    /// The connection state with the GATT server has changed.
    ConnectionStateChanged {
        /// The new connection state.
        state: GattConnectionStateFfi,
    },
    /// Service discovery process is complete.
    ServicesDiscovered,
}

/// Events that can be emitted by a GATT server for FFI.
#[derive(uniffi::Enum, Debug, Clone, PartialEq, Eq)]
pub enum GattServerEventFfi {
    /// The connection state of a client has changed.
    ClientConnectionStateChanged {
        /// The identifier of the client.
        ble_address: String,
        /// The new connection state.
        state: GattConnectionStateFfi,
    },
    /// A client wrote to a characteristic.
    CharacteristicWriteRequest {
        /// The identifier of the client.
        ble_address: String,
        /// The ID of the request.
        request_id: i32,
        /// Platform-specific instance handle of the characteristic.
        handle: u32,
        /// The UUID of the characteristic.
        uuid: Vec<u8>,
        /// The offset from which to read.
        offset: i32,
        /// The data written by the client.
        data: Vec<u8>,
    },
    /// A client requested to read a characteristic.
    CharacteristicReadRequest {
        /// The identifier of the client.
        ble_address: String,
        /// The ID of the request.
        request_id: i32,
        /// Platform-specific instance handle of the characteristic.
        handle: u32,
        /// The UUID of the characteristic.
        uuid: Vec<u8>,
        /// The offset from which to read.
        offset: i32,
    },
    /// A client requested to read a descriptor.
    DescriptorReadRequest {
        /// The identifier of the client.
        ble_address: String,
        /// The ID of the request.
        request_id: i32,
        /// Platform-specific instance handle of the descriptor.
        handle: u32,
        /// The UUID of the descriptor.
        uuid: Vec<u8>,
        /// The offset from which to read.
        offset: i32,
    },
    /// A client requested to write a descriptor.
    DescriptorWriteRequest {
        /// The identifier of the client.
        ble_address: String,
        /// The ID of the request.
        request_id: i32,
        /// Platform-specific instance handle of the descriptor.
        handle: u32,
        /// The UUID of the descriptor.
        uuid: Vec<u8>,
        /// The offset at which to write.
        offset: i32,
        /// The data to write.
        data: Vec<u8>,
    },
    /// The MTU for a client connection has changed.
    MtuChanged {
        /// The identifier of the client.
        ble_address: String,
        /// The new MTU size.
        mtu: u32,
    },
}

/// Specifies the type of GATT write operation for FFI.
#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum GattWriteTypeFfi {
    /// Write with response.
    WithResponse,
    /// Write without response.
    WithoutResponse,
}

/// FFI trait for a GATT client.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait GattClientFfi: Send + Sync + std::fmt::Debug {
    /// Reads the value of a characteristic.
    async fn read_characteristic(
        &self,
        handle: u32,
        characteristic_uuid: Vec<u8>,
    ) -> Result<Vec<u8>, GattErrorFfi>;

    /// Writes a value to a characteristic.
    async fn write_characteristic(
        &self,
        handle: u32,
        characteristic_uuid: Vec<u8>,
        data: Vec<u8>,
        write_type: GattWriteTypeFfi,
    ) -> Result<(), GattErrorFfi>;

    /// Enables or disables notifications or indications for a given characteristic.
    async fn set_characteristic_notification(
        &self,
        handle: u32,
        characteristic_uuid: Vec<u8>,
        enable: bool,
    ) -> Result<(), GattErrorFfi>;

    /// Reads the value of a descriptor.
    async fn read_descriptor(
        &self,
        handle: u32,
        descriptor_uuid: Vec<u8>,
    ) -> Result<Vec<u8>, GattErrorFfi>;

    /// Writes a value to a descriptor.
    async fn write_descriptor(
        &self,
        handle: u32,
        descriptor_uuid: Vec<u8>,
        data: Vec<u8>,
    ) -> Result<(), GattErrorFfi>;

    /// Gets the list of services discovered on the remote GATT server.
    fn get_services(&self) -> Result<Vec<GattServiceFfi>, GattErrorFfi>;

    /// Disconnects from the GATT server.
    async fn disconnect(&self) -> Result<(), GattErrorFfi>;

    /// Receives the next GATT client event.
    async fn event(&self) -> Option<GattClientEventFfi>;
}

/// FFI trait for a GATT server.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait GattServerFfi: Send + Sync + std::fmt::Debug {
    /// Sends a notification or indication of a characteristic value change.
    async fn notify_characteristic(
        &self,
        ble_address: String,
        handle: u32,
        characteristic_uuid: Vec<u8>,
        data: Vec<u8>,
        write_type: GattWriteTypeFfi,
    ) -> Result<(), GattErrorFfi>;

    /// Stops the GATT server.
    async fn stop(&self) -> Result<(), GattErrorFfi>;

    /// Sends a response to a client's read/write request.
    async fn send_response(
        &self,
        ble_address: String,
        request_id: i32,
        status: GattStatusFfi,
        offset: i32,
        value: Option<Vec<u8>>,
    ) -> Result<(), GattErrorFfi>;

    /// Receives the next GATT server event.
    async fn event(&self) -> Option<GattServerEventFfi>;

    /// Gets the list of services hosted by this server.
    fn get_services(&self) -> Result<Vec<GattServiceFfi>, GattErrorFfi>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::uuids::{BleUuid, BleUuidType, TypedBleUuid};
    use crate::api::{EncodingType, ScanFilter};
    use std::collections::HashMap;

    #[test]
    fn test_scan_priority_conversion() {
        assert_eq!(ScanPriorityFfi::from(ScanPriority::LowLatency), ScanPriorityFfi::LowLatency);
        assert_eq!(ScanPriorityFfi::from(ScanPriority::Balanced), ScanPriorityFfi::Balanced);
        assert_eq!(ScanPriorityFfi::from(ScanPriority::LowPower), ScanPriorityFfi::LowPower);
        assert_eq!(ScanPriorityFfi::from(ScanPriority::Passive), ScanPriorityFfi::Passive);
    }

    #[test]
    fn test_scan_request_conversion() {
        let uuid = BleUuid::Uuid16([0x12, 0x34]);
        let scan_request = ScanRequest {
            scan_filter: ScanFilter {
                uuid: TypedBleUuid { uuid, uuid_type: BleUuidType::ServiceDataUuid },
                allow_extended_adv: true,
                service_data: Some(vec![1, 2]),
                service_data_mask: Some(vec![0xFF, 0xFF]),
            },
            scan_priority: ScanPriority::Balanced,
        };

        let ffi_request = ScanRequestFfi::from(scan_request);
        assert_eq!(ffi_request.filter_uuid, vec![0x12, 0x34]);
        assert_eq!(ffi_request.priority, ScanPriorityFfi::Balanced);
        assert_eq!(ffi_request.service_data, Some(vec![1, 2]));
        assert_eq!(ffi_request.service_data_mask, Some(vec![0xFF, 0xFF]));
    }

    #[test]
    fn test_advertise_request_conversion() {
        let uuid = BleUuid::Uuid16([0xFE, 0x2C]);
        let data = vec![1, 2, 3, 4];
        let request = AdvertiseRequest {
            priority: AdvertisePriority::LowPower,
            is_extended_adv: true,
            data: HashMap::from([(uuid, data.clone())]),
            encoding_type: EncodingType::Base64,
            is_connectable: true,
        };

        let ffi_request = AdvertisingRequestFfi::try_from(request).unwrap();
        assert_eq!(ffi_request.service_uuid, vec![0xFE, 0x2C]);
        assert_eq!(ffi_request.data, data);
        assert_eq!(ffi_request.priority, AdvertisePriorityFfi::LowPower);
        assert!(!ffi_request.legacy);
        assert!(ffi_request.is_connectable);
    }

    #[test]
    fn test_advertise_request_conversion_legacy() {
        let uuid = BleUuid::Uuid32([0x12, 0x34, 0x56, 0x78]);
        let data = vec![5, 6, 7];
        let request = AdvertiseRequest {
            priority: AdvertisePriority::LowLatency,
            is_extended_adv: false,
            data: HashMap::from([(uuid, data.clone())]),
            encoding_type: EncodingType::Base85,
            is_connectable: false,
        };

        let ffi_request = AdvertisingRequestFfi::try_from(request).unwrap();
        assert_eq!(ffi_request.service_uuid, vec![0x12, 0x34, 0x56, 0x78]);
        assert_eq!(ffi_request.data, data);
        assert_eq!(ffi_request.priority, AdvertisePriorityFfi::LowLatency);
        assert!(ffi_request.legacy);
        assert!(!ffi_request.is_connectable);
    }

    #[test]
    fn test_advertise_request_conversion_empty_data_fails() {
        let request = AdvertiseRequest {
            priority: AdvertisePriority::Balanced,
            is_extended_adv: false,
            data: HashMap::new(),
            encoding_type: EncodingType::Base64,
            is_connectable: false,
        };

        let result = AdvertisingRequestFfi::try_from(request);
        assert!(result.is_err());
    }
}
