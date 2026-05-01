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

//! FFI types for the Nearby Core library.

use nearby_core::{
    AuthenticationResult, BetoCoreError, BroadcastProtocol, BroadcastRequest,
    ConnectionConstraints, ConnectionEvent, ConnectionFailureCause, ConnectionRequest,
    ConnectionTopologyConstraints, DataElement, DeviceCapability, DeviceInfo, DeviceType,
    DiscoveryEvent, DiscoveryPriority, DiscoveryProtocol, DiscoveryRequest, FilePayload,
    IncomingPayloadType, IncomingTransferState, LocalDeviceInfo, NearbyActiveDiscovery,
    NearbyDevice, OutgoingTransferState, Payload, PayloadContent, PayloadId, PinCodeValidator,
    Proximity, ProximityInfo, RangingAccuracy, RangingAccuracyRequirement, ServiceId,
    VisibilityScope, ZoneRequest,
};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// Service IDs supported by the Unified Protocol.
///
/// TODO: add link to spec
#[derive(uniffi::Record, Debug, Clone, PartialEq, Eq)]
pub struct ServiceIdFfi {
    /// The raw bytes of the service ID.
    pub id: Vec<u8>,
}

impl TryFrom<ServiceIdFfi> for ServiceId {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: ServiceIdFfi) -> Result<Self, Self::Error> {
        ServiceId::from_bytes(&value.id).map_err(|_| BetoCoreErrorFfi::InvalidServiceId)
    }
}

impl From<ServiceId> for ServiceIdFfi {
    fn from(value: ServiceId) -> Self {
        ServiceIdFfi { id: value.to_bytes().to_vec() }
    }
}

/// Additional metadata broadcasted by a device to provide more context about its
/// capabilities or state.
#[derive(uniffi::Enum, Debug)]
pub enum DataElementFfi {
    /// Calibrated Bluetooth Tx Power (Range from -100 to 20 dBm)
    TxPower(i8),
    /// ID of a Google Cast capable device.
    GoogleCastId(Vec<u8>),
    /// Context sequence number in the range of 0 to 15.
    ContextSequenceNumber(u8),
}

impl TryFrom<DataElementFfi> for DataElement {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: DataElementFfi) -> Result<Self, Self::Error> {
        Ok(match value {
            DataElementFfi::TxPower(power) => DataElement::TxPower(power),
            DataElementFfi::GoogleCastId(id) => {
                DataElement::GoogleCastId(id.try_into().map_err(|e| {
                    BetoCoreErrorFfi::InvalidArgument(format!("GoogleCastId {e:?}"))
                })?)
            }
            DataElementFfi::ContextSequenceNumber(num) => DataElement::ContextSequenceNumber(num),
        })
    }
}

impl From<DataElement> for DataElementFfi {
    fn from(value: DataElement) -> Self {
        match value {
            DataElement::TxPower(power) => DataElementFfi::TxPower(power),
            DataElement::GoogleCastId(id) => DataElementFfi::GoogleCastId(id.into()),
            DataElement::ContextSequenceNumber(num) => DataElementFfi::ContextSequenceNumber(num),
        }
    }
}

/// Defines the visibility scope of a broadcast.
#[derive(uniffi::Enum, Debug, Clone, PartialEq, Eq)]
pub enum VisibilityScopeFfi {
    /// Visible to self-owned devices.
    SelfScope,
    /// Family visibility.
    Family,
    /// Managed organization visibility.
    Organization,
    /// Contact visibility.
    Contact,
    /// Visible to everyone.
    Everyone,
}

impl From<VisibilityScopeFfi> for VisibilityScope {
    fn from(value: VisibilityScopeFfi) -> Self {
        match value {
            VisibilityScopeFfi::SelfScope => VisibilityScope::SelfScope,
            VisibilityScopeFfi::Family => VisibilityScope::Family,
            VisibilityScopeFfi::Organization => VisibilityScope::Organization,
            VisibilityScopeFfi::Contact => VisibilityScope::Contacts,
            VisibilityScopeFfi::Everyone => VisibilityScope::Everyone,
        }
    }
}

impl From<VisibilityScope> for VisibilityScopeFfi {
    fn from(value: VisibilityScope) -> Self {
        match value {
            VisibilityScope::SelfScope => VisibilityScopeFfi::SelfScope,
            VisibilityScope::Family => VisibilityScopeFfi::Family,
            VisibilityScope::Organization => VisibilityScopeFfi::Organization,
            VisibilityScope::Contacts => VisibilityScopeFfi::Contact,
            VisibilityScope::Everyone => VisibilityScopeFfi::Everyone,
        }
    }
}

/// The functional capabilities a device can advertise, allowing discoverers to filter for
/// specific features.
#[derive(uniffi::Enum, Debug)]
pub enum DeviceCapabilityFfi {
    /// The device has internet connectivity.
    InternetConnectivity,
    /// The device is a cast receiver.
    CastReceiver,
    /// The device has a camera.
    Camera,
    /// The device has a speaker.
    Speaker,
}

impl From<DeviceCapabilityFfi> for DeviceCapability {
    fn from(value: DeviceCapabilityFfi) -> Self {
        match value {
            DeviceCapabilityFfi::InternetConnectivity => DeviceCapability::InternetConnectivity,
            DeviceCapabilityFfi::CastReceiver => DeviceCapability::CastReceiver,
            DeviceCapabilityFfi::Camera => DeviceCapability::Camera,
            DeviceCapabilityFfi::Speaker => DeviceCapability::Speaker,
        }
    }
}

