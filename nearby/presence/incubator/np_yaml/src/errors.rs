// Copyright 2022 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Error messages to deliver to the user when checking a parsed NP
//! advertisement YAML file for validity.

use crate::context::*;
use crate::parser::*;
use serde::Serialize;
use std::fmt;
use std::ops::RangeInclusive;

/// Blanket error raised when a parsed advertisement fails
/// to serialize [for any reason].
#[derive(Debug)]
pub struct InvalidAdvertisementError;

/// Error raised when an advertisement file has zero or more
/// than one advertisement(s), where one was expected
#[derive(Debug)]
pub struct NotASingleAdvertisementError {
    pub(crate) num_advertisements: usize,
    pub(crate) file_path: String,
}

impl fmt::Display for NotASingleAdvertisementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.num_advertisements == 0 {
            write!(f, "No advertisements are present in {}", &self.file_path)
        } else {
            write!(f, "More than one advertisement was present in {}. Please specify only one advertisement.", &self.file_path)
        }
    }
}

impl std::error::Error for NotASingleAdvertisementError {}

/// Blanket formatter which takes a YAML-serializable object
/// and prints out its YAML serialization
fn fmt_as_yaml<T: ?Sized + Serialize>(value: &T, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let maybe_yaml = serde_yaml::to_string(value);
    match maybe_yaml {
        Result::Ok(yaml_string) => {
            //The serialized YAML string may have leading or trailing whitespace,
            //so we should trim it for nice inline formatting
            write!(f, "{}", yaml_string.trim())
        }
        Result::Err(err) => {
            let type_name = std::any::type_name::<T>();
            eprintln!("Unexpected failure to serialize a {type_name}: {err}");
            panic!();
        }
    }
}

impl fmt::Display for DataElement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt_as_yaml(&self, f)
    }
}

impl fmt::Display for Encoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt_as_yaml(&self, f)
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt_as_yaml(&self, f)
    }
}

/// Error for when an Action is not valid for
/// a given advertisement version
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionWrongVersionError<'a> {
    pub advertisement_version: AdvertisementVersion,
    pub action: &'a Action,
}

impl fmt::Display for ActionWrongVersionError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Action [{}] is not valid for advertisement version {}",
            &self.action, &self.advertisement_version
        )
    }
}

/// Error for when a DE is not valid for a given
/// advertisement version
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataElementWrongVersionError<'a> {
    pub advertisement_version: AdvertisementVersion,
    pub data_element: &'a DataElement,
}

impl fmt::Display for DataElementWrongVersionError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Data element [{}] is not valid for advertisement version {}",
            &self.data_element, &self.advertisement_version
        )
    }
}

/// Error for when an action is encoded under
/// an identity whose kind (plaintext/encrypted)
/// is not valid for the action kind
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionInvalidIdentityError<'a> {
    pub encoding: &'a Encoding,
    pub action: &'a Action,
    pub expected_kind: IdentityKind,
}

impl fmt::Display for ActionInvalidIdentityError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Action [{}] is invalid for encoding [{}], expected some {} identity",
            &self.action, &self.encoding, &self.expected_kind
        )
    }
}

/// Error for when a data element is associated
/// with an identity whose kind (plaintext/encrypted)
/// is not valid for the DE
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataElementInvalidIdentityError<'a> {
    pub encoding: &'a Encoding,
    pub data_element: &'a DataElement,
    pub expected_kind: IdentityKind,
}

impl fmt::Display for DataElementInvalidIdentityError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Data element [{}] is invalid for encoding [{}], expected some {} identity",
            &self.data_element, &self.encoding, &self.expected_kind
        )
    }
}

/// Error for when a specific salt is given for
/// the advertisement, but the size of the specified
/// byte-array doesn't match the amount of salt
/// required for the version
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrongAmountOfSaltError<'a> {
    pub advertisement_version: AdvertisementVersion,
    pub salt: &'a [u8],
}

impl fmt::Display for WrongAmountOfSaltError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let expected_size = self.advertisement_version.get_num_salt_bytes();
        write!(
            f,
            "Salt [{:x?}] does not have the expected size of {} bytes for advertisement version {}",
            &self.salt, expected_size, &self.advertisement_version
        )
    }
}

