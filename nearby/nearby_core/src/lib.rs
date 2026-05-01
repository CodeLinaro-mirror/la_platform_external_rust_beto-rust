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
//! Public Beto Core API.
//!
//! This module provides the nearby_core interface for interacting with the Nearby Presence
//! and Nearby Connections protocol,
//! enabling applications to discover, connect, and exchange data with nearby devices.
mod analytics;
/// Public Beto Core API.
pub mod api;
mod broadcast;
#[cfg(any(test, feature = "test-util", feature = "testing"))]
#[doc(hidden)]
#[allow(
    missing_docs,
    unused_results,
    dead_code,
    private_interfaces,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::new_without_default
)]
pub mod connection;
#[cfg(not(any(test, feature = "test-util")))]
mod connection;
#[cfg(any(test, feature = "test-util", feature = "testing"))]
#[doc(hidden)]
#[allow(missing_docs, dead_code, unused_imports)]
pub mod discovery;
#[cfg(not(any(test, feature = "test-util")))]
mod discovery;

#[cfg(any(test, feature = "test-util", feature = "testing"))]
#[doc(hidden)]
#[allow(
    missing_docs,
    unused_results,
    dead_code,
    private_interfaces,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::new_without_default
)]
pub mod fakes;
#[allow(unused)]
#[cfg(any(test, feature = "test-util", feature = "testing"))]
#[doc(hidden)]
#[allow(
    missing_docs,
    unused_results,
    dead_code,
    private_interfaces,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::new_without_default
)]
pub mod medium;
#[cfg(not(any(test, feature = "test-util")))]
mod medium;
mod ranging;
#[cfg(any(test, feature = "test-util", feature = "testing"))]
#[doc(hidden)]
#[allow(
    missing_docs,
    unused_results,
    dead_code,
    private_interfaces,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::new_without_default
)]
pub mod service;
#[cfg(not(any(test, feature = "test-util")))]
mod service;
mod service_registration;
pub mod service_v2;
mod session;
/// Types and traits for managing device system state (screen, etc).
pub mod system_state;
use crate::service::BetoCoreService;
pub use analytics::init_telemetry_client;
pub use api::*;
use async_trait::async_trait;
pub use identity_manager::types::DeviceInfo as LocalDeviceInfo;
#[cfg(feature = "encrypted_identity")]
pub use service::register_identity_provider;

/// Initializes the core service with the provided storage dependencies.
pub fn init_with_storage<P, C>(prefs_storage: P, creds_storage: C) -> Result<(), BetoCoreError>
where
    P: storage::PreferenceKeyValueStorage + 'static,
    C: storage::DatabaseStorage + 'static,
{
    service::init_with_storage(prefs_storage, creds_storage)
}

/// Updates the device information for metadata generation.
pub async fn update_device_info(device_info: LocalDeviceInfo) -> Result<(), BetoCoreError> {
    service::update_device_info(device_info).await
}

use std::collections::HashSet;
use std::fmt::Debug;
use std::net::IpAddr;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::{mpsc, watch};