impl From<DeviceCapability> for DeviceCapabilityFfi {
    fn from(value: DeviceCapability) -> Self {
        match value {
            DeviceCapability::InternetConnectivity => DeviceCapabilityFfi::InternetConnectivity,
            DeviceCapability::CastReceiver => DeviceCapabilityFfi::CastReceiver,
            DeviceCapability::Camera => DeviceCapabilityFfi::Camera,
            DeviceCapability::Speaker => DeviceCapabilityFfi::Speaker,
        }
    }
}

/// The Nearby Presence protocol.
#[derive(uniffi::Record, Debug)]
pub struct PresenceFfi {
    /// The service ID to be broadcasted.
    pub service_id: ServiceIdFfi,
    /// Additional data elements.
    pub data_elements: Vec<DataElementFfi>,
    /// The visibility scope of the broadcast.
    pub visibility_scope: VisibilityScopeFfi,
    /// The capabilities of the device.
    pub device_capabilities: Option<Vec<DeviceCapabilityFfi>>,
}

/// The legacy Nearby Connections protocol.
#[derive(uniffi::Record, Debug)]
pub struct LegacyFfi {
    /// The service ID.
    pub service_id: String,
    /// The endpoint information.
    pub endpoint_info: Vec<u8>,
}

/// The protocol used for broadcasting.
#[derive(uniffi::Enum, Debug)]
pub enum BroadcastProtocolFfi {
    /// The Nearby Presence protocol.
    Presence(PresenceFfi),
}

impl TryFrom<BroadcastProtocolFfi> for BroadcastProtocol {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: BroadcastProtocolFfi) -> Result<Self, Self::Error> {
        Ok(match value {
            BroadcastProtocolFfi::Presence(presence) => {
                let data_elements = presence
                    .data_elements
                    .into_iter()
                    .map(TryInto::<DataElement>::try_into)
                    .collect::<Result<_, _>>()?;
                BroadcastProtocol::Presence {
                    service_id: presence.service_id.try_into()?,
                    data_elements,
                    visibility_scope: presence.visibility_scope.into(),
                    device_capabilities: presence.device_capabilities.map(|c| {
                        c.into_iter().map(|dc| dc.into()).collect::<HashSet<DeviceCapability>>()
                    }),
                }
            }
        })
    }
}

impl From<BroadcastProtocol> for BroadcastProtocolFfi {
    fn from(value: BroadcastProtocol) -> Self {
        match value {
            BroadcastProtocol::Presence {
                service_id,
                data_elements,
                visibility_scope,
                device_capabilities,
            } => BroadcastProtocolFfi::Presence(PresenceFfi {
                service_id: service_id.into(),
                data_elements: data_elements.into_iter().map(|de| de.into()).collect(),
                visibility_scope: visibility_scope.into(),
                device_capabilities: device_capabilities
                    .map(|c| c.into_iter().map(|dc| dc.into()).collect()),
            }),
        }
    }
}

/// A request to configure the broadcast of the local device's presence.
#[derive(uniffi::Record, Debug)]
pub struct BroadcastRequestFfi {
    /// The protocol to use for broadcasting.
    pub protocol: BroadcastProtocolFfi,
    /// The optional shared secret for connection authentication.
    pub shared_secret: Option<Vec<u8>>,
}

impl TryFrom<BroadcastRequestFfi> for BroadcastRequest {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: BroadcastRequestFfi) -> Result<Self, Self::Error> {
        Ok(BroadcastRequest::new(value.protocol.try_into()?, value.shared_secret))
    }
}

impl From<BroadcastRequest> for BroadcastRequestFfi {
    fn from(value: BroadcastRequest) -> Self {
        BroadcastRequestFfi {
            protocol: value.protocol().clone().into(),
            shared_secret: value.shared_secret().cloned(),
        }
    }
}

/// The proximity of a discovered device.
#[derive(uniffi::Enum, Debug)]
pub enum ProximityFfi {
    /// Tap proximity like NFC.
    Tap,
    /// Within reach.
    WithInReach,
    /// Close proximity.
    Close,
    /// Far proximity.
    Far,
    /// Long distance.
    Long,
}

impl From<ProximityFfi> for Proximity {
    fn from(value: ProximityFfi) -> Self {
        match value {
            ProximityFfi::Tap => Proximity::Tap,
            ProximityFfi::WithInReach => Proximity::WithInReach,
            ProximityFfi::Close => Proximity::Close,
            ProximityFfi::Far => Proximity::Far,
            ProximityFfi::Long => Proximity::Long,
        }
    }
}

impl From<Proximity> for ProximityFfi {
    fn from(value: Proximity) -> Self {
        match value {
            Proximity::Tap => ProximityFfi::Tap,
            Proximity::WithInReach => ProximityFfi::WithInReach,
            Proximity::Close => ProximityFfi::Close,
            Proximity::Far => ProximityFfi::Far,
            Proximity::Long => ProximityFfi::Long,
        }
    }
}

/// Represents the accuracy level of ranging data, indicating the precision of distance measurements.
#[derive(uniffi::Enum)]
pub enum RangingAccuracyFfi {
    /// Low accuracy.
    Low,
    /// High accuracy.
    High,
}

impl From<RangingAccuracyFfi> for RangingAccuracy {
    fn from(value: RangingAccuracyFfi) -> Self {
        match value {
            RangingAccuracyFfi::Low => RangingAccuracy::Low,
            RangingAccuracyFfi::High => RangingAccuracy::High,
        }
    }
}

