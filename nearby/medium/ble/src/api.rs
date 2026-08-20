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

/// BLE APIs.
use crate::api::identifier::Identifier;
use crate::api::uuids::{BleUuid, TypedBleUuid};
use async_trait::async_trait;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch::Receiver;
#[cfg(target_vendor = "apple")]
use uuid::Uuid;

/// Represents a unique identifier for a Bluetooth device.
pub mod identifier;
/// This module provides definitions BLE UUIDs.
pub mod uuids;

/// Default timeout value when requesting a BLE instance.
pub const DEFAULT_BLE_REQUEST_TIMEOUT: Duration = Duration::from_millis(1200);

/// The main trait for interacting with BLE devices, providing methods for scanning, advertising,
/// retrieving capabilities, and monitoring state changes.
#[cfg_attr(feature = "testing", mockall::automock)]
#[async_trait]
pub trait BleApi: Send + Sync {
    /// Returns an instance of BLE.
    fn get(request_timeout: Duration) -> Result<Self, BleLibError>
    where
        Self: Sized;

    /// BLE will be returned as boxed [`dyn BleApi`]. This function makes the return cloneable.
    fn clone_box(&self) -> Box<dyn BleApi>;

    /// Starts scanning for BLE devices.
    ///
    /// The `request` parameter specifies the scan parameters such as the scan filter
    /// and scan priority.
    ///
    /// # Arguments
    ///
    /// * `request` - The scan request parameters.
    ///
    /// # Returns
    ///
    /// A `Result` containing a `ScanHandle` if the scan started successfully, or a `ScanError`
    /// if an error occurred.
    async fn start_scan(&self, request: ScanRequest) -> Result<Box<dyn ScanHandle>, ScanError>;

    /// Starts advertising BLE data.
    ///
    /// The `request` parameter specifies the advertising data and parameters.
    ///
    /// # Arguments
    ///
    /// * `request` - The advertising request parameters.
    ///
    /// # Returns
    ///
    ///  A `Result` containing a `AdvertiseHandle` if the advertising started successfully, or a `AdvertiseError`
    async fn start_advertise(
        &self,
        request: AdvertiseRequest,
    ) -> Result<Box<dyn AdvertiseHandle>, AdvertiseError>;

    /// Starts listening for incoming L2CAP connections on a dynamic PSM.
    ///
    /// # Returns
    ///
    /// A `Result` containing an `L2capServer` if the listening started successfully, or an `L2capConnectionError`
    /// if an error occurred.
    fn start_l2cap_listening(&self) -> Result<Box<dyn L2capServer>, L2capConnectionError>;

    /// Connects to a remote L2CAP server.
    ///
    /// # Arguments
    ///
    /// * `psm` - The PSM of the remote L2CAP server.
    ///
    /// # Returns
    ///
    /// A `Result` containing an `L2capConnection` if the connection was successful, or an `L2capConnectionError`
    /// if an error occurred.
    fn connect_to_ble_l2cap_server(
        &self,
        identifier: Identifier,
        psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError>;

    /// Retrieves the capabilities of the Bluetooth Low Energy (BLE) system.
    ///
    /// This function likely interacts with the underlying operating system to determine the
    /// supported features and capabilities.
    ///
    /// Returns:
    /// - `Capabilities`: Returns a `Capabilities` struct containing information
    ///                      about the BLE capabilities.
    fn get_capabilities(&self) -> Capabilities;

    /// Gets the current state of the Bluetooth Low Energy (BLE) radio.
    fn get_state(&self) -> Result<BleState, BleLibError>;

    /// Watches for changes in the Bluetooth Low Energy (BLE) radio state.
    /// This function returns a `Receiver` that receives updates whenever the BLE
    /// radio state changes.
    fn settings_watch(&self) -> Result<Receiver<BleState>, BleLibError>;

    /// Connects to a GATT server on a remote peripheral.
    ///
    /// This function blocks until the connection is successfully established or an error occurs.
    /// Upon successful connection, service discovery is automatically initiated.
    /// A `GattClientEvent::ServicesDiscovered` event will be emitted on the event stream
    /// once discovery is complete.
    ///
    /// # Arguments
    ///
    /// * `identifier` - The unique identifier of the target peripheral.
    ///
    /// # Returns
    ///
    /// A `Result` containing a `GattClient` handle if the connection is successful,
    /// or a `GattError` if an error occurred during connection.
    fn connect_gatt(&self, identifier: Identifier) -> Result<Box<dyn GattClient>, GattError>;

    /// Starts a GATT server, advertising the given services.
    ///
    /// # Arguments
    ///
    /// * `service` - The `GattService` to be hosted.
    ///
    /// # Returns
    ///
    /// A `Result` containing a `GattServer` handle if the server starts successfully,
    /// or a `GattError` if an error occurred.
    fn start_gatt_server(&self, service: GattService) -> Result<Box<dyn GattServer>, GattError>;
}

/// A trait representing a handle to control BLE scanning, obtained from `Ble::start_scan`.
#[cfg_attr(feature = "testing", mockall::automock)]
#[async_trait]
pub trait ScanHandle: Send + Sync {
    /// Subscribes to BLE events.
    ///
    /// This function returns an unbounded receiver for asynchronous `BleResult` events.
    /// The receiver will continuously yield `BleResult` values as they become available.
    ///
    /// The function only can be called once since the events should have only one consumer.
    /// ScanError will be returned if the function is called more than twice.
    ///
    /// # Returns
    /// An `Result<UnboundedReceiver<BleResult>, ScanError>` that yields asynchronous BLE events.
    fn events(&mut self) -> Result<UnboundedReceiver<BleResult>, ScanError>;