/// Defines the visibility scope of a broadcast.
pub type VisibilityScope = unified_protocol_common::VisibilityScope;
/// Type of the broadcast device.
pub type DeviceType = unified_protocol_common::FormFactor;
/// Characteristics identifying the capabilities of a device.
pub type DeviceCapability = common::data_elements::DeviceCapability;
/// Defines the Beto Core Client, the main interface for interacting with Nearby Presence and
/// Nearby Connections.
#[async_trait]
pub trait BetoCoreClient: Send + Sync {
    /// Starts broadcasting the presence of the local device to nearby devices.
    ///
    /// This method initiates the broadcast operation, making the local device discoverable by
    /// other devices in the vicinity. The broadcast parameters, such as service IDs and
    /// discovery modes, are specified in the `BroadcastRequest`.
    async fn start_broadcast(
        &self,
        request: BroadcastRequest,
    ) -> Result<Box<dyn BroadcastHandle>, BetoCoreError>;
    /// Starts the discovery process to find nearby devices.
    ///
    /// This method initiates the discovery operation, searching for devices that are currently
    /// broadcasting their presence. The discovery parameters, such as service IDs and
    /// discovery modes, are specified in the `DiscoveryRequest`.
    async fn start_discovery(
        &self,
        request: DiscoveryRequest,
    ) -> Result<Box<dyn DiscoveryHandle>, BetoCoreError>;
    /// Connects to a specific nearby device.
    ///
    /// This method initiates a connection to the device identified by the `device` parameter.
    /// The `ConnectionRequest` provides additional connection parameters.
    async fn connect(
        &self,
        device: &NearbyDevice,
        connection_request: ConnectionRequest,
    ) -> Result<Box<dyn ConnectionHandle>, BetoCoreError>;
    /// Provides a watch receiver for a set of `UserResolvableError` values.
    ///
    /// This receiver allows subscribers to monitor changes in the set of system statuses that
    /// the user can resolve to improve Nearby functionality. The receiver provides
    /// a `HashSet` containing the current set of `UserResolvableError` values.
    fn user_resolvable_error(&self) -> watch::Receiver<HashSet<UserResolvableError>>;
    /// Provides a watch receiver for the auto generated and rotated (every <= 15 mins) Broadcast Session ID.
    /// The Broadcast Session Id is used by source device to identify target devices and avoid discovery
    /// duplications in a usage session. The receiver will provide `None` if broadcast is not active.
    fn broadcast_session_id(&self) -> watch::Receiver<Option<Vec<u8>>>;
}
/// A handle for managing an ongoing broadcast process.
///
/// This trait provides methods to interact with and control the broadcast operation,
/// allowing you to receive events, update parameters, and stop the broadcast.
#[async_trait]
pub trait BroadcastHandle: Send + Sync {
    /// Returns a receiver of connection handles, this function should only be called once.
    fn incoming_connections(
        &mut self,
    ) -> Result<mpsc::Receiver<Box<dyn ConnectionHandle>>, AlreadySubscribed>;
    /// Provides a watch receiver that emits updates on the presence and proximity
    /// of active nearby devices performing discovery.
    fn nearby_active_discovery(&self) -> watch::Receiver<NearbyActiveDiscovery>;
    /// Stops the broadcast operation and closes the event stream.
    ///
    /// This method terminates the broadcasting of the device's presence. It effectively
    /// stops the advertisement for the device to nearby devices.
    ///
    /// **Important: ** This method does *not* terminate any existing connections
    /// established as a result of the broadcast. It only stops the device from being
    /// discoverable.
    async fn close(self: Box<Self>);
}
/// A request to configure the broadcast of the local device's presence.
///
/// This struct encapsulates the parameters required to initiate a broadcast operation,
/// allowing nearby devices to discover and connect to the local device.
#[derive(Debug, Clone)]
pub struct BroadcastRequest {
    protocol: BroadcastProtocol,
    shared_secret: Option<Vec<u8>>,
}
impl BroadcastRequest {
    /// Creates a new `BroadcastRequest`.
    pub fn new(protocol: BroadcastProtocol, shared_secret: Option<Vec<u8>>) -> Self {
        Self { protocol, shared_secret }
    }
    /// Returns the communication protocol used for broadcasting the device's presence.
    pub fn protocol(&self) -> &BroadcastProtocol {
        &self.protocol
    }
    /// Returns the optionals shared secret that helps connection authentication.
    pub fn shared_secret(&self) -> Option<&Vec<u8>> {
        self.shared_secret.as_ref()
    }
}
/// The protocol used for broadcasting.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum BroadcastProtocol {
    /// The Nearby Presence protocol.
    Presence {
        /// The service id being broadcasted.
        service_id: ServiceId,
        /// Data elements associated with the broadcast.
        data_elements: HashSet<DataElement>,
        /// The visibility scope of the broadcast.
        visibility_scope: VisibilityScope,
        /// An optional set of capabilities that this device supports, to be advertised to
        /// discovering devices.
        device_capabilities: Option<HashSet<DeviceCapability>>,
    },
}
impl From<&BroadcastProtocol> for DiscoveryProtocol {
    /// Converts the broadcast protocol to its corresponding discovery protocol.
    fn from(value: &BroadcastProtocol) -> Self {
        match value {
            BroadcastProtocol::Presence { service_id, .. } => {
                DiscoveryProtocol::Presence { service_id: *service_id }
            }
        }
    }
}
/// Indicates the presence and proximity of an active nearby discovery device.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum NearbyActiveDiscovery {
    /// An active discovery device is currently nearby.
    Present {
        /// The estimated proximity of the active discoverer.
        proximity: Option<ProximityInfo>,
        /// The set of capabilities that the nearby discovering device is filtering for.
        required_capabilities: HashSet<DeviceCapability>,
    },
    /// No active discovery devices are currently nearby.
    Absent,
}
/// Represents information about the proximity to a nearby device.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct ProximityInfo {
    /// The measured or estimated proximity to the nearby device.
    pub proximity: Proximity,
    /// The accuracy of the proximity data.
    pub accuracy: RangingAccuracy,
}
/// The proximity of a discovered device.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
pub enum Proximity {
    /// The device is within tap range.
    Tap,
    /// The device is within reach.
    WithInReach,
    /// The device is close (less than 3 meters).
    Close,
    /// The device is far away.
    Far,
    /// The device is very far.
    Long,
}
/// Represents the accuracy level of ranging data, indicating the precision of distance measurements.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
pub enum RangingAccuracy {
    /// The measured or estimated distance is roughly estimated through RSSIs.
    Low,
    /// The measured or estimated distance is by high-accuracy sensors.
    High,
}
/// A handle for managing a discovery process.
#[async_trait]
pub trait DiscoveryHandle: Send + Sync {
    /// Returns the discovery event receiver. This function should only be called once.
    fn events(&mut self) -> Result<mpsc::Receiver<DiscoveryEvent>, AlreadySubscribed>;
    /// Updates the parameters of an ongoing discovery operation.
    ///
    /// This method allows the application to modify the discovery settings dynamically.
    async fn update(&self, request: DiscoveryRequest) -> Result<(), BetoCoreError>;
    /// Stops the discovery operation.
    ///
    /// This method terminates the search for nearby devices.
    async fn close(self: Box<Self>);
}
/// Represents a device participating in the Nearby Presence protocol.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct NearbyDevice {
    /// The unique identifier of the device.
    pub(crate) device_id: u64,
    /// Information about the device.
    pub(crate) device_info: DeviceInfo,
}
impl NearbyDevice {
    /// Creates a new `NearbyDevice`.
    pub fn new(device_id: u64, device_info: DeviceInfo) -> Self {
        Self { device_id, device_info }
    }
    /// Retrieves the device ID.
    pub fn device_id(&self) -> u64 {
        self.device_id
    }
    /// Retrieves the device information.
    pub fn device_info(&self) -> &DeviceInfo {
        &self.device_info
    }
}
/// Contains specific information about a NearbyDevice.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum DeviceInfo {
    /// Information for a presence device.
    Presence {
        /// The name of the device.
        name: String,
        /// If the name is truncated (due to limited broadcast space).
        is_name_truncated: bool,
        /// An optional URL to an image representing the device.
        image_url: Option<String>,
        /// Type of the device.
        device_type: DeviceType,
        /// A list of data elements associated with the device.
        data_elements: HashSet<DataElement>,
        /// The relationship between this device and the peer device.
        visibility_scope: VisibilityScope,
    },
    /// Information for a legacy device.
    Legacy {
        /// Endpoint information for legacy connections.
        endpoint_info: Vec<u8>,
    },
}
/// Service IDs supported by the Unified Protocol.
pub use common::data_elements::ServiceId;

