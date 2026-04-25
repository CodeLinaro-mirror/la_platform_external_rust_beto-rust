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

//! Context kept about a surrounding advertisement while inspecting
//! individual parts of an advertisement

use crate::parser::*;
use np_adv::extended;
use np_adv::legacy;
use std::fmt;

/// The specified version for a NP advertisement
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum AdvertisementVersion {
    V0,
    V1,
}

impl fmt::Display for AdvertisementVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self {
            AdvertisementVersion::V0 => write!(f, "V0"),
            AdvertisementVersion::V1 => write!(f, "V1"),
        }
    }
}

impl AdvertisementVersion {
    /// Gets the maximum number of bytes allowable for an
    /// advertisement in the given version.
    pub fn get_max_total_advertisement_bytes(&self) -> usize {
        match &self {
            AdvertisementVersion::V0 => legacy::BLE_4_ADV_SVC_MAX_CONTENT_LEN,
            AdvertisementVersion::V1 => extended::BLE_5_ADV_SVC_MAX_CONTENT_LEN,
        }
    }
    /// Gets the expected number of bytes to be used
    /// for salt in the given version.
    pub fn get_num_salt_bytes(&self) -> usize {
        match &self {
            AdvertisementVersion::V0 => 2,
            // TODO this can be 2 or 16 now
            AdvertisementVersion::V1 => 16,
        }
    }
    /// Gets the number of identity token bytes to be
    /// used in the given version to specify credentials.
    pub fn get_num_identity_token_bytes(&self) -> usize {
        match &self {
            AdvertisementVersion::V0 => 14,
            AdvertisementVersion::V1 => 16,
        }
    }
}

/// Small and fast structure for checking whether/not a version is supported
#[allow(dead_code)]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SupportedVersions {
    All,
    V0Only,
    V1Only,
}

impl SupportedVersions {
    fn supports_v0(&self) -> bool {
        match &self {
            SupportedVersions::All | SupportedVersions::V0Only => true,
            SupportedVersions::V1Only => false,
        }
    }
    fn supports_v1(&self) -> bool {
        match &self {
            SupportedVersions::All | SupportedVersions::V1Only => true,
            SupportedVersions::V0Only => false,
        }
    }
    /// Returns true iff the given version is in the "supported" set
    pub fn contains(&self, version: AdvertisementVersion) -> bool {
        match version {
            AdvertisementVersion::V0 => self.supports_v0(),
            AdvertisementVersion::V1 => self.supports_v1(),
        }
    }
}

/// Indicator for whether/not a given identity
/// requires an encrypted or plaintext payload
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum IdentityKind {
    Encrypted,
    Plaintext,
}

impl IdentityKind {
    pub fn to_packet_flavor(&self) -> legacy::PacketFlavorEnum {
        match self {
            IdentityKind::Encrypted => legacy::PacketFlavorEnum::Ciphertext,
            IdentityKind::Plaintext => legacy::PacketFlavorEnum::Plaintext,
        }
    }
}

impl fmt::Display for IdentityKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self {
            IdentityKind::Encrypted => write!(f, "encrypted"),
            IdentityKind::Plaintext => write!(f, "plaintext"),
        }
    }
}

impl From<&Encoding> for IdentityKind {
    fn from(encoding: &Encoding) -> IdentityKind {
        match encoding {
            Encoding::Unencrypted => IdentityKind::Plaintext,
            Encoding::Encrypted(_, _) => IdentityKind::Encrypted,
        }
    }
}

/// Small and fast structure for checking whether a given
/// identity kind is supported in some context
pub enum SupportedIdentities {
    All,
    Encrypted,
    Plaintext,
}

impl SupportedIdentities {
    fn supports_encrypted(&self) -> bool {
        match &self {
            SupportedIdentities::All | SupportedIdentities::Encrypted => true,
            SupportedIdentities::Plaintext => false,
        }
    }
    fn supports_plaintext(&self) -> bool {
        match &self {
            SupportedIdentities::All | SupportedIdentities::Plaintext => true,
            SupportedIdentities::Encrypted => false,
        }
    }
    /// Returns true iff the passed identity kind is in this collection
    /// of supported identities.
    pub fn contains(&self, identity_kind: IdentityKind) -> bool {
        match identity_kind {
            IdentityKind::Encrypted => self.supports_encrypted(),
            IdentityKind::Plaintext => self.supports_plaintext(),
        }
    }
    /// If this set of identity kinds only contains one kind of identity,
    /// return it, otherwise return None.
    pub fn get_single_supported_identity(&self) -> Option<IdentityKind> {
        match &self {
            SupportedIdentities::All => None,
            SupportedIdentities::Encrypted => Some(IdentityKind::Encrypted),
            SupportedIdentities::Plaintext => Some(IdentityKind::Plaintext),
        }
    }
}