    /// Stops BLE scanning
    async fn stop_scanning(self: Box<Self>) -> Result<(), ScanError>;
}

/// A trait representing a handle to control BLE advertising, obtained from `Ble::start_advertise`.
#[cfg_attr(feature = "testing", mockall::automock)]
#[async_trait]
pub trait AdvertiseHandle: Send + Sync {
    /// Stops BLE advertising.
    async fn stop_advertising(self: Box<Self>) -> Result<(), AdvertiseError>;
}

#[derive(Debug, Copy, Clone)]
/// This struct encapsulates various hardware capabilities, allowing applications to determine
/// the features supported by the underlying BLE device.
pub struct Capabilities {
    ///  For Apple devices, this  is for scan only. It means if the hardware supports extended scans
    /// and enhanced connection creation.
    pub extended_adv_supported: bool,
}

/// This struct encapsulates the parameters for a BLE scan,
#[derive(PartialEq, Clone, Default, Debug, Eq)]
pub struct ScanRequest {
    /// The filter to apply during the scan.
    pub scan_filter: ScanFilter,
    /// The priority of the scan.
    pub scan_priority: ScanPriority,
}

/// Possible encoding types. Apple platforms cannot directly advertise bytes over service data,
/// and must set the local name of the advertisement, which is a string. This enum describes
/// the possible encodings available for this scenario.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum EncodingType {
    /// Encode the bytes in base64.
    Base64,
    /// Encode the bytes in base85.
    Base85,
}

/// This struct allows specifying criteria for filtering scan results, such as a specific UUID
/// and whether to allow extended advertising.
#[derive(PartialEq, Clone, Debug, Default, Eq)]
pub struct ScanFilter {
    /// The UUID to filter for.
    pub uuid: TypedBleUuid,
    /// Whether to allow extended advertising in scan results.
    pub allow_extended_adv: bool,
    /// Optional service data to filter for.
    pub service_data: Option<Vec<Vec<u8>>>,
    /// Optional service data mask.
    pub service_data_mask: Option<Vec<u8>>,
}

/// This struct encapsulates the parameters for BLE advertising.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct AdvertiseRequest {
    /// The priority of the advertising.
    pub priority: AdvertisePriority,
    /// Whether to use extended advertising.
    pub is_extended_adv: bool,
    /// The advertising data, represented as a map of UUIDs to byte vectors.
    ///
    /// This map can contain:
    ///
    /// 1. Service UUIDs with associated service data.
    /// 2. GATT service UUIDs with empty data.
    ///
    /// For the overloaded meaning of UUIDs, see go/overloaded_uuid.
    pub data: HashMap<BleUuid, Vec<u8>>,
    /// Encoding type.
    pub encoding_type: EncodingType,
    /// Whether the advertisement should be connectable.
    pub is_connectable: bool,
}