/// Extension trait for `ServiceId` to support legacy BLE advertising checks.
pub trait ServiceIdExt {
    /// True if the service will be broadcasted over BLE 4.2.
    fn supports_ble_legacy_adv(&self) -> bool;
}
impl ServiceIdExt for ServiceId {
    fn supports_ble_legacy_adv(&self) -> bool {
        // Legacy BLE advertising (short format) is supported only for 1-byte service IDs.
        self.as_u8_if_in_supported_range().is_ok()
    }
}
/// A request to discover nearby devices.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct DiscoveryRequest {
    /// The protocol to use for discovery.
    protocol: DiscoveryProtocol,
    /// The priority of the discovery request.
    priority: DiscoveryPriority,
    /// The visibility filter for discovery. A higher visibility grade, like `Public`,
    /// matches all lower-grade broadcast visibilities. An optional provider name
    /// filters for identities from a specific provider.
    /// Legacy NC protocol doesn't have an identity model, so the visibility should always be set to
    /// `Public`.
    visibility_scope: VisibilityScope,
    /// An optional request for devices in a specific zone.
    zone_request: Option<ZoneRequest>,
    /// An optional filter for device capabilities.
    ///
    /// If set, discovery will only report devices that advertise support for at least one
    /// of the specified capabilities. This filter is ignored for devices that do not
    /// advertise their capabilities (e.g., due to space limitations).
    required_capabilities: HashSet<DeviceCapability>,
}
impl DiscoveryRequest {
    /// Creates a new DiscoveryRequest instance.
    pub fn new(
        protocol: DiscoveryProtocol,
        priority: DiscoveryPriority,
        visibility_scope: VisibilityScope,
        zone_request: Option<ZoneRequest>,
        required_capabilities: HashSet<DeviceCapability>,
    ) -> Self {
        Self { protocol, priority, visibility_scope, zone_request, required_capabilities }
    }
    /// Retrieves the discovery protocol.
    pub fn protocol(&self) -> &DiscoveryProtocol {
        &self.protocol
    }
    /// Retrieves the discovery priority.
    pub fn priority(&self) -> DiscoveryPriority {
        self.priority
    }
    /// Retrieves the discovery visibility scope.
    pub fn visibility_scope(&self) -> &VisibilityScope {
        &self.visibility_scope
    }
    /// Retrieves the zone request, if any.
    pub fn zone_request(&self) -> Option<ZoneRequest> {
        self.zone_request
    }
    /// Retrieves the set of required device capabilities for discovery filtering, if any.
    pub fn required_capabilities(&self) -> &HashSet<DeviceCapability> {
        &self.required_capabilities
    }
}
/// The protocol used for device discovery.
#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub enum DiscoveryProtocol {
    /// The Nearby Presence protocol with a specific service.
    Presence {
        /// The id of the service to discover.
        service_id: ServiceId,
    },
}
/// Requests discovery of devices within a specific zone.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct ZoneRequest {
    /// The proximity of the zone.
    proximity: Proximity,
    /// The required accuracy of zone detection.
    ranging_accuracy_requirement: RangingAccuracyRequirement,
}
impl ZoneRequest {
    /// Creates a new `ZoneRequest`.
    pub fn new(
        proximity: Proximity,
        ranging_accuracy_requirement: RangingAccuracyRequirement,
    ) -> Self {
        Self { proximity, ranging_accuracy_requirement }
    }
    /// Returns the proximity of the zone.
    pub fn proximity(&self) -> Proximity {
        self.proximity
    }
    /// Returns the required accuracy of zone detection.
    pub fn ranging_accuracy_requirement(&self) -> RangingAccuracyRequirement {
        self.ranging_accuracy_requirement
    }
}
/// The accuracy required for zone detection.
#[derive(Debug, Clone, Eq, Copy, PartialEq, Ord, PartialOrd, Hash)]
pub enum RangingAccuracyRequirement {
    /// Proximity is roughly estimated.
    Coarse,
    /// Proximity is determined using the best available methods.
    BestEfforts,
}
/// Represents the urgency or importance of a discovery request.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub enum DiscoveryPriority {
    /// Discovery results are not immediately needed (e.g., for background tasks).
    Passive,
    /// Discovery results are helpful but not critical (e.g., for ambient information).
    Ambient,
    /// Discovery results are essential for a user service or critical decision.
    Active,
}
/// Events reported during the device discovery process.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum DiscoveryEvent {
    /// A new presence device has been discovered.
    Discovered {
        /// The discovered device.
        device: NearbyDevice,
    },
    /// An existing presence device has updated some of its properties.
    Update {
        /// The updated device.
        device: NearbyDevice,
    },
    /// A presence device is no longer visible or available.
    Lost {
        /// The lost device.
        device: NearbyDevice,
    },
}
/// A handle for managing a connection with a peer device.
#[async_trait]
pub trait ConnectionHandle: Send + Sync {
    /// Clones the handle into a new box.
    fn box_clone(&self) -> Box<dyn ConnectionHandle>;