/// Error for when a data element has an associated
/// payload, but the size of the payload doesn't
/// match a specific size range
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrongDataElementPayloadSizeError<'a> {
    pub advertisement_version: AdvertisementVersion,
    pub data_element: &'a DataElement,
    pub expected_payload_size_range: RangeInclusive<usize>,
}

impl fmt::Display for WrongDataElementPayloadSizeError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let size_range_start = *self.expected_payload_size_range.start();
        let size_range_end = *self.expected_payload_size_range.end();
        if size_range_start == size_range_end {
            write!(f, "Data element [{}] doesn't have a payload with the expected size of {} bytes in version {}",
                   &self.data_element, size_range_start, self.advertisement_version)
        } else {
            write!(f, "Data element [{}] doesn't have a payload with an expected size between {} and {} bytes in version {}",
                   &self.data_element, size_range_start, size_range_end, self.advertisement_version)
        }
    }
}

/// Error for when transmission power is not within
/// the expected -100dBm to +20dBm range
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TxPowerOutOfRangeError {
    pub tx_power: i8,
}

impl fmt::Display for TxPowerOutOfRangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Specified Tx power of {}dBm falls outside of expected -100dBm->20dBm range",
            self.tx_power
        )
    }
}

/// Error for when device name is the wrong length.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceNameWrongLengthError;

impl fmt::Display for DeviceNameWrongLengthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Specified device info name falls outside of the allowed 5-9 byte range")
    }
}

/// Error for when a metadata key used for a non-public
/// advertisement is the incorrect size
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidIdentityTokenSizeError<'a> {
    pub identity_token: &'a [u8],
    pub advertisement_version: AdvertisementVersion,
}

impl fmt::Display for InvalidIdentityTokenSizeError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let expected_size = self.advertisement_version.get_num_identity_token_bytes();
        write!(f, "Metadata key [{:x?}] does not have the expected size of {} bytes for advertisement version {}",
               &self.identity_token, expected_size, self.advertisement_version)
    }
}

/// Error for when the total generated advertisement size
/// would exceed the limit on the number bytes for the
/// advertisement version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdvertisementTooBigError {
    pub advertisement_size_bytes: usize,
    pub advertisement_version: AdvertisementVersion,
}

impl fmt::Display for AdvertisementTooBigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let max_size = self.advertisement_version.get_max_total_advertisement_bytes();
        write!(f, "Generated advertisement has a size of {} bytes, which exceeds the limit of {} bytes in version {}",
               self.advertisement_size_bytes, max_size, self.advertisement_version)
    }
}

/// Error for when the Context Sync sequence
/// number data element is specified with
/// a context sync number which does not fit
/// within the low nibble of a byte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextSyncSeqNumOutOfRangeError {
    pub context_sync_seq_num: u8,
}

impl fmt::Display for ContextSyncSeqNumOutOfRangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "The specified Context Sync sequence number, {}, does not fit into the low nibble of a byte",
            self.context_sync_seq_num,
        )
    }
}

/// Error for when a DE type code for
/// a generic DE is 0xFFFFFFFF, the
/// forbidden DE type-code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForbiddenDETypeCodeError;

impl fmt::Display for ForbiddenDETypeCodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Forbidden DE type code (0xFFFFFFFF) encountered.",)
    }
}