/// Represents the advertising priority for a Bluetooth Low Energy (BLE) peripheral.
///
/// This enum defines different advertising priorities, each with a corresponding numerical value.
/// Higher numerical values indicate lower priority (and typically lower power consumption).
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum AdvertisePriority {
    /// Prioritizes low connection latency. This typically results in higher power consumption
    LowLatency = 100,
    /// Offers a balance between connection latency and power consumption.
    Balanced = 200,
    /// Prioritizes low power consumption. This typically results in less frequent advertising events.
    LowPower = 300,
}

/// Represents the result of a Bluetooth Low Energy (BLE) scan.
/// This struct encapsulates the data received from a BLE device,
#[derive(Clone, Debug)]
pub struct BleResult {
    /// A unique identifier for the BLE device.
    pub identifier: Identifier,
    /// A hash map containing service data.
    pub data: HashMap<BleUuid, Vec<u8>>,
    /// An optional string representing the device's local name, if available.
    pub tx_power_level: Option<i16>,
    /// An optional signed 16-bit integer representing the received signal strength indicator (RSSI) in dBm, if available.
    pub rssi: Option<i16>,
}
impl BleResult {
    /// Creates a default `BleResult` instance.
    ///
    /// The default `BleResult` has an identifier set to a default value based on the target platform,
    /// an empty data map, and all other fields set to `None`.
    pub fn get_default() -> Self {
        BleResult {
            #[cfg(any(not(target_vendor = "apple"), feature = "jni"))]
            // On non-Apple platforms, initializes the identifier with a default public address.
            identifier: Identifier::new(
                crate::api::identifier::BleAddress::new([0,0,0,0,0,0],
                                                        crate::api::identifier::BleAddressType::Public)),
            #[cfg(all(target_vendor = "apple", not(feature = "jni")))]
            // On Apple platforms, initializes the identifier with a default UUID. Public address is not available on Apple platforms.
            identifier: Identifier::new(Uuid::default()),
            data: Default::default(),
            tx_power_level: None,
            rssi: None,
        }
    }
}

/// Represents the scan priority for Bluetooth Low Energy scanning.
#[derive(Clone, Copy, Default, PartialEq, Debug, Eq, Hash)]
pub enum ScanPriority {
    /// Prioritizes low latency, potentially consuming more power.
    #[default]
    LowLatency = 100,
    /// Offers a balance between connection latency and power consumption.
    Balanced = 200,
    /// Prioritizes low power consumption, potentially increasing latency.
    LowPower = 300,
    /// Passively listens for other scan results without starting BLE scans themselves.
    Passive = 400,
}

/// A trait representing a handle to control a listening L2CAP server.
#[cfg_attr(feature = "testing", mockall::automock)]
pub trait L2capServer: Send + Sync {
    /// Returns a receiver for incoming L2CAP connections.
    fn incoming_connections(
        &mut self,
    ) -> Result<UnboundedReceiver<Box<dyn L2capConnection>>, L2capConnectionError>;
    /// Returns the PSM the server is listening on.
    fn psm(&self) -> u16;
    /// Stops the L2CAP server.
    fn stop(self: Box<Self>);
}

/// A trait representing a connection to a remote L2CAP server.
///
/// This trait provides methods to interact with an established L2CAP connection,
/// allowing for reading and writing data, as well as closing the connection.
/// The `Read` and `Write` traits are blocking.
pub trait L2capConnection: Send + Sync {
    /// Closes the L2CAP connection.
    fn close(self: Box<Self>);

    /// Returns a blocking `Read`er for the L2CAP connection.
    ///
    /// This method can only be called once. Subsequent calls will return
    /// an `L2capConnectionError::AlreadySubscribed` error.
    fn reader(&mut self) -> Result<Box<dyn Read + Send + Sync + 'static>, L2capConnectionError>;