    /// Retrieves the next connection event from the stream.
    ///
    /// Returns `None` if the connection has been disconnected.
    async fn event(&self) -> Option<ConnectionEvent>;
    /// Updates the bandwidth requirement for the active connection.
    ///
    /// If the new requirement is `High` and the current medium is low-bandwidth, the system
    /// will attempt to upgrade the connection medium (e.g., from BLE to Wi-Fi).
    /// If the new requirement is `Low`, the system may downgrade the connection to save power,
    /// although this is implementation dependent.
    ///
    /// Returns a `Result` indicating if the medium-switching attempt is started. If the attempt failed, `ConnectionEvent::BandwidthUpgradeFailed` will be sent.
    async fn update_connection_constraints(
        &self,
        connection_constraints: ConnectionConstraints,
    ) -> Result<(), BetoCoreError>;
    /// Sends a payload to the connected device.
    fn send(&self, payload: Payload) -> Result<(), BetoCoreError>;
    /// Cancels the transfer of given payload.
    fn cancel(&self, payload_id: PayloadId) -> Result<(), BetoCoreError>;
    /// Closes the established connection to the peer device.
    ///
    /// # Parameters
    ///
    /// * `reason`: An optional `Vec<u8>` containing additional information about
    ///   why the connection is being closed. This can be `None` if no specific
    ///   reason needs to be provided.
    async fn close(self: Box<Self>, reason: Option<Vec<u8>>);
}