/// Indicator for the kind of data element being dealt with
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum DataElementKind {
    TxPower,
    FastPairModelId,
    FinderEphemeralId,
    FastPairAccountKey,
    ConnectionStatus,
    ConnectivityInfo,
    BatteryData,
    ContextSyncSeqNum,
    Generic,
    Actions,
    Psm,
    DeviceInfo,
}

impl DataElementKind {
    /// Gets the advertisement identity types which may be used with this kind of data element
    pub fn get_supported_identities(&self) -> SupportedIdentities {
        match &self {
            DataElementKind::TxPower => SupportedIdentities::All,
            DataElementKind::FastPairModelId => SupportedIdentities::All,
            DataElementKind::FinderEphemeralId => SupportedIdentities::Plaintext,
            DataElementKind::FastPairAccountKey => SupportedIdentities::Plaintext,
            DataElementKind::ConnectionStatus => SupportedIdentities::Encrypted,
            DataElementKind::ConnectivityInfo => SupportedIdentities::Encrypted,
            DataElementKind::BatteryData => SupportedIdentities::Encrypted,
            DataElementKind::ContextSyncSeqNum => SupportedIdentities::Encrypted,
            DataElementKind::Generic => SupportedIdentities::All,
            DataElementKind::Actions => SupportedIdentities::All,
            DataElementKind::Psm => SupportedIdentities::Plaintext,
            DataElementKind::DeviceInfo => SupportedIdentities::Plaintext,
        }
    }
    /// Gets the advertisement versions which may contain this kind of data element
    pub fn get_supported_versions(&self) -> SupportedVersions {
        match &self {
            DataElementKind::TxPower => SupportedVersions::All,
            DataElementKind::FastPairModelId => SupportedVersions::All,
            DataElementKind::FinderEphemeralId => SupportedVersions::All,
            DataElementKind::FastPairAccountKey => SupportedVersions::All,
            DataElementKind::ConnectionStatus => SupportedVersions::All,
            DataElementKind::ConnectivityInfo => SupportedVersions::V1Only,
            DataElementKind::BatteryData => SupportedVersions::All,
            DataElementKind::ContextSyncSeqNum => SupportedVersions::V1Only,
            DataElementKind::Generic => SupportedVersions::V1Only,
            DataElementKind::Actions => SupportedVersions::All,
            DataElementKind::Psm => SupportedVersions::V0Only,
            DataElementKind::DeviceInfo => SupportedVersions::All,
        }
    }
}

impl From<&DataElement> for DataElementKind {
    fn from(data_element: &DataElement) -> DataElementKind {
        match data_element {
            DataElement::TxPower(_) => DataElementKind::TxPower,
            DataElement::ConnectivityInfo(_) => DataElementKind::ConnectivityInfo,
            DataElement::ContextSyncSeqNum(_) => DataElementKind::ContextSyncSeqNum,
            DataElement::Generic(_) => DataElementKind::Generic,
            DataElement::Actions(_) => DataElementKind::Actions,
            DataElement::Psm(_) => DataElementKind::Psm,
            DataElement::DeviceInfo(_) => DataElementKind::DeviceInfo,
        }
    }
}

impl Action {
    pub fn get_supported_identities(&self) -> SupportedIdentities {
        match self {
            Action::CrossDevSdk => SupportedIdentities::All,
            Action::CallTransfer => SupportedIdentities::Encrypted,
            Action::ActiveUnlock => SupportedIdentities::Encrypted,
            Action::NearbyShare => SupportedIdentities::All,
            Action::InstantTether => SupportedIdentities::Encrypted,
            Action::PhoneHub => SupportedIdentities::Encrypted,
            Action::TapToTransfer => SupportedIdentities::Plaintext,
            Action::Generic(_) => SupportedIdentities::All,
        }
    }
    pub fn get_supported_versions(&self) -> SupportedVersions {
        match self {
            Action::CrossDevSdk => SupportedVersions::All,
            Action::CallTransfer => SupportedVersions::All,
            Action::ActiveUnlock => SupportedVersions::All,
            Action::NearbyShare => SupportedVersions::All,
            Action::InstantTether => SupportedVersions::All,
            Action::PhoneHub => SupportedVersions::All,
            Action::TapToTransfer => SupportedVersions::V1Only,
            Action::Generic(_) => SupportedVersions::V1Only,
        }
    }
}

/// The context for a given section (in v1) or the entire
/// advertisement (in v0)
#[derive(Clone, Copy)]
pub struct SectionContext<'a> {
    pub advertisement_version: AdvertisementVersion,
    pub encoding: &'a Encoding,
}