    /// Returns a blocking `Write`er for the L2CAP connection.
    ///
    /// This method can only be called once. Subsequent calls will return
    /// an `L2capConnectionError::AlreadySubscribed` error.
    fn writer(&mut self) -> Result<Box<dyn Write + Send + Sync + 'static>, L2capConnectionError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Represents the current state of Bluetooth Low Energy advertising and scanning.
pub struct BleState {
    /// The current advertising state.
    pub advertise: AdvertisingState,
    /// The current scanning state.
    pub scan: ScanningState,
}

impl Default for BleState {
    /// Creates a default `BleState` instance.
    ///
    /// The default `BleState` has both advertising and scanning states set to `Unknown`.
    fn default() -> Self {
        BleState { advertise: AdvertisingState::Unknown, scan: ScanningState::Unknown }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Represents the state of Bluetooth Low Energy advertising.
pub enum AdvertisingState {
    /// Initial default; also reflects platform-defined "Unknown" values.
    Unknown,
    /// Advertising is currently active.
    On,
    /// Advertising is currently inactive.
    Off,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Represents the state of Bluetooth Low Energy scanning.
pub enum ScanningState {
    /// Initial default; also reflects platform-defined "Unknown" values.
    Unknown,
    /// Scanning is currently active.
    On,
    /// Scanning is currently inactive.
    Off,
}

#[derive(Error, Debug, Clone, Eq, PartialEq)]
/// Represents errors that can occur during Bluetooth Low Energy scanning.
pub enum ScanError {
    /// Failed to start the scan operation.
    #[error("Failed to start scanning.")]
    FailedToStart,
    /// Failed to stop the scan operation.
    #[error("Failed to stop scanning.")]
    FailedToStop,
    /// A general error occurred during the scan.
    #[error("General scan error.")]
    GeneralError,
    /// Bluetooth is disabled on the system.
    #[error("General scan error.")]
    BluetoothDisabled,
    /// The requested scan feature is not supported by the system.
    #[error("General scan error.")]
    FeatureUnsupported,
    /// An internal error occurred within the library or underlying system.
    #[error("General scan error {0}")]
    InternalError(String),
    /// The system is out of hardware resources to perform the scan.
    #[error("General scan error.")]
    OutOfHardwareResources,
    /// The function should be called only once.
    #[error("General scan error.")]
    ShouldBeCalledOnlyOnce,
}

#[derive(Error, Debug, Clone, Eq, PartialEq)]
/// Represents errors that can occur during Bluetooth Low Energy advertising.
pub enum AdvertiseError {
    /// A general error occurred during the advertisement.
    #[error("Failed to start advertising.")]
    FailedToStart,
    /// A general error occurred during the advertisement.
    #[error("Failed to stop advertising.")]
    FailedToStop,
    /// Bluetooth is disabled on the system.
    #[error("Bluetooth is disabled.")]
    BluetoothDisabled,
    /// The requested advertisement feature is not supported by the system.
    #[error("Feature not supported.")]
    FeatureUnsupported,
    /// An internal error occurred within the library or underlying system.
    #[error("Internal error {0}")]
    InternalError(String),
    /// The system has reached the maximum number of concurrent advertisers.
    #[error("Too many advertisers.")]
    TooManyAdvertisers,
}

/// Other errors when using this BLE library that not related to scan or broadcast.
#[derive(Error, Debug, Eq, PartialEq)]
pub enum BleLibError {
    /// Reported when BLE functionality is not supported by the current platform or configuration.
    #[error("BLE is not supported.")]
    BleUnsupported,
    /// Reported when the user attempts a bad type conversion, e.g. converting
    /// a BLE random address to a BT Classic address.
    #[error("Failed to convert type {0}")]
    BadTypeConversion(String),
    /// Wrapper around OS-level errors, e.g. `windows::core::Error` for Windows.
    /// These typically mean something is very wrong with the system (e.g. OOM).
    #[error("OS error {0}")]
    System(String),
    /// Reported when a bug occurs inside the library. Whenever a seemingly
    /// impossible error condition arises where you could call `expect()`,
    /// return this error instead.
    #[error("Internal error {0}")]
    Internal(String),
}

/// Represents errors that can occur during L2CAP connection establishment.
#[derive(Error, Debug, Clone, Eq, PartialEq)]
pub enum L2capConnectionError {
    /// The L2CAP server failed to start.
    #[error("L2cap Server failed to start.")]
    ServerStartFailure,
    /// Event receiver should only be subscribed once.
    #[error("Event receiver has been subscribed.")]
    AlreadySubscribed,
    /// Failed to connect through L2CAP.
    #[error("Failed to connect to the remote device through L2CAP.")]
    FailedToConnect,
}

/// Represents errors that can occur during GATT operations.
#[derive(Error, Debug, Clone, Eq, PartialEq)]
pub enum GattError {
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
    /// The connection does not have sufficient authentication or encryption.
    #[error("Insufficient authentication or encryption")]
    InsufficientAuthentication,
    /// The application is not authorized to perform the requested operation.
    #[error("Insufficient authorization")]
    InsufficientAuthorization,
    /// A GATT service with the given UUID already exists.
    #[error("GATT service already exists")]
    ServiceAlreadyExists,
    /// A GATT characteristic with the given UUID already exists in the service.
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
    /// Failed to send a notification/indication.
    #[error("Notification failed")]
    NotificationFailed,
    /// A GATT read operation failed.
    #[error("Read operation failed")]
    ReadFailed,
    /// A GATT write operation failed.
    #[error("Write operation failed")]
    WriteFailed,
    /// An invalid handle was provided.
    #[error("Invalid handle")]
    InvalidHandle,
    /// An internal error occurred within the BLE library.
    #[error("Internal error")]
    InternalError,
}

/// Represents GATT status codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GattStatus {
    /// The operation was successful.
    Success,
    /// A general failure occurred.
    Failure,
}

bitflags::bitflags! {
    /// Represents the properties of a GATT characteristic.
    /// These properties define what operations (Read, Write, Notify, etc.) are supported by the characteristic.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
    pub struct GattCharacteristicProperties: u8 {
        /// Permits broadcasts of the characteristic value.
        const BROADCAST = 1 << 0;
        /// Permits reads of the characteristic value.
        const READ = 1 << 1;
        /// Permits writes of the characteristic value without response.
        const WRITE_WITHOUT_RESPONSE = 1 << 2;
        /// Permits writes of the characteristic value with response.
        const WRITE = 1 << 3;
        /// Permits notifications of the characteristic value without acknowledgment.
        const NOTIFY = 1 << 4;
        /// Permits indications of the characteristic value with acknowledgment.
        const INDICATE = 1 << 5;
        /// Permits signed writes of the characteristic value.
        const AUTHENTICATED_SIGNED_WRITES = 1 << 6;
        /// Indicates that additional properties are defined in the Extended Properties Descriptor.
        const EXTENDED_PROPERTIES = 1 << 7;
    }
}

bitflags::bitflags! {
    /// Represents the permissions for a GATT characteristic.
    /// These permissions control the security requirements for accessing the characteristic value.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
    pub struct GattCharacteristicPermissions: u16 {
        /// Permits read operations.
        const READ = 1 << 0;
        /// Permits read operations only with encryption.
        const READ_ENCRYPTED = 1 << 1;
        /// Permits read operations only with encryption and Man-In-The-Middle (MITM) protection.
        const READ_ENCRYPTED_MITM = 1 << 2;
        /// Permits write operations.
        const WRITE = 1 << 4;
        /// Permits write operations only with encryption.
        const WRITE_ENCRYPTED = 1 << 5;
        /// Permits write operations only with encryption and Man-In-The-Middle (MITM) protection.
        const WRITE_ENCRYPTED_MITM = 1 << 6;
        /// Permits write operations only with a signed value.
        const WRITE_SIGNED = 1 << 7;
        /// Permits write operations only with a signed value and Man-In-The-Middle (MITM) protection.
        const WRITE_SIGNED_MITM = 1 << 8;
    }
}

/// Represents a GATT Service, used for both server definition and client discovery.
#[derive(Debug, Clone, Default)]
pub struct GattService {
    /// The UUID of the service.
    pub uuid: BleUuid,
    /// Characteristics within this service.
    pub characteristics: Vec<GattCharacteristic>,
    /// Platform-specific instance handle (if applicable, for discovered services).
    pub handle: Option<u32>,
    /// Whether the service is a primary service (if applicable, for discovered services).
    pub is_primary: Option<bool>,
}

impl GattService {
    /// Retrieves a characteristic by its UUID.
    pub fn get_characteristic(&self, uuid: BleUuid) -> Option<&GattCharacteristic> {
        self.characteristics.iter().find(|c| c.uuid == uuid)
    }
}

/// Represents a GATT Characteristic, used for both server definition and client discovery.
#[derive(Debug, Clone, Default)]
pub struct GattCharacteristic {
    /// The UUID of the characteristic.
    pub uuid: BleUuid,
    /// The properties of the characteristic.
    pub properties: GattCharacteristicProperties,
    /// The permissions for the characteristic (primarily for server definition).
    pub permissions: GattCharacteristicPermissions,
    /// Descriptors within this characteristic.
    pub descriptors: Vec<GattDescriptor>,
    /// Platform-specific instance handle (if applicable, for discovered characteristics).
    pub handle: Option<u32>,
    /// Handle of the service this characteristic belongs to (if applicable).
    pub service_handle: Option<u32>,
}

/// Represents a GATT Descriptor.
#[derive(Debug, Clone, Default)]
pub struct GattDescriptor {
    /// The UUID of the descriptor.
    pub uuid: BleUuid,
    /// The permissions for the descriptor.
    pub permissions: GattCharacteristicPermissions,
    /// Platform-specific instance handle (if applicable).
    pub handle: Option<u32>,
    /// Handle of the characteristic this descriptor belongs to.
    pub char_handle: Option<u32>,
}

/// Specifies the type of GATT write operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GattWriteType {
    /// Write with response, expecting an acknowledgment from the remote device.
    WithResponse,
    /// Write without response, not expecting an acknowledgment.
    WithoutResponse,
}

/// Trait for a GATT client, used to interact with a remote GATT server.
#[async_trait]
pub trait GattClient: Send + Sync {
    /// Reads the value of a characteristic.
    async fn read_characteristic(
        &self,
        characteristic: &GattCharacteristic,
    ) -> Result<Vec<u8>, GattError>;