impl From<RangingAccuracy> for RangingAccuracyFfi {
    fn from(value: RangingAccuracy) -> Self {
        match value {
            RangingAccuracy::Low => RangingAccuracyFfi::Low,
            RangingAccuracy::High => RangingAccuracyFfi::High,
        }
    }
}

/// Represents information about the proximity to a nearby device.
#[derive(uniffi::Record)]
pub struct ProximityInfoFfi {
    /// The proximity of the device.
    pub proximity: ProximityFfi,
    /// The accuracy of the ranging data.
    pub accuracy: RangingAccuracyFfi,
}

impl From<ProximityInfoFfi> for ProximityInfo {
    fn from(value: ProximityInfoFfi) -> Self {
        ProximityInfo { proximity: value.proximity.into(), accuracy: value.accuracy.into() }
    }
}

impl From<ProximityInfo> for ProximityInfoFfi {
    fn from(value: ProximityInfo) -> Self {
        ProximityInfoFfi { proximity: value.proximity.into(), accuracy: value.accuracy.into() }
    }
}

/// Indicates the presence and proximity of an active nearby discovery device.
#[derive(uniffi::Enum)]
pub enum NearbyActiveDiscoveryFfi {
    /// The device is present.
    Present {
        /// The proximity of the device.
        proximity: Option<ProximityInfoFfi>,
        /// The required capabilities of the device.
        required_capabilities: Vec<DeviceCapabilityFfi>,
    },
    /// The device is absent.
    Absent,
}

impl From<NearbyActiveDiscovery> for NearbyActiveDiscoveryFfi {
    fn from(value: NearbyActiveDiscovery) -> Self {
        match value {
            NearbyActiveDiscovery::Present { proximity, required_capabilities } => {
                NearbyActiveDiscoveryFfi::Present {
                    proximity: proximity.map(|p| p.into()),
                    required_capabilities: required_capabilities
                        .into_iter()
                        .map(|c| c.into())
                        .collect(),
                }
            }
            NearbyActiveDiscovery::Absent => NearbyActiveDiscoveryFfi::Absent,
        }
    }
}

/// The content of a payload that is a file.
#[derive(uniffi::Record)]
pub struct FileFfi {
    /// File Descriptor provided by the client.
    pub fd: i32,
    /// The offset of the file.
    pub offset: u64,
    /// The name of the file.
    pub file_name: String,
    /// The parent folder of the file.
    pub parent_folder: Option<String>,
    /// The size of the file.
    pub size: u64,
}

/// The content of a payload.
#[derive(uniffi::Enum)]
pub enum PayloadContentFfi {
    /// The payload is a byte array.
    Bytes(Vec<u8>),
    /// The payload is a stream of bytes.
    Streaming(Vec<u8>), // TODO: Add real streaming implementation with read/write functions.
    /// The payload is a file.
    File(FileFfi),
}

/// Represents a unit of data being transferred.
#[derive(uniffi::Record)]
pub struct PayloadFfi {
    /// The ID of the payload.
    pub id: u64,
    /// The content of the payload.
    pub content: PayloadContentFfi,
    /// Whether the payload is sensitive.
    pub is_sensitive: bool,
}

impl From<PayloadFfi> for Payload {
    fn from(value: PayloadFfi) -> Self {
        Payload::new(PayloadId(value.id), value.content.into(), value.is_sensitive)
    }
}

impl TryFrom<Payload> for PayloadFfi {
    type Error = BetoCoreErrorFfi;
    fn try_from(value: Payload) -> Result<Self, Self::Error> {
        Ok(PayloadFfi {
            id: value.id().0,
            content: value.content().clone().try_into()?,
            is_sensitive: value.is_sensitive(),
        })
    }
}

impl From<PayloadContentFfi> for PayloadContent {
    fn from(value: PayloadContentFfi) -> Self {
        match value {
            PayloadContentFfi::Bytes(bytes) => PayloadContent::Bytes(bytes),
            PayloadContentFfi::Streaming(bytes) => PayloadContent::Streaming(bytes),
            PayloadContentFfi::File(file) => PayloadContent::File(FilePayload::FromFd {
                fd: file.fd,
                size: file.size as usize,
                file_name: file.file_name,
                parent_folder: None,
            }),
        }
    }
}

impl TryFrom<PayloadContent> for PayloadContentFfi {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: PayloadContent) -> Result<Self, Self::Error> {
        match value {
            PayloadContent::Bytes(bytes) => Ok(PayloadContentFfi::Bytes(bytes)),
            PayloadContent::Streaming(bytes) => Ok(PayloadContentFfi::Streaming(bytes)),
            PayloadContent::File(file_payload) => match file_payload {
                FilePayload::FromFd { fd, size, file_name, parent_folder } => {
                    Ok(PayloadContentFfi::File(FileFfi {
                        fd,
                        offset: 0,
                        file_name,
                        parent_folder,
                        size: size as u64,
                    }))
                }
                FilePayload::FromPath { file_name, parent_folder, size, offset } => {
                    Ok(PayloadContentFfi::File(FileFfi {
                        fd: -1,
                        offset: offset as u64,
                        file_name,
                        parent_folder,
                        size: size as u64,
                    }))
                }
            },
        }
    }
}