/// An exhaustive listing of the possible error types which
/// may be returned by the checker
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckerError<'a> {
    InvalidIdentityTokenSize(InvalidIdentityTokenSizeError<'a>),
    WrongAmountOfSalt(WrongAmountOfSaltError<'a>),
    DataElementWrongVersion(DataElementWrongVersionError<'a>),
    ActionWrongVersion(ActionWrongVersionError<'a>),
    DataElementInvalidIdentity(DataElementInvalidIdentityError<'a>),
    ActionInvalidIdentity(ActionInvalidIdentityError<'a>),
    WrongDataElementPayloadSize(WrongDataElementPayloadSizeError<'a>),
    TxPowerOutOfRange(TxPowerOutOfRangeError),
    AdvertisementTooBig(AdvertisementTooBigError),
    ContextSyncSeqNumOutOfRange(ContextSyncSeqNumOutOfRangeError),
    ForbiddenDETypeCode(ForbiddenDETypeCodeError),
    DeviceNameWrongLength(DeviceNameWrongLengthError),
}

impl fmt::Display for CheckerError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self {
            CheckerError::DataElementWrongVersion(x) => x.fmt(f),
            CheckerError::ActionWrongVersion(x) => x.fmt(f),
            CheckerError::DataElementInvalidIdentity(x) => x.fmt(f),
            CheckerError::ActionInvalidIdentity(x) => x.fmt(f),
            CheckerError::WrongAmountOfSalt(x) => x.fmt(f),
            CheckerError::WrongDataElementPayloadSize(x) => x.fmt(f),
            CheckerError::TxPowerOutOfRange(x) => x.fmt(f),
            CheckerError::InvalidIdentityTokenSize(x) => x.fmt(f),
            CheckerError::AdvertisementTooBig(x) => x.fmt(f),
            CheckerError::ContextSyncSeqNumOutOfRange(x) => x.fmt(f),
            CheckerError::ForbiddenDETypeCode(x) => x.fmt(f),
            CheckerError::DeviceNameWrongLength(x) => x.fmt(f),
        }
    }
}

impl<'a> From<ActionWrongVersionError<'a>> for CheckerError<'a> {
    fn from(x: ActionWrongVersionError<'a>) -> CheckerError<'a> {
        CheckerError::ActionWrongVersion(x)
    }
}

impl<'a> From<DataElementWrongVersionError<'a>> for CheckerError<'a> {
    fn from(x: DataElementWrongVersionError<'a>) -> CheckerError<'a> {
        CheckerError::DataElementWrongVersion(x)
    }
}

impl<'a> From<ActionInvalidIdentityError<'a>> for CheckerError<'a> {
    fn from(x: ActionInvalidIdentityError<'a>) -> CheckerError<'a> {
        CheckerError::ActionInvalidIdentity(x)
    }
}

impl<'a> From<DataElementInvalidIdentityError<'a>> for CheckerError<'a> {
    fn from(x: DataElementInvalidIdentityError<'a>) -> CheckerError<'a> {
        CheckerError::DataElementInvalidIdentity(x)
    }
}

impl<'a> From<WrongAmountOfSaltError<'a>> for CheckerError<'a> {
    fn from(x: WrongAmountOfSaltError<'a>) -> CheckerError<'a> {
        CheckerError::WrongAmountOfSalt(x)
    }
}

impl<'a> From<WrongDataElementPayloadSizeError<'a>> for CheckerError<'a> {
    fn from(x: WrongDataElementPayloadSizeError<'a>) -> CheckerError<'a> {
        CheckerError::WrongDataElementPayloadSize(x)
    }
}

impl<'a> From<TxPowerOutOfRangeError> for CheckerError<'a> {
    fn from(x: TxPowerOutOfRangeError) -> CheckerError<'a> {
        CheckerError::TxPowerOutOfRange(x)
    }
}

impl<'a> From<DeviceNameWrongLengthError> for CheckerError<'a> {
    fn from(x: DeviceNameWrongLengthError) -> CheckerError<'a> {
        CheckerError::DeviceNameWrongLength(x)
    }
}

impl<'a> From<InvalidIdentityTokenSizeError<'a>> for CheckerError<'a> {
    fn from(x: InvalidIdentityTokenSizeError<'a>) -> CheckerError<'a> {
        CheckerError::InvalidIdentityTokenSize(x)
    }
}

impl<'a> From<AdvertisementTooBigError> for CheckerError<'a> {
    fn from(x: AdvertisementTooBigError) -> CheckerError<'a> {
        CheckerError::AdvertisementTooBig(x)
    }
}

impl<'a> From<ContextSyncSeqNumOutOfRangeError> for CheckerError<'a> {
    fn from(x: ContextSyncSeqNumOutOfRangeError) -> CheckerError<'a> {
        CheckerError::ContextSyncSeqNumOutOfRange(x)
    }
}

impl<'a> From<ForbiddenDETypeCodeError> for CheckerError<'a> {
    fn from(x: ForbiddenDETypeCodeError) -> CheckerError<'a> {
        CheckerError::ForbiddenDETypeCode(x)
    }
}