    /// Writes a value to a characteristic.
    async fn write_characteristic(
        &self,
        characteristic: &GattCharacteristic,
        data: &[u8],
        write_type: GattWriteType,
    ) -> Result<(), GattError>;

    /// Enables or disables notifications or indications for a given characteristic.
    async fn set_characteristic_notification(
        &self,
        characteristic: &GattCharacteristic,
        enable: bool,
    ) -> Result<(), GattError>;

    /// Reads the value of a descriptor.
    async fn read_descriptor(&self, descriptor: &GattDescriptor) -> Result<Vec<u8>, GattError>;

    /// Writes a value to a descriptor.
    async fn write_descriptor(
        &self,
        descriptor: &GattDescriptor,
        data: &[u8],
    ) -> Result<(), GattError>;

    /// Gets the list of services discovered on the remote GATT server.
    /// This should be called after receiving `GattClientEvent::ServicesDiscovered`.
    fn get_services(&self) -> Result<Vec<GattService>, GattError>;

    /// Retrieves a single service by its UUID.
    fn get_service(&self, uuid: BleUuid) -> Result<GattService, GattError> {
        self.get_services()?.into_iter().find(|s| s.uuid == uuid).ok_or(GattError::ServiceNotFound)
    }

    /// Disconnects from the GATT server.
    async fn disconnect(&self) -> Result<(), GattError>;