/// Represents errors that can occur during Beto Core operations.
#[derive(uniffi::Error, Debug, thiserror::Error)]
pub enum BetoCoreErrorFfi {
    /// Invalid handle.
    #[error("Invalid Handle")]
    InvalidHandle,
    /// Failed to start or update device discovery.
    #[error("failed to start/update discovery: {0}")]
    DiscoveryFailure(String),
    /// Failed to start or update device broadcasting.
    #[error("failed to start/update broadcast: {0}")]
    BroadcastFailure(String),
    /// Failed to connect to a device.
    #[error("failed to connect: {0}")]
    ConnectionFailure(String),
    /// Failed to look up the physical device.
    #[error("failed to look up the physical device: ID {0:?}")]
    PhysicalDeviceLookup(u64),
    /// The given payload ID doesn't map to a payload.
    #[error("Unknown Payload {0:?}.")]
    UnknownPayload(u64),
    /// The argument is invalid.
    #[error("Invalid argument {0}.")]
    InvalidArgument(String),
    /// Token validator has been consumed.
    #[error("Token validator closed.")]
    InvalidTokenValidator,
    /// A payload with the same ID is active.
    #[error("Tries to send payloads with the same payload ID simultaneously {0:?}.")]
    DuplicatePayload(u64),
    /// Tries to send a payload while the channel is unsecured.
    #[error("Tries to send payload while the channel is unsecured handle {0:?}.")]
    TrySendPayloadOverUnsecuredChannel(u64),
    /// Failed to update bandwidth requirement.
    #[error("Bandwidth requirement update failed:  {0}.")]
    BandwidthRequirementUpdate(String),
    /// Failed to initialize the core.
    #[error("Failed to initialize the core: {0}.")]
    InitializationError(String),
    /// Identity manager error.
    #[error("Identity manager error: {0}")]
    IdentityFailure(String),
    /// Invalid Service ID.
    #[error("Invalid Service ID.")]
    InvalidServiceId,
}

impl From<BetoCoreError> for BetoCoreErrorFfi {
    fn from(value: BetoCoreError) -> Self {
        match value {
            BetoCoreError::InvalidHandle => BetoCoreErrorFfi::InvalidHandle,
            BetoCoreError::DiscoveryFailure(s) => BetoCoreErrorFfi::DiscoveryFailure(s),
            BetoCoreError::BroadcastFailure(s) => BetoCoreErrorFfi::BroadcastFailure(s),
            BetoCoreError::ConnectionFailure(s) => BetoCoreErrorFfi::ConnectionFailure(s),
            BetoCoreError::PhysicalDeviceLookup(id) => BetoCoreErrorFfi::PhysicalDeviceLookup(id),
            BetoCoreError::UnknownPayload(id) => BetoCoreErrorFfi::UnknownPayload(id.0),
            BetoCoreError::DuplicatePayload(id) => BetoCoreErrorFfi::DuplicatePayload(id.0),
            BetoCoreError::TrySendPayloadOverUnsecuredChannel(handle_id) => {
                BetoCoreErrorFfi::TrySendPayloadOverUnsecuredChannel(handle_id)
            }
            BetoCoreError::BandwidthRequirementUpdate(s) => {
                BetoCoreErrorFfi::BandwidthRequirementUpdate(s)
            }
            BetoCoreError::InitializationError(s) => BetoCoreErrorFfi::InitializationError(s),
            BetoCoreError::IdentityManagerError(e) => {
                BetoCoreErrorFfi::IdentityFailure(e.to_string())
            }
        }
    }
}

impl From<storage::StorageError> for BetoCoreErrorFfi {
    fn from(value: storage::StorageError) -> Self {
        BetoCoreErrorFfi::IdentityFailure(value.to_string())
    }
}

/// Specifies the reason why a connection failed.
#[derive(uniffi::Enum)]
pub enum ConnectionFailureCauseFfi {
    /// The connection failed due to a medium failure.
    MediumFailure,
    /// The connection failed due to a bandwidth upgrade failure.
    BandWidthUpgradeFailure,
    /// Protocol-related failure.
    ProtocolFailure,
}

impl From<ConnectionFailureCause> for ConnectionFailureCauseFfi {
    fn from(value: ConnectionFailureCause) -> Self {
        match value {
            ConnectionFailureCause::MediumFailure => ConnectionFailureCauseFfi::MediumFailure,
            ConnectionFailureCause::BandWidthUpgradeFailure => {
                ConnectionFailureCauseFfi::BandWidthUpgradeFailure
            }
            ConnectionFailureCause::ProtocolFailure => ConnectionFailureCauseFfi::ProtocolFailure,
        }
    }
}

/// Events reported during data transfer operations.
#[derive(uniffi::Enum)]
pub enum OutgoingTransferStateFfi {
    /// The transfer is queued.
    Queued,
    /// The transfer is in progress.
    Transferring {
        /// The number of bytes sent.
        bytes_sent: u64,
    },
    /// The transfer failed.
    TransferFailed,
    /// The transfer is complete.
    TransferComplete,
}

impl From<OutgoingTransferState> for OutgoingTransferStateFfi {
    fn from(value: OutgoingTransferState) -> Self {
        match value {
            OutgoingTransferState::Queued => OutgoingTransferStateFfi::Queued,
            OutgoingTransferState::Transferring { bytes_sent } => {
                OutgoingTransferStateFfi::Transferring { bytes_sent: bytes_sent as u64 }
            }
            OutgoingTransferState::TransferFailed => OutgoingTransferStateFfi::TransferFailed,
            OutgoingTransferState::TransferComplete => OutgoingTransferStateFfi::TransferComplete,
        }
    }
}

