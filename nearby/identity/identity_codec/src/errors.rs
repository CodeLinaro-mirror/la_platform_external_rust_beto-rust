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

use identity_manager::errors::{CredentialsError, IdentityManagerError};
use thiserror::Error;

/// Encoding with visibility error type for identity manager.
#[derive(Error, Debug)]
pub enum EncodingWithVisibilityError {
    /// Unsupport API request.
    #[error("Unsupported API request")]
    UnsupportedApiRequest,
    /// Invalid encoding request.
    #[error("Invalid encoding request")]
    InvalidEncodingRequest {
        /// Encoding failure.
        #[from]
        source: InvalidEncodingRequest,
    },
    /// Tx power out of range.
    #[error("Tx power out of range.")]
    TxPowerOutOfRange {
        /// Error conversion from up_adv::shared_data::TxPowerOutOfRange.
        #[from]
        source: up_adv::shared_data::TxPowerOutOfRange,
    },
    /// Device info is malformed.
    #[error("Device info DE is malformed.")]
    DeviceInfoMalformed {
        /// Error conversion from up_adv::shared_data::DeviceInfoMalformed.
        error: up_adv::shared_data::DeviceInfoMalformed,
    },
    /// Service ID error.
    #[error("Service ID error")]
    ServiceIdEncodingError {
        /// Service ID error.
        #[from]
        source: up_adv::v0::data_elements::ServiceIdError,
    },
    /// Credentials error.
    #[error("Credentials error")]
    CredentialsError(#[from] CredentialsError),
    /// Encrypted identity feature is not enabled.
    #[error("Encrypted identity feature is not enabled.")]
    EncryptedIdentityFeatureNotEnabled,
    /// Serialization error.
    #[error("Serialization error")]
    SerializationError,
}

/// Invalid encoding request error type for identity manager.
#[derive(Error, Debug)]
pub enum InvalidEncodingRequest {
    /// Insufficient advertising space.
    #[error("Insufficient advertising space.")]
    AdvError(#[from] up_adv::v0::serialize::AddDataElementError),
    /// Add section error.
    #[error("Section error.")]
    SectionError(#[from] up_adv::v0::serialize::AddSectionError),
    /// Context sync sequence number is out of range.
    #[error("Context sync sequence number is out of range.")]
    ContextSeqError {
        /// Error conversion from up_adv::shared_data::ContextSyncSeqNumOutOfRange.
        error: up_adv::shared_data::ContextSyncSeqNumOutOfRange,
    },
    /// Public sections cannot be merged with non-public sections.
    #[error("Public sections cannot be merged with non-public sections.")]
    InvalidPublicNonPublicMerge,
    /// Invalid connectivity info.
    #[error("Invalid connectivity info: {0}")]
    InvalidConnectivityInfoDataElement(String),
}

impl From<up_adv::v0::serialize::AddDataElementError> for EncodingWithVisibilityError {
    fn from(source: up_adv::v0::serialize::AddDataElementError) -> Self {
        let invalid_error = InvalidEncodingRequest::from(source);
        EncodingWithVisibilityError::InvalidEncodingRequest { source: invalid_error }
    }
}

impl From<up_adv::v0::serialize::AddSectionError> for EncodingWithVisibilityError {
    fn from(source: up_adv::v0::serialize::AddSectionError) -> Self {
        let invalid_error = InvalidEncodingRequest::from(source);
        EncodingWithVisibilityError::InvalidEncodingRequest { source: invalid_error }
    }
}

impl From<up_adv::shared_data::ContextSyncSeqNumOutOfRange> for EncodingWithVisibilityError {
    fn from(source: up_adv::shared_data::ContextSyncSeqNumOutOfRange) -> Self {
        let invalid_error = InvalidEncodingRequest::ContextSeqError { error: source };
        EncodingWithVisibilityError::InvalidEncodingRequest { source: invalid_error }
    }
}

impl From<up_adv::shared_data::DeviceInfoMalformed> for EncodingWithVisibilityError {
    fn from(source: up_adv::shared_data::DeviceInfoMalformed) -> Self {
        EncodingWithVisibilityError::DeviceInfoMalformed { error: source }
    }
}

/// Decoding with visibility error type for identity manager.
#[derive(Error, Debug)]
pub enum DecodingWithVisibilityError {
    /// Invalid visibility scope.
    #[error("Invalid visibility scope")]
    InvalidVisibilityScope,
    /// Advertisement deserialization error.
    #[error("Advertisement deserialization error.")]
    AdvDeserializationError {
        /// Error conversion from up_adv::AdvDeserializationError.
        #[from]
        source: up_adv::AdvDeserializationError,
    },
    /// Supported services deserialization error.
    #[error("Supported services deserialization error")]
    SupportedServicesDeserializationError {
        /// Conversion for up_adv::v0::data_elements::service_info::SupportedServicesDeserializationError.
        error: up_adv::v0::data_elements::service_info::SupportedServicesDeserializationError,
    },
    /// Data element deserialization error.
    #[error("Data element deserialization error")]
    DataElementDeserializationError(#[from] DataElementDeserializationError),
    /// Data element parse error
    #[error("Data element parse error")]
    DataElementParseError {
        /// Error conversion from up_adv::v0::deserialize::data_element::DataElementParseError.
        #[from]
        source: up_adv::v0::deserialize::data_element::DataElementParseError,
    },
    /// TxPower malformed error.
    #[error("Tx power malformed")]
    TxPowerMalformed {
        /// Error conversion from up_adv::v0::data_elements::TxPowerMalformed.
        error: up_adv::v0::data_elements::TxPowerMalformed,
    },
    /// Failed to retrieve encrypted metadata for decryption.
    #[error("Metadata retrieval failed: {0}")]
    MetadataRetrievalFailed(String),
    /// The retrieved metadata failed to decrypt.
    #[error("Metadata decryption failed")]
    MetadataDecryptionFailed,
    /// Protobuf decode error.
    #[error("Failed to decode metadata with protobuf library")]
    ProtobufDecodeError {
        /// Error conversion from protobuf::DecodeError.
        #[from]
        source: protobuf::ParseError,
    },
    /// Credentials error.
    #[error("Credentials error")]
    CredentialsError(#[from] CredentialsError),
    /// Device name String utf8 decoding error.
    #[error("Device name string utf8 decoding error.")]
    DeviceNameDecodingFailure,
    /// Missing broadcast session ID.
    #[error("Missing broadcast session ID.")]
    MissingBroadcastSessionId,
    /// Public section illegally chained with other sections.
    #[error("Invalid public frame chained with other sections.")]
    InvalidPublicFrame,
    /// Invalid advertisement format for the current decoding mode.
    #[error("Invalid advertisement format: {0}")]
    InvalidAdvertisementFormat(String),
    /// BLE L2CAP PSM malformed.
    #[error("BLE L2CAP PSM malformed")]
    BleL2capPsmMalformed {
        /// Conversion for up_adv::v0::data_elements::BleL2capPsmMalformed.
        error: up_adv::v0::data_elements::BleL2capPsmMalformed,
    },
    /// Wi-Fi Aware supported malformed.
    #[error("Wi-Fi Aware supported malformed")]
    WifiAwareSupportedMalformed {
        /// Conversion for up_adv::v0::data_elements::WifiAwareSupportedMalformed.
        error: up_adv::v0::data_elements::WifiAwareSupportedMalformed,
    },
    /// Service information deserialization error.
    #[error("Service information deserialization error")]
    ServiceInformationDeserializationError {
        /// Conversion for up_adv::v0::data_elements::service_info::ServiceInformationDeserializationError.
        error: up_adv::v0::data_elements::service_info::ServiceInformationDeserializationError,
    },
    /// Idenitity manager error.
    #[error("Identity manager error")]
    IdentityManagerError(#[from] IdentityManagerError),
    /// The OOB payload format is invalid.
    #[error("Invalid OOB format")]
    InvalidOobFormat,
    /// Ephemeral Public Key Data Element (0x0B) is missing.
    #[error("Missing ephemeral public key Data Element 0x0B")]
    MissingPublicKeyDE,
}

/// Data element deserialization error.
#[derive(Error, Debug)]
pub enum DataElementDeserializationError {
    /// Failed to deserialize connectivity info.
    #[error("Failed to deserialize connectivity info")]
    ConnectivityInfo {
        /// Conversion for up_adv::v0::data_elements::ConnectivityInfoDeserializationError.
        error: up_adv::v0::data_elements::ConnectivityInfoDeserializationError,
    },
    /// Failed to deserialize context sync seq num.
    #[error("Failed to deserialize context sync seq num")]
    ContextSyncSeqNum {
        /// Conversion for up_adv::v0::data_elements::ContextSyncSeqNumMalformed.
        error: up_adv::v0::data_elements::ContextSyncSeqNumMalformed,
    },
    /// Failed to deserialize cast id.
    #[error("Failed to deserialize cast id")]
    CastId {
        /// Conversion for up_adv::v0::data_elements::CastIdDeserializationError.
        error: up_adv::v0::data_elements::CastIdDeserializationError,
    },
    /// Failed to deserialize media dedupe id.
    #[error("Failed to deserialize media dedupe id")]
    MediaDeduplicationId {
        /// Conversion for up_adv::v0::data_elements::MediaDeduplicationIdDeserializationError.
        error: up_adv::v0::data_elements::MediaDeduplicationIdDeserializationError,
    },
    /// Failed to deserialize broadcast session ID.
    #[error("Failed to deserialize broadcast session ID")]
    BroadcastSessionId {
        /// Conversion for up_adv::v0::data_elements::BroadcastSessionIdMalformed.
        error: up_adv::v0::data_elements::BroadcastSessionIdMalformed,
    },
    /// Failed to deserialize capability bitset.
    #[error("Failed to deserialize capability bitset")]
    CapabilityBitset {
        /// Conversion for up_adv::extended::data_elements::CapabilityBitsetDeserializationError.
        error: up_adv::shared_data::CapabilityBitsetDeserializationError,
    },
    /// Device info deserialization error.
    #[error("Device information deserialization error")]
    DeviceInformationDeserializationError {
        /// Conversion for up_adv::v0::data_elements::DeviceInformationDeserializationError.
        error: up_adv::v0::data_elements::DeviceInformationDeserializationError,
    },
    /// Discovery type deserialization error.
    #[error("Discovery type deserialization error")]
    DiscoveryTypeDeserializationError {
        /// Conversion for up_adv::v0::data_elements::DiscoveryTypeDeserializationError.
        error: up_adv::v0::data_elements::DiscoveryTypeMalformed,
    },
    /// Device type deserialization error.
    #[error("Device type deserialization error")]
    DeviceTypeDeserializationError {
        /// Conversion for up_adv::v0::data_elements::DeviceTypeDeserializationError.
        error: up_adv::v0::data_elements::DeviceTypeDeserializationError,
    },
    /// Failed to deserialize saved device filter.
    #[error("Failed to deserialize saved device filter")]
    SavedDeviceFilter {
        /// Conversion for up_adv::v0::data_elements::saved_device_filter::SavedDeviceFilterDeserializationError.
        error:
            up_adv::v0::data_elements::saved_device_filter::SavedDeviceFilterDeserializationError,
    },
}

impl From<up_adv::v0::data_elements::service_info::ServiceInformationDeserializationError>
    for DecodingWithVisibilityError
{
    fn from(
        source: up_adv::v0::data_elements::service_info::ServiceInformationDeserializationError,
    ) -> Self {
        DecodingWithVisibilityError::ServiceInformationDeserializationError { error: source }
    }
}

impl From<up_adv::v0::data_elements::BleL2capPsmMalformed> for DecodingWithVisibilityError {
    fn from(source: up_adv::v0::data_elements::BleL2capPsmMalformed) -> Self {
        DecodingWithVisibilityError::BleL2capPsmMalformed { error: source }
    }
}

impl From<up_adv::v0::data_elements::WifiAwareSupportedMalformed> for DecodingWithVisibilityError {
    fn from(source: up_adv::v0::data_elements::WifiAwareSupportedMalformed) -> Self {
        DecodingWithVisibilityError::WifiAwareSupportedMalformed { error: source }
    }
}

impl From<up_adv::v0::data_elements::TxPowerMalformed> for DecodingWithVisibilityError {
    fn from(source: up_adv::v0::data_elements::TxPowerMalformed) -> Self {
        DecodingWithVisibilityError::TxPowerMalformed { error: source }
    }
}

impl From<up_adv::v0::data_elements::service_info::SupportedServicesDeserializationError>
    for DecodingWithVisibilityError
{
    fn from(
        source: up_adv::v0::data_elements::service_info::SupportedServicesDeserializationError,
    ) -> Self {
        DecodingWithVisibilityError::SupportedServicesDeserializationError { error: source }
    }
}

impl From<up_adv::v0::data_elements::ConnectivityInfoDeserializationError>
    for DecodingWithVisibilityError
{
    fn from(source: up_adv::v0::data_elements::ConnectivityInfoDeserializationError) -> Self {
        let error = DataElementDeserializationError::ConnectivityInfo { error: source };
        DecodingWithVisibilityError::from(error)
    }
}

impl From<up_adv::v0::data_elements::ContextSyncSeqNumMalformed> for DecodingWithVisibilityError {
    fn from(source: up_adv::v0::data_elements::ContextSyncSeqNumMalformed) -> Self {
        let error = DataElementDeserializationError::ContextSyncSeqNum { error: source };
        DecodingWithVisibilityError::from(error)
    }
}

impl From<up_adv::v0::data_elements::CastIdDeserializationError> for DecodingWithVisibilityError {
    fn from(source: up_adv::v0::data_elements::CastIdDeserializationError) -> Self {
        let error = DataElementDeserializationError::CastId { error: source };
        DecodingWithVisibilityError::from(error)
    }
}

impl From<up_adv::v0::data_elements::MediaDeduplicationIdDeserializationError>
    for DecodingWithVisibilityError
{
    fn from(source: up_adv::v0::data_elements::MediaDeduplicationIdDeserializationError) -> Self {
        let error = DataElementDeserializationError::MediaDeduplicationId { error: source };
        DecodingWithVisibilityError::from(error)
    }
}

impl From<up_adv::v0::data_elements::BroadcastSessionIdMalformed> for DecodingWithVisibilityError {
    fn from(source: up_adv::v0::data_elements::BroadcastSessionIdMalformed) -> Self {
        let error = DataElementDeserializationError::BroadcastSessionId { error: source };
        DecodingWithVisibilityError::from(error)
    }
}

impl From<up_adv::shared_data::CapabilityBitsetDeserializationError>
    for DecodingWithVisibilityError
{
    fn from(source: up_adv::shared_data::CapabilityBitsetDeserializationError) -> Self {
        let error = DataElementDeserializationError::CapabilityBitset { error: source };
        DecodingWithVisibilityError::from(error)
    }
}

impl From<up_adv::v0::data_elements::DeviceInformationDeserializationError>
    for DecodingWithVisibilityError
{
    fn from(source: up_adv::v0::data_elements::DeviceInformationDeserializationError) -> Self {
        let error = DataElementDeserializationError::DeviceInformationDeserializationError {
            error: source,
        };
        DecodingWithVisibilityError::from(error)
    }
}

impl From<up_adv::v0::data_elements::DiscoveryTypeMalformed> for DecodingWithVisibilityError {
    fn from(source: up_adv::v0::data_elements::DiscoveryTypeMalformed) -> Self {
        let error =
            DataElementDeserializationError::DiscoveryTypeDeserializationError { error: source };
        DecodingWithVisibilityError::from(error)
    }
}

impl From<up_adv::v0::data_elements::DeviceTypeDeserializationError>
    for DecodingWithVisibilityError
{
    fn from(source: up_adv::v0::data_elements::DeviceTypeDeserializationError) -> Self {
        let error =
            DataElementDeserializationError::DeviceTypeDeserializationError { error: source };
        DecodingWithVisibilityError::from(error)
    }
}

impl From<up_adv::v0::data_elements::saved_device_filter::SavedDeviceFilterDeserializationError>
    for DecodingWithVisibilityError
{
    fn from(
        source: up_adv::v0::data_elements::saved_device_filter::SavedDeviceFilterDeserializationError,
    ) -> Self {
        let error = DataElementDeserializationError::SavedDeviceFilter { error: source };
        DecodingWithVisibilityError::from(error)
    }
}