    /// Returns a stream of GATT client events.
    fn event(&mut self)
        -> Result<UnboundedReceiver<Result<GattClientEvent, GattError>>, GattError>;
}

/// Trait for a GATT server, used to host services and characteristics.
#[async_trait]
pub trait GattServer: Send + Sync {
    /// Sends a notification or indication of a characteristic value change to subscribed clients.
    async fn notify_characteristic(
        &self,
        client: Identifier,
        characteristic: &GattCharacteristic,
        data: &[u8],
        write_type: GattWriteType,
    ) -> Result<(), GattError>;
    /// Stops the GATT server.
    async fn stop(self: Box<Self>) -> Result<(), GattError>;

    /// Sends a response to a client's read/write request.
    async fn send_response(
        &self,
        client: Identifier,
        request_id: i32,
        status: GattStatus,
        offset: i32,
        value: Option<&[u8]>,
    ) -> Result<(), GattError>;

    /// Returns a stream of GATT server events.
    fn event(&mut self)
        -> Result<UnboundedReceiver<Result<GattServerEvent, GattError>>, GattError>;

    /// Returns a list containing the single service hosted by this server.
    fn get_services(&self) -> Result<Vec<GattService>, GattError>;

    /// Retrieves the hosted service by its UUID.
    fn get_service(&self, uuid: BleUuid) -> Result<GattService, GattError> {
        self.get_services()?.into_iter().find(|s| s.uuid == uuid).ok_or(GattError::ServiceNotFound)
    }
}

/// Represents the connection state of a GATT link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GattConnectionState {
    /// The device is connected.
    Connected,
    /// The device is disconnected.
    Disconnected,
}

/// Events that can be emitted by a GATT client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GattClientEvent {
    /// A notification or indication was received from the server.
    Notification {
        /// Platform-specific instance handle of the characteristic.
        handle: u32,
        /// The UUID of the characteristic.
        uuid: BleUuid,
        /// The data received.
        data: Vec<u8>,
    },
    /// The MTU for the connection has changed.
    MtuChanged {
        /// The new MTU size.
        mtu: usize,
    },
    /// The connection state with the GATT server has changed.
    ConnectionStateChanged {
        /// The new connection state.
        state: GattConnectionState,
    },
    /// Service discovery process is complete.
    /// This event is also emitted after a service change on the remote device has been processed.
    /// Call `GattClient::get_services()` to retrieve the current list of services.
    /// The list of services may have changed, so the caller should verify the services.
    ServicesDiscovered,
}