/// Events reported during data transfer operations.
#[derive(uniffi::Enum)]
pub enum IncomingTransferStateFfi {
    /// The transfer is in progress.
    Transferring {
        /// The number of bytes received.
        bytes_received: u64,
    },
    /// The transfer failed.
    TransferFailed,
    /// A payload has been received.
    PayloadReceived {
        /// The received payload.
        payload: PayloadFfi,
    },
}

impl TryFrom<IncomingTransferState> for IncomingTransferStateFfi {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: IncomingTransferState) -> Result<Self, Self::Error> {
        match value {
            IncomingTransferState::Transferring { bytes_received } => {
                Ok(IncomingTransferStateFfi::Transferring { bytes_received: bytes_received as u64 })
            }
            IncomingTransferState::TransferFailed => Ok(IncomingTransferStateFfi::TransferFailed),
            IncomingTransferState::PayloadReceived { payload } => {
                Ok(IncomingTransferStateFfi::PayloadReceived { payload: payload.try_into()? })
            }
        }
    }
}

/// Type of payload. Used for incoming transfer before the payload transfer is complete.
#[derive(uniffi::Enum, Clone, Debug)]
pub enum IncomingPayloadTypeFfi {
    /// The payload content is a simple byte array.
    Bytes {
        /// The total number of bytes in the payload.
        total_bytes: u64,
    },
    /// The payload content represents a stream of bytes.
    Streaming,
    /// The payload content is a file.
    File {
        /// The offset within the file.
        offset: u64,
        /// The name of the file.
        file_name: String,
        /// The parent folder of the file, if any.
        parent_folder: Option<String>,
        /// The total size of the file.
        size: u64,
    },
}

impl From<IncomingPayloadType> for IncomingPayloadTypeFfi {
    fn from(value: IncomingPayloadType) -> Self {
        match value {
            IncomingPayloadType::Bytes { total_bytes } => {
                IncomingPayloadTypeFfi::Bytes { total_bytes: total_bytes as u64 }
            }
            IncomingPayloadType::Streaming => IncomingPayloadTypeFfi::Streaming,
            IncomingPayloadType::File { offset, file_name, parent_folder, size } => {
                IncomingPayloadTypeFfi::File {
                    offset: offset as u64,
                    file_name,
                    parent_folder,
                    size: size as u64,
                }
            }
        }
    }
}

/// Represents the result of authenticating a peer device.
#[derive(uniffi::Enum)]
pub enum AuthenticationResultFfi {
    /// Private authentication result.
    Private,
    /// Mutual acquaintances authentication result.
    MutualAcquaintances,
    /// Acquaintances authentication result.
    Acquaintances {
        /// The PIN-code validator.
        pin_code_validator: Arc<PinCodeValidatorFfi>,
    },
    /// Public authentication result.
    Public {
        /// The PIN-code validator.
        pin_code_validator: Arc<PinCodeValidatorFfi>,
    },
}

/// The protocol used for device discovery.
#[derive(uniffi::Enum, Debug)]
pub enum DiscoveryProtocolFfi {
    /// The Nearby Presence protocol.
    Presence {
        /// The service to be discovered.
        service_id: ServiceIdFfi,
    },
}

impl From<DiscoveryProtocol> for DiscoveryProtocolFfi {
    fn from(value: DiscoveryProtocol) -> Self {
        match value {
            DiscoveryProtocol::Presence { service_id } => {
                DiscoveryProtocolFfi::Presence { service_id: service_id.into() }
            }
        }
    }
}

impl TryFrom<DiscoveryProtocolFfi> for DiscoveryProtocol {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: DiscoveryProtocolFfi) -> Result<Self, Self::Error> {
        Ok(match value {
            DiscoveryProtocolFfi::Presence { service_id } => {
                DiscoveryProtocol::Presence { service_id: service_id.try_into()? }
            }
        })
    }
}

/// Events reported during a connection with a peer device.
#[derive(uniffi::Enum)]
pub enum ConnectionEventFfi {
    /// The connection is queued.
    Queued,
    /// The connection failed.
    ConnectionFailed {
        /// The cause of the failure.
        cause: ConnectionFailureCauseFfi,
    },
    /// The connection is initializing.
    ConnectionInit {
        /// The updated device information.
        device_info: Option<DeviceInfoFfi>,
        /// The authentication result.
        auth_result: AuthenticationResultFfi,
        /// The provider.
        provider: Option<String>,
        /// The handshake data.
        handshake_data: Option<Vec<u8>>,
    },
    /// The connection was established.
    Connected,
    /// The connection was rejected.
    Rejected,
    /// The bandwidth upgrade request failed.
    BandwidthUpgradeFailed,
    /// The bandwidth was upgraded.
    BandwidthUpgraded {
        /// The peer's IP address.
        peer_ip_address: Option<String>,
    },
    /// The device was disconnected.
    Disconnected {
        /// The reason for the disconnection.
        reason: Option<Vec<u8>>,
    },
    /// An outgoing transfer event.
    OutgoingTransfer {
        /// The payload ID.
        payload_id: u64,
        /// The state of the transfer.
        state: OutgoingTransferStateFfi,
    },
    /// An incoming transfer event.
    IncomingTransfer {
        /// The payload ID.
        payload_id: u64,
        /// Type of the incoming payload.
        incoming_payload_type: IncomingPayloadTypeFfi,
        /// The state of the transfer.
        state: IncomingTransferStateFfi,
    },
}