impl Clone for Box<dyn ConnectionHandle> {
    fn clone(&self) -> Box<dyn ConnectionHandle> {
        self.box_clone()
    }
}

/// A request to establish a connection with a peer device.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ConnectionRequest {
    connection_constraints: ConnectionConstraints,
    /// Optional handshake data to provide extra information to help authentication.
    handshake_data: Option<Vec<u8>>,
    /// Optional shared_secret to help authentication.
    shared_secret: Option<Vec<u8>>,
}
impl ConnectionRequest {
    /// Creates a new `ConnectionRequest`.
    pub fn new(
        connection_constraints: ConnectionConstraints,
        handshake_data: Option<Vec<u8>>,
        shared_secret: Option<Vec<u8>>,
    ) -> Self {
        Self { connection_constraints, handshake_data, shared_secret }
    }
    /// Returns the connection constraints.
    pub fn connection_constraints(&self) -> &ConnectionConstraints {
        &self.connection_constraints
    }
    /// Returns the optional handshake data.
    pub fn handshake_data(&self) -> Option<&Vec<u8>> {
        self.handshake_data.as_ref()
    }
    /// Returns the optional shared secret.
    pub fn shared_secret(&self) -> Option<&Vec<u8>> {
        self.shared_secret.as_ref()
    }
}
/// Constraints provided by the client to guide bandwidth management decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionConstraints {
    /// Specifies a requirement for low bandwidth, suitable for small data transfers or control messages.
    /// This is typically satisfied by mediums like BLE.
    LowBandwidth,
    /// Specifies a requirement for high bandwidth, suitable for large file transfers or streams.
    /// This typically requires mediums like Wi-Fi or Wi-Fi Direct.
    /// If currently on a low-bandwidth medium, an upgrade attempt will be made.
    HighBandwidth {
        /// Requires the underlying connection medium to support standard IP networking (UDP/TCP),
        /// such as Wi-Fi LAN or Wi-Fi Direct.
        ip_network: bool,
        /// Requires that the underlying connection medium does not depend on fixed infrastructure,
        /// such as a Wi-Fi access point. This is useful for establishing peer-to-peer connections in
        /// mobile scenarios where devices may not share a common network.
        mobility: bool,
        /// Topology constraint when WiFi is used.
        topology: ConnectionTopologyConstraints,
    },
}
/// Constraints on the connection topology.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd)]
pub enum ConnectionTopologyConstraints {
    /// No topology constraints.
    None,
    /// Indicates whether this device must act as the network host (e.g., SoftAP owner, P2P Group Owner)
    /// in a one-to-many topology. If true, the device will prioritize mediums and roles where it can
    /// be the central authority.
    HostRoleRequired,
    /// Indicates that the connection should allow for a many-to-many topology (e.g., mesh or infrastructure Wi-Fi),
    /// where multiple devices can communicate with each other without blocking other connections on the same network.
    ManyToMany,
}
/// Specifies the reason why a connection failed.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum ConnectionFailureCause {
    /// The underlying communication medium experienced a disconnection.
    MediumFailure,
    /// An attempt to increase the bandwidth failed, despite a `High` bandwidth requirement.
    BandWidthUpgradeFailure,
    /// Protocol-related failure.
    ProtocolFailure,
}
/// Events reported during a connection with a peer device.
#[derive(Debug)]
pub enum ConnectionEvent {
    /// The connection is queued due to resource limitation.
    /// Will start automatically when resource becomes available.
    Queued,
    /// The established connection failed.
    ConnectionFailed {
        /// The specific reason why the connection failed.
        cause: ConnectionFailureCause,
    },
    /// A connection has been successfully initialized.
    ConnectionInit {
        /// The connected device, with updated information.
        device_info: Option<DeviceInfo>,
        /// The result of the authentication process.
        auth_result: AuthenticationResult,
        /// The identity provider of the authentication.
        provider: Option<String>,
        /// The optional handshake data provided by the discovery device.
        handshake_data: Option<Vec<u8>>,
    },
    /// The connection was established.
    Connected,
    /// Peer rejected the connection.
    Rejected,
    /// Resources for bandwidth upgrade are currently busy.
    BandwidthUpgradeFailed,
    /// The connection has been upgraded to a high-bandwidth medium.
    BandwidthUpgraded {
        /// The peer's IP address if we connected through Wi-Fi.
        peer_ip_address: Option<IpAddr>,
    },
    /// Payload-sending-related events.
    OutgoingTransfer {
        /// The payload ID related to the transfer.
        payload_id: PayloadId,
        /// The state of the transfer process.
        state: OutgoingTransferState,
    },
    /// Payload-receiving-related events.
    IncomingTransfer {
        /// The payload ID related to the transfer.
        payload_id: PayloadId,
        /// Type of the incoming payload.
        incoming_payload_type: IncomingPayloadType,
        /// The state of the transfer process.
        state: IncomingTransferState,
    },
    /// The connection has been disconnected.
    Disconnected {
        /// The optional disconnection reason provided by the peer device.
        reason: Option<Vec<u8>>,
    },
}
/// The state of an outgoing data transfer.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum OutgoingTransferState {
    /// The transfer request is queued due to resource limitation.
    /// Will start automatically when the resource becomes available.
    Queued,
    /// An update on the progress of an outgoing data transfer.
    Transferring {
        /// The number of bytes that have been sent so far.
        bytes_sent: usize,
    },
    /// The data transfer failed.
    TransferFailed,
    /// The data transfer completed successfully.
    TransferComplete,
}
/// The state of an incoming data transfer.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum IncomingTransferState {
    /// An update on the progress of an incoming data transfer.
    Transferring {
        /// The number of bytes that have been received so far.
        bytes_received: usize,
    },
    /// The data transfer failed.
    TransferFailed,
    /// An incoming payload has been received.
    PayloadReceived {
        /// The received payload.
        payload: Payload,
    },
}
/// Type of payload. Used for incoming transfer before the payload transfer is complete.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IncomingPayloadType {
    /// The payload content is a simple byte array.
    Bytes {
        /// The total number of bytes in the payload.
        total_bytes: usize,
    },
    /// The payload content represents a stream of bytes.
    Streaming,
    /// The payload content is a file.
    File {
        /// The offset within the file.
        offset: usize,
        /// The name of the file.
        file_name: String,
        /// The parent folder of the file, if any.
        parent_folder: Option<String>,
        /// The total size of the file.
        size: usize,
    },
}
/// Represents the result of authenticating a peer device.
#[derive(Debug)]
pub enum AuthenticationResult {
    /// Both devices belong to the same user.
    Private,
    /// The devices know each other.
    MutualAcquaintances,
    /// The discovering device is known to the broadcaster.
    Acquaintances {
        /// A trait object for validating the PIN code.
        pin_code_validator: Box<dyn PinCodeValidator>,
    },
    /// The two devices are strangers.
    Public {
        /// A trait object for validating the PIN code.
        pin_code_validator: Box<dyn PinCodeValidator>,
    },
}
/// A trait for validating PIN code.
pub trait PinCodeValidator: Send + Sync + Debug {
    /// Retrieves the PIN code.
    fn pin_code(&self) -> &str;
    /// Accepts the PIN code.
    fn accept(self: Box<Self>);
    /// Rejects the PIN code.
    fn reject(self: Box<Self>, reason: Option<Vec<u8>>);
}
/// The unique identifier of a payload.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PayloadId(pub u64);
/// Represents a unit of data being transferred.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Payload {
    /// The unique identifier of the payload.
    id: PayloadId,
    /// The content of the payload.
    content: Arc<PayloadContent>,
    /// Indicates whether the payload contains sensitive data.
    is_sensitive: bool,
}
impl Payload {
    /// Creates a new `Payload`.
    ///
    /// # Arguments
    ///
    /// * `id`: A unique identifier for this payload.
    /// * `content`: The data content of the payload. It will be wrapped in an `Arc` to allow
    ///   for efficient sharing.
    /// * `is_sensitive`: Marks whether the payload contains sensitive data.
    pub fn new(id: PayloadId, content: PayloadContent, is_sensitive: bool) -> Self {
        Self { id, content: Arc::new(content), is_sensitive }
    }
    /// Returns the unique identifier of the payload.
    pub fn id(&self) -> PayloadId {
        self.id
    }
    /// Returns a reference to the content of the payload.
    pub fn content(&self) -> &PayloadContent {
        &self.content
    }
    /// Returns `true` if the payload contains sensitive data.
    pub fn is_sensitive(&self) -> bool {
        self.is_sensitive
    }
}
/// The content of a payload.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PayloadContent {
    /// The payload content is a simple byte array.
    Bytes(Vec<u8>),
    /// The payload content represents a stream of bytes.
    Streaming(Vec<u8>),
    /// The payload content is a file.
    File(FilePayload),
}
/// Represents the source of a file payload.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FilePayload {
    /// File a transfer from a file descriptor.
    FromFd {
        /// File Descriptor provided by the client.
        fd: i32,
        /// The total size of the file.
        size: usize,
        /// The original name of the file.
        file_name: String,
        /// The parent folder of the file, if any.
        parent_folder: Option<String>,
    },
    /// File transfer from a path.
    FromPath {
        /// The name of the file.
        file_name: String,
        /// The parent folder of the file, if any.
        parent_folder: Option<String>,
        /// The total size of the file.
        size: usize,
        /// The offset within the file to start reading from.
        offset: usize,
    },
}
/// An error that the user can resolve to improve the functionality.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UserResolvableError {
    /// User should enable WiFi.
    EnableWifi,
    /// User should enable Bluetooth.
    EnableBluetooth,
    /// User should enable UWB.
    EnableUwb,
}
/// Represents errors that can occur during Beto Core operations.
#[derive(Error, Debug)]
pub enum BetoCoreError {
    /// The handle is invalid or not properly initialized.
    #[error("Invalid Handle")]
    InvalidHandle,
    /// Failed to start or update device discovery.
    #[error("failed to start/update discovery: {0}")]
    DiscoveryFailure(String),
    /// Failed to start or update device broadcasting.
    #[error("failed to start/update broadcast: {0}")]
    BroadcastFailure(String),
    /// Failed to initialize the Beto Core Service.
    #[error("failed to initialize Beto Core Service: {0}")]
    InitializationError(String),
    /// Failed to connect to a device.
    #[error("failed to connect: {0}")]
    ConnectionFailure(String),
    /// Failed to look up the physical device.
    #[error("failed to look up the physical device: ID {0:?}")]
    PhysicalDeviceLookup(u64),
    /// The given payload ID doesn't map to a payload.
    #[error("Unknown Payload {0:?}.")]
    UnknownPayload(PayloadId),
    /// A payload with the same ID is active.
    #[error("Tries to send payloads with the same payload ID simultaneously {0:?}.")]
    DuplicatePayload(PayloadId),
    /// Tries to send a payload while the channel is unsecured.
    #[error("Tries to send payload while the channel is unsecured handle {0:?}.")]
    TrySendPayloadOverUnsecuredChannel(u64),
    /// Failed to update bandwidth requirement.
    ///
    /// This error indicates a failure when attempting to update the bandwidth requirement,
    /// for example, if the requested medium is unavailable or the negotiation failed.
    #[error("Bandwidth requirement update failed:  {0}.")]
    BandwidthRequirementUpdate(String),
    /// Identity manager error.
    #[error("Identity manager error: {0}")]
    IdentityManagerError(#[from] identity_manager::errors::IdentityManagerError),
}
/// Additional metadata broadcasted by a device to provide more context about its
/// capabilities or state. These elements are part of the advertisement and help
/// discovery devices make more informed connection decisions.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DataElement {
    /// Calibrated Bluetooth Tx Power (Range from -100 to 20 dBm)
    TxPower(i8),
    /// ID of a Google Cast capable device.
    GoogleCastId([u8; 32]),
    /// Context sequence number in the range of 0 to 15.
    ContextSequenceNumber(u8),
}
/// Error indicating that a subscription has already been made.
#[derive(Debug)]
pub struct AlreadySubscribed {}
/// Gets a new client instance.
pub fn new_client() -> Arc<dyn BetoCoreClient> {
    BetoCoreService::get().new_client()
}
#[cfg(test)]
#[allow(unused_results)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::panic)]
mod tests;