/// Events that can be emitted by a GATT server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GattServerEvent {
    /// The connection state of a client has changed.
    ClientConnectionStateChanged {
        /// The connection state of the client.
        state: GattServerConnectionState,
    },
    /// A client requested to write a characteristic.
    CharacteristicWriteRequest {
        /// The identifier of the client.
        client: Identifier,
        /// The ID of the request.
        request_id: i32,
        /// Platform-specific instance handle of the characteristic.
        handle: u32,
        /// The UUID of the characteristic.
        uuid: BleUuid,
        /// The offset at which to write.
        offset: i32,
        /// The data written by the client.
        data: Vec<u8>,
    },
    /// A client requested to read a characteristic.
    CharacteristicReadRequest {
        /// The identifier of the client.
        client: Identifier,
        /// The ID of the request.
        request_id: i32,
        /// Platform-specific instance handle of the characteristic.
        handle: u32,
        /// The UUID of the characteristic.
        uuid: BleUuid,
        /// The offset from which to read.
        offset: i32,
    },
    /// A client requested to read a descriptor.
    DescriptorReadRequest {
        /// The identifier of the client.
        client: Identifier,
        /// The ID of the request.
        request_id: i32,
        /// Platform-specific instance handle of the descriptor.
        handle: u32,
        /// The UUID of the descriptor.
        uuid: BleUuid,
        /// The offset from which to read.
        offset: i32,
    },
    /// A client requested to write a descriptor.
    DescriptorWriteRequest {
        /// The identifier of the client.
        client: Identifier,
        /// The ID of the request.
        request_id: i32,
        /// Platform-specific instance handle of the descriptor.
        handle: u32,
        /// The UUID of the descriptor.
        uuid: BleUuid,
        /// The offset at which to write.
        offset: i32,
        /// The data to write.
        data: Vec<u8>,
    },
    /// The MTU for a client connection has changed.
    MtuChanged {
        /// The identifier of the client.
        client: Identifier,
        /// The new MTU size.
        mtu: usize,
    },
}

/// Represents a change in the connection state of a client to the GATT server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GattServerConnectionState {
    /// The unique identifier of the client device.
    pub client: Identifier,
    /// The new connection state of the client.
    pub state: GattConnectionState,
}