impl TryFrom<ConnectionEvent> for ConnectionEventFfi {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: ConnectionEvent) -> Result<Self, Self::Error> {
        Ok(match value {
            ConnectionEvent::Queued => ConnectionEventFfi::Queued,
            ConnectionEvent::ConnectionFailed { cause } => {
                ConnectionEventFfi::ConnectionFailed { cause: cause.into() }
            }
            ConnectionEvent::ConnectionInit {
                device_info,
                auth_result,
                provider,
                handshake_data,
            } => ConnectionEventFfi::ConnectionInit {
                device_info: device_info.map(|d| d.into()),
                auth_result: auth_result.into(),
                provider,
                handshake_data,
            },
            ConnectionEvent::Connected => ConnectionEventFfi::Connected,
            ConnectionEvent::Rejected => ConnectionEventFfi::Rejected,
            ConnectionEvent::BandwidthUpgradeFailed => ConnectionEventFfi::BandwidthUpgradeFailed,
            ConnectionEvent::BandwidthUpgraded { peer_ip_address } => {
                ConnectionEventFfi::BandwidthUpgraded {
                    peer_ip_address: peer_ip_address.map(|ip| ip.to_string()),
                }
            }
            ConnectionEvent::Disconnected { reason } => ConnectionEventFfi::Disconnected { reason },
            ConnectionEvent::OutgoingTransfer { payload_id, state } => {
                ConnectionEventFfi::OutgoingTransfer {
                    payload_id: payload_id.0,
                    state: state.into(),
                }
            }
            ConnectionEvent::IncomingTransfer { payload_id, incoming_payload_type, state } => {
                ConnectionEventFfi::IncomingTransfer {
                    payload_id: payload_id.0,
                    incoming_payload_type: incoming_payload_type.into(),
                    state: state.try_into()?,
                }
            }
        })
    }
}

impl From<AuthenticationResult> for AuthenticationResultFfi {
    fn from(value: AuthenticationResult) -> Self {
        match value {
            AuthenticationResult::Private => AuthenticationResultFfi::Private,
            AuthenticationResult::MutualAcquaintances => {
                AuthenticationResultFfi::MutualAcquaintances
            }
            AuthenticationResult::Acquaintances { pin_code_validator } => {
                AuthenticationResultFfi::Acquaintances {
                    pin_code_validator: Arc::new(pin_code_validator.into()),
                }
            }
            AuthenticationResult::Public { pin_code_validator } => {
                AuthenticationResultFfi::Public {
                    pin_code_validator: Arc::new(pin_code_validator.into()),
                }
            }
        }
    }
}

/// Type of the broadcast device.
#[derive(uniffi::Enum)]
pub enum DeviceTypeFfi {
    /// Unknown device type.
    Unknown,
    /// Phone.
    Phone,
    /// Tablet.
    Tablet,
    /// Laptop.
    Laptop,
    /// Desktop.
    Desktop,
    /// TV.
    Tv,
    /// Watch.
    Watch,
    /// Auto
    Automotive,
    /// XR
    Xr,
}

impl From<DeviceType> for DeviceTypeFfi {
    fn from(value: DeviceType) -> Self {
        match value {
            DeviceType::Unknown => DeviceTypeFfi::Unknown,
            DeviceType::Phone => DeviceTypeFfi::Phone,
            DeviceType::Tablet => DeviceTypeFfi::Tablet,
            DeviceType::Laptop => DeviceTypeFfi::Laptop,
            DeviceType::Desktop => DeviceTypeFfi::Desktop,
            DeviceType::Tv => DeviceTypeFfi::Tv,
            DeviceType::Watch => DeviceTypeFfi::Watch,
            DeviceType::Automotive => DeviceTypeFfi::Automotive,
            DeviceType::Xr => DeviceTypeFfi::Xr,
        }
    }
}

impl From<DeviceTypeFfi> for DeviceType {
    fn from(value: DeviceTypeFfi) -> Self {
        match value {
            DeviceTypeFfi::Unknown => DeviceType::Unknown,
            DeviceTypeFfi::Phone => DeviceType::Phone,
            DeviceTypeFfi::Tablet => DeviceType::Tablet,
            DeviceTypeFfi::Laptop => DeviceType::Laptop,
            DeviceTypeFfi::Desktop => DeviceType::Desktop,
            DeviceTypeFfi::Tv => DeviceType::Tv,
            DeviceTypeFfi::Watch => DeviceType::Watch,
            DeviceTypeFfi::Automotive => DeviceType::Automotive,
            DeviceTypeFfi::Xr => DeviceType::Xr,
        }
    }
}

/// Information for a presence device.
#[derive(uniffi::Record)]
pub struct PresenceDeviceFfi {
    /// The name of the device.
    pub name: String,
    /// Whether the name is truncated.
    pub is_name_truncated: bool,
    /// The URL of the device's image.
    pub image_url: Option<String>,
    /// The type of the device.
    pub device_type: DeviceTypeFfi,
    /// Additional data elements.
    pub data_elements: Vec<DataElementFfi>,
    /// The visibility scope of the device.
    pub visibility_scope: VisibilityScopeFfi,
}

/// Contains specific information about a NearbyDevice.
#[derive(uniffi::Enum)]
pub enum DeviceInfoFfi {
    /// Presence device information.
    Presence(PresenceDeviceFfi),
    /// Legacy device information.
    Legacy {
        /// The endpoint information.
        endpoint_info: Vec<u8>,
    },
}

impl From<DeviceInfo> for DeviceInfoFfi {
    fn from(value: DeviceInfo) -> Self {
        match value {
            DeviceInfo::Presence {
                name,
                is_name_truncated,
                image_url,
                device_type,
                data_elements,
                visibility_scope,
            } => DeviceInfoFfi::Presence(PresenceDeviceFfi {
                name,
                is_name_truncated,
                image_url,
                device_type: device_type.into(),
                data_elements: data_elements.into_iter().map(|de| de.into()).collect(),
                visibility_scope: visibility_scope.into(),
            }),
            DeviceInfo::Legacy { endpoint_info } => DeviceInfoFfi::Legacy { endpoint_info },
        }
    }
}

/// Information about the local device.
#[derive(uniffi::Record)]
pub struct LocalDeviceInfoFfi {
    /// The name of the local device.
    pub device_name: String,
}

impl From<LocalDeviceInfoFfi> for LocalDeviceInfo {
    fn from(value: LocalDeviceInfoFfi) -> Self {
        LocalDeviceInfo { device_name: value.device_name }
    }
}

/// Represents a device participating in the Nearby Presence protocol.
#[derive(uniffi::Record)]
pub struct NearbyDeviceFfi {
    /// The ID of the device.
    pub device_id: u64,
    /// Information about the device.
    pub device_info: DeviceInfoFfi,
}

impl From<NearbyDevice> for NearbyDeviceFfi {
    fn from(value: NearbyDevice) -> Self {
        NearbyDeviceFfi {
            device_id: value.device_id(),
            device_info: value.device_info().clone().into(),
        }
    }
}

/// FFI wrapper for the `PinCodeValidator` trait.
#[derive(uniffi::Object)]
pub struct PinCodeValidatorFfi {
    pin_code_validator: Mutex<Option<Box<dyn PinCodeValidator>>>,
}

impl From<Box<dyn PinCodeValidator>> for PinCodeValidatorFfi {
    fn from(pin_code_validator: Box<dyn PinCodeValidator>) -> Self {
        Self { pin_code_validator: Mutex::new(Some(pin_code_validator)) }
    }
}

#[uniffi::export]
impl PinCodeValidatorFfi {
    /// Retrieves the PIN code.
    pub fn pin_code(&self) -> Result<String, BetoCoreErrorFfi> {
        // SAFETY: A poisoned mutex is a fatal error.
        #[allow(clippy::expect_used)]
        let pin_code_validator = self.pin_code_validator.lock().expect("Mutex poisoned");
        Ok(pin_code_validator
            .as_ref()
            .ok_or(BetoCoreErrorFfi::InvalidTokenValidator)?
            .pin_code()
            .to_string())
    }
    /// Accepts the PIN code.
    pub fn accept(&self) {
        // SAFETY: A poisoned mutex is a fatal error.
        #[allow(clippy::expect_used)]
        let mut pin_code_validator = self.pin_code_validator.lock().expect("Mutex poisoned");
        let pin_code_validator =
            pin_code_validator.take().ok_or(BetoCoreErrorFfi::InvalidTokenValidator);
        if let Ok(pin_code_validator) = pin_code_validator {
            pin_code_validator.accept();
        }
    }

    /// Rejects the PIN code.
    pub fn reject(&self, reason: Option<Vec<u8>>) {
        // SAFETY: A poisoned mutex is a fatal error.
        #[allow(clippy::expect_used)]
        let mut pin_code_validator = self.pin_code_validator.lock().expect("Mutex poisoned");
        let pin_code_validator =
            pin_code_validator.take().ok_or(BetoCoreErrorFfi::InvalidTokenValidator);
        if let Ok(pin_code_validator) = pin_code_validator {
            pin_code_validator.reject(reason);
        }
    }
}

/// Represents the urgency or importance of a discovery request.
#[derive(uniffi::Enum, Debug)]
pub enum DiscoveryPriorityFfi {
    /// Passive discovery.
    Passive,
    /// Ambient discovery.
    Ambient,
    /// Active discovery.
    Active,
}

impl From<DiscoveryPriorityFfi> for DiscoveryPriority {
    fn from(value: DiscoveryPriorityFfi) -> Self {
        match value {
            DiscoveryPriorityFfi::Passive => DiscoveryPriority::Passive,
            DiscoveryPriorityFfi::Ambient => DiscoveryPriority::Ambient,
            DiscoveryPriorityFfi::Active => DiscoveryPriority::Active,
        }
    }
}

/// The accuracy required for zone detection.
#[derive(uniffi::Enum, Debug)]
pub enum RangingAccuracyRequirementFfi {
    /// Coarse accuracy.
    Coarse,
    /// Best-efforts accuracy.
    BestEfforts,
}

impl From<RangingAccuracyRequirementFfi> for RangingAccuracyRequirement {
    fn from(value: RangingAccuracyRequirementFfi) -> Self {
        match value {
            RangingAccuracyRequirementFfi::Coarse => RangingAccuracyRequirement::Coarse,
            RangingAccuracyRequirementFfi::BestEfforts => RangingAccuracyRequirement::BestEfforts,
        }
    }
}

/// Requests discovery of devices within a specific zone.
#[derive(uniffi::Record, Debug)]
pub struct ZoneRequestFfi {
    /// The proximity of the device.
    pub proximity: ProximityFfi,
    /// The accuracy required for ranging.
    pub ranging_accuracy_requirement: RangingAccuracyRequirementFfi,
}

impl From<ZoneRequestFfi> for ZoneRequest {
    fn from(value: ZoneRequestFfi) -> Self {
        ZoneRequest::new(value.proximity.into(), value.ranging_accuracy_requirement.into())
    }
}

/// A request to discover nearby devices.
#[derive(uniffi::Record, Debug)]
pub struct DiscoveryRequestFfi {
    /// The protocol to use for discovery.
    pub protocol: DiscoveryProtocolFfi,
    /// The priority of the discovery request.
    pub priority: DiscoveryPriorityFfi,
    /// The visibility scope of the discovery.
    pub visibility_scope: VisibilityScopeFfi,
    /// The zone request for discovery.
    pub zone_request: Option<ZoneRequestFfi>,
    /// The required capabilities of the device.
    pub required_capabilities: Vec<DeviceCapabilityFfi>,
}

impl TryFrom<DiscoveryRequestFfi> for DiscoveryRequest {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: DiscoveryRequestFfi) -> Result<Self, Self::Error> {
        Ok(DiscoveryRequest::new(
            value.protocol.try_into()?,
            value.priority.into(),
            value.visibility_scope.into(),
            value.zone_request.map(|z| z.into()),
            value.required_capabilities.into_iter().map(|dc| dc.into()).collect(),
        ))
    }
}

/// Events reported during the device discovery process.
#[derive(uniffi::Enum)]
pub enum DiscoveryEventFfi {
    /// A device was discovered.
    Discovered {
        /// The discovered device.
        device: NearbyDeviceFfi,
    },
    /// A discovered device was updated.
    Update {
        /// The updated device.
        device: NearbyDeviceFfi,
    },
    /// A discovered device was lost.
    Lost {
        /// The lost device.
        device: NearbyDeviceFfi,
    },
}

impl From<DiscoveryEvent> for DiscoveryEventFfi {
    fn from(value: DiscoveryEvent) -> Self {
        match value {
            DiscoveryEvent::Discovered { device } => {
                DiscoveryEventFfi::Discovered { device: device.into() }
            }
            DiscoveryEvent::Update { device } => {
                DiscoveryEventFfi::Update { device: device.into() }
            }
            DiscoveryEvent::Lost { device } => DiscoveryEventFfi::Lost { device: device.into() },
        }
    }
}

/// Constraints on the connection topology.
#[derive(uniffi::Enum)]
pub enum ConnectionTopologyConstraintsFfi {
    /// Indicates that the connection should allow for a many-to-many topology (e.g., mesh or infrastructure Wi-Fi),
    /// where multiple devices can communicate with each other without blocking other connections on the same network.
    ManyToMany,
    /// Indicates whether this device must act as the network host (e.g., SoftAP owner, P2P Group Owner)
    /// in a one-to-many topology. If true, the device will prioritize mediums and roles where it can
    /// be the central authority.
    HostRoleRequired,
    /// No topology constraints.
    None,
}

impl From<ConnectionTopologyConstraintsFfi> for ConnectionTopologyConstraints {
    fn from(value: ConnectionTopologyConstraintsFfi) -> Self {
        match value {
            ConnectionTopologyConstraintsFfi::ManyToMany => {
                ConnectionTopologyConstraints::ManyToMany
            }
            ConnectionTopologyConstraintsFfi::HostRoleRequired => {
                ConnectionTopologyConstraints::HostRoleRequired
            }
            ConnectionTopologyConstraintsFfi::None => ConnectionTopologyConstraints::None,
        }
    }
}

/// Constraints provided by the client to guide bandwidth management decisions.
#[derive(uniffi::Enum)]
pub enum ConnectionConstraintsFfi {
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
        topology: ConnectionTopologyConstraintsFfi,
    },
}

impl From<ConnectionConstraintsFfi> for ConnectionConstraints {
    fn from(value: ConnectionConstraintsFfi) -> Self {
        match value {
            ConnectionConstraintsFfi::LowBandwidth => ConnectionConstraints::LowBandwidth,
            ConnectionConstraintsFfi::HighBandwidth { ip_network, mobility, topology } => {
                ConnectionConstraints::HighBandwidth {
                    ip_network,
                    mobility,
                    topology: topology.into(),
                }
            }
        }
    }
}

/// A request to establish a connection with a peer device.
#[derive(uniffi::Record)]
pub struct ConnectionRequestFfi {
    /// Specifies the constraints for the connection.
    pub connection_constraints: ConnectionConstraintsFfi,
    /// Handshake data.
    pub handshake_data: Option<Vec<u8>>,
}

impl From<ConnectionRequestFfi> for ConnectionRequest {
    fn from(value: ConnectionRequestFfi) -> Self {
        ConnectionRequest::new(value.connection_constraints.into(), value.handshake_data, None)
    }
}

impl TryFrom<NearbyDeviceFfi> for NearbyDevice {
    type Error = BetoCoreErrorFfi;
    fn try_from(value: NearbyDeviceFfi) -> Result<Self, Self::Error> {
        Ok(NearbyDevice::new(value.device_id, value.device_info.try_into()?))
    }
}

impl TryFrom<DeviceInfoFfi> for DeviceInfo {
    type Error = BetoCoreErrorFfi;
    fn try_from(value: DeviceInfoFfi) -> Result<Self, Self::Error> {
        Ok(match value {
            DeviceInfoFfi::Presence(presence) => {
                let data_elements = presence
                    .data_elements
                    .into_iter()
                    .map(|de| de.try_into())
                    .collect::<Result<_, _>>()?;
                DeviceInfo::Presence {
                    name: presence.name,
                    is_name_truncated: presence.is_name_truncated,
                    image_url: presence.image_url,
                    device_type: presence.device_type.into(),
                    data_elements,
                    visibility_scope: presence.visibility_scope.into(),
                }
            }
            DeviceInfoFfi::Legacy { endpoint_info } => DeviceInfo::Legacy { endpoint_info },
        })
    }
}
