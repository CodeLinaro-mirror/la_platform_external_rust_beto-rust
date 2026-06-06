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

//! Serialization and deserialization to/from YAML for our high-level
//! NP advertisement format.
//!
//! See [`Advertisement`] for format details and usage information.

#![deny(missing_docs)]

use np_adv::{
    credential::matched::{HasIdentityMatch, MatchedCredential},
    extended::{
        data_elements::{ActionsDataElement, ContextSyncSeqNumDataElement, TxPowerDataElement},
        de_type::HasDEType,
        deserialize::{
            data_element::DataElementParseError, Section as _, V1DeserializedSection,
            VerificationMode as V1VerificationMode,
        },
    },
    legacy::{
        self,
        data_elements::{actions::ActionType as V0ActionType, DataElementDeserializeError},
        deserialize::DeserializedDataElement as V0DeserializedDataElement,
        PacketFlavor,
    },
};
use serde::{Deserialize, Serialize};
use strum_macros::FromRepr;
use thiserror::Error;

use crate::serialization::v1_byte_to_action;

/// High-level representation of a NP advertisement (v0/v1)
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub enum Advertisement {
    /// A legacy advertisement, which is limited enough to fit in a
    /// BT < 5.0 advertisement payload. The advertisement payload
    /// may use at most one identity with associated data elements.
    ///
    /// # Examples
    /// Salted V0 Advertisement YAML:
    /// ```yaml
    /// - !V0
    ///   salt: ...
    ///   encoding: ...
    ///   data_elements:
    ///     - ...
    ///     - ...
    ///     ...
    /// ```
    /// Unsalted V0 Advertisement YAML:
    /// ```yaml
    /// - !V0
    ///   encoding: ...
    ///   data_elements:
    ///     - ...
    ///     - ...
    ///     ...
    /// ```
    V0 {
        /// Two-byte cryptographic salt to use with this advertisement,
        /// required for when an encrypted identity is used with the advertisement,
        /// but may be omitted for unencrypted identities.
        salt: Option<Salt>,
        /// The identity to employ for all data elements in this advertisement.
        encoding: Encoding,
        /// The data elements which form the payload of this advertisement.
        data_elements: Vec<DataElement>,
    },
    /// An extended advertisement composed of one or more extended
    /// advertisement sections, each of which may have their own
    /// identity and data elements.
    ///
    /// # Examples
    /// V1 Advertisement YAML:
    /// ```yaml
    /// - !V1
    ///   sections:
    ///     - ...
    ///     - ...
    /// ```
    V1 {
        /// The list of sections in this v1 advertisement.
        sections: Vec<Section>,
    },
}

impl Advertisement {
    /// Checks whether or not two YAML advertisement specifications
    /// _could_ serialize to the same advertisement, assuming that
    /// nothing is known about the stored credentials on the host.
    pub fn possibly_equivalent_if_credentials_unknown(&self, other: &Self) -> bool {
        match (&self, &other) {
            (
                Advertisement::V0 {
                    salt: my_salt,
                    encoding: my_encoding,
                    data_elements: my_data_elements,
                },
                Advertisement::V0 {
                    salt: other_salt,
                    encoding: other_encoding,
                    data_elements: other_data_elements,
                },
            ) => {
                possibly_equivalent_optional_salts(my_salt, other_salt)
                    && my_encoding.possibly_equivalent(other_encoding)
                    && my_data_elements == other_data_elements
            }
            (
                Advertisement::V1 { sections: my_sections },
                Advertisement::V1 { sections: other_sections },
            ) => {
                my_sections.len() == other_sections.len()
                    && my_sections.iter().zip(other_sections.iter()).all(
                        |(my_section, other_section)| {
                            my_section.possibly_equivalent_if_credentials_unknown(other_section)
                        },
                    )
            }
            _ => false,
        }
    }
}

/// Information about the salt used for an advertisement
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub enum Salt {
    /// A randomly-generated cryptographic salt.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !Random
    /// ```
    Random,
    /// A specific salt byte-array. This subverts the implementation requirement that
    /// salts don't get re-used, but it can potentially be useful for validating
    /// that a particular (known) advertisement payload is generated from some
    /// particular YAML file.
    ///
    /// For a v0 advertisement, exactly two bytes must be specified, and for a v1
    /// advertisement, exactly 16 bytes of salt must be specified.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !Specific [0x01, 0x02]
    /// ```
    Specific(Vec<u8>),
}

impl Salt {
    fn possibly_equivalent(&self, other: &Self) -> bool {
        match (&self, &other) {
            (Self::Random, _) => true,
            (Self::Specific(_), Self::Random) => true,
            (Self::Specific(x), Self::Specific(y)) => x == y,
        }
    }
}

fn possibly_equivalent_optional_salts(salt_one: &Option<Salt>, salt_two: &Option<Salt>) -> bool {
    match (salt_one.as_ref(), salt_two.as_ref()) {
        (None, None) => true,
        (Some(x), Some(y)) => x.possibly_equivalent(y),
        _ => false,
    }
}

/// Error converting to YAML.
#[allow(missing_docs)]
#[derive(Debug, PartialEq, Eq, Error)]
pub enum ConversionToYamlError {
    #[error("No matching credential when trying to convert a deserialized advertisement to YAML.")]
    NoMatchingCredential,
    #[error("{0:?}")]
    V0ParseFailed(DataElementDeserializeError),
    #[error("{0:?}")]
    V1ParseFailed(DataElementParseError),
}

impl<M: MatchedCredential> TryFrom<&np_adv::DeserializedAdvertisement<'_, M>> for Advertisement {
    type Error = ConversionToYamlError;

    fn try_from(adv: &np_adv::DeserializedAdvertisement<M>) -> Result<Self, ConversionToYamlError> {
        let advertisement = match adv {
            np_adv::DeserializedAdvertisement::V0(legacy::V0AdvertisementContents::Plaintext(
                plaintext_adv,
            )) => Advertisement::V0 {
                salt: None,
                encoding: Encoding::Unencrypted,
                data_elements: DataElement::map_to_vec(plaintext_adv.data_elements())
                    .map_err(ConversionToYamlError::V0ParseFailed)?,
            },
            np_adv::DeserializedAdvertisement::V0(legacy::V0AdvertisementContents::Decrypted(
                decrypted_adv,
            )) => Advertisement::V0 {
                salt: Some(Salt::Specific(decrypted_adv.contents().salt().bytes().to_vec())),
                encoding: Encoding::Encrypted(
                    Encryption::Ldt,
                    UserCredential::IdentityToken(
                        decrypted_adv.contents().identity_token().bytes().to_vec(),
                    ),
                ),
                data_elements: DataElement::map_to_vec(decrypted_adv.contents().data_elements())
                    .map_err(ConversionToYamlError::V0ParseFailed)?,
            },
            np_adv::DeserializedAdvertisement::V0(
                legacy::V0AdvertisementContents::NoMatchingCredentials,
            ) => {
                return Err(ConversionToYamlError::NoMatchingCredential);
            }
            np_adv::DeserializedAdvertisement::V1(v1_adv) => Advertisement::V1 {
                sections: v1_adv
                    .sections()
                    .map(Section::try_from)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(ConversionToYamlError::V1ParseFailed)?,
            },
        };
        Ok(advertisement)
    }
}

/// High-level representation of a data element included
/// in an advertisement (v0) or advertisement section (v1)
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub enum DataElement {
    /// The transmission power of the advertising device, between
    /// -20dBm and +100dBm.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !TxPower 20
    /// ```
    TxPower(i8),
    /// The PSM value of L2CAP.
    Psm(u16),
    /// Information about how the scanning device may connect to the advertising
    /// device for follow-up communications. See [`ConnectivityInfoDE`].
    ConnectivityInfo(ConnectivityInfoDE),
    /// The current sequence number for the Context Sync protocol, which can
    /// have a numerical value in the range 0-15.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !ContextSyncSeqNum 2
    /// ```
    ContextSyncSeqNum(u8),
    /// A generic data element with a custom type code and payload.
    /// See [`GenericDE`].
    Generic(GenericDE),
    /// A list of actions that the broadcaster intends to support, each of which
    /// is represented as an [`Action`].
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// ...
    ///     !Actions
    ///        - !ActiveUnlock
    ///        - !NearbyShare
    /// ...
    /// ```
    Actions(Vec<Action>),
    /// Device information including the device type, the device name, and an
    /// `is_name_truncated` bit indicating whether the device name is truncated.
    DeviceInfo(DeviceInfoDE),
}

impl DataElement {
    /// Maps a given iteractor of deserialized data elements to [`DataElement`] and returns the
    /// resulting vec.
    pub fn map_to_vec<'a, F>(
        mut iter: impl Iterator<
            Item = Result<V0DeserializedDataElement<F>, DataElementDeserializeError>,
        >,
    ) -> Result<Vec<Self>, DataElementDeserializeError>
    where
        F: PacketFlavor + 'a,
    {
        iter.try_fold(Vec::<Self>::new(), |mut list, de_result| {
            let de = de_result?;
            list.push((&de).into());
            Ok(list)
        })
    }
}

impl<F: PacketFlavor> From<&V0DeserializedDataElement<F>> for DataElement {
    fn from(de: &V0DeserializedDataElement<F>) -> Self {
        match de {
            V0DeserializedDataElement::Actions(actions) => {
                let actions = actions
                    .action
                    .actions()
                    .map(|action_type| match action_type {
                        V0ActionType(1) => Action::CrossDevSdk,
                        V0ActionType(4) => Action::CallTransfer,
                        V0ActionType(8) => Action::ActiveUnlock,
                        V0ActionType(9) => Action::NearbyShare,
                        V0ActionType(10) => Action::InstantTether,
                        V0ActionType(11) => Action::PhoneHub,
                        V0ActionType(n) => Action::Generic(n),
                    })
                    .collect();
                DataElement::Actions(actions)
            }
            V0DeserializedDataElement::TxPower(tx_power) => {
                DataElement::TxPower(tx_power.tx_power_value())
            }
            V0DeserializedDataElement::Psm(psm) => DataElement::Psm(psm.value),
            V0DeserializedDataElement::DeviceInfo(device_info_de) => {
                let device_type =
                    DeviceType::from_repr(device_info_de.device_info.device_type() as u8)
                        .expect("device type should map successfully.");
                let device_name = device_info_de.device_info.device_name();
                DataElement::DeviceInfo(DeviceInfoDE {
                    device_type,
                    is_name_truncated: device_info_de.device_info.name_truncated(),
                    device_name: device_name.to_vec(),
                })
            }
        }
    }
}

impl<'a> From<&'a np_adv::extended::deserialize::data_element::DataElement<'a>> for DataElement {
    fn from(de: &'a np_adv::extended::deserialize::data_element::DataElement<'a>) -> Self {
        match de.de_type() {
            TxPowerDataElement::DE_TYPE => {
                DataElement::TxPower(i8::from_le_bytes(de.contents().try_into().unwrap()))
            }
            ActionsDataElement::DE_TYPE => {
                let actions = de.contents().iter().map(|byte| v1_byte_to_action(*byte)).collect();
                DataElement::Actions(actions)
            }
            ContextSyncSeqNumDataElement::DE_TYPE => {
                DataElement::ContextSyncSeqNum(u8::from_le_bytes(de.contents().try_into().unwrap()))
            }
            _ => DataElement::Generic(GenericDE {
                de_type: de.de_type().as_u32(),
                payload: de.contents().to_vec(),
            }),
        }
    }
}

/// The "Device Info" data element
///
/// # Examples
/// Sample YAML:
/// ```yaml
/// !DeviceInfo
///    device_type: DeviceType::Phone
///    is_name_truncated: false
///    device_name: [0xA2, 0xC1, 0x0B, 0x93, 0x26, 0x12]
/// ```
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfoDE {
    /// Device type.
    pub device_type: DeviceType,
    /// Is device name truncated.
    pub is_name_truncated: bool,
    /// Device name.
    pub device_name: Vec<u8>,
}

/// A description of what kind of device is broadcasting.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, FromRepr, Serialize, Deserialize)]
#[non_exhaustive]
pub enum DeviceType {
    /// The type of device doing the broadcasting is completely unknown.
    Unknown = 0,
    /// The broadcasting device is a mobile phone.
    Phone = 1,
    /// The broadcasting device is a tablet.
    Tablet = 2,
    /// The broadcasting device is a (non-TV) display.
    Display = 3,
    /// The broadcasting device is a (non-CrOS) laptop.
    Laptop = 4,
    /// The broadcasting device is a TV.
    TV = 5,
    /// The broadcasting device is a watch.
    Watch = 6,
    /// The broadcasting device is a Chromebook.
    ChromeOS = 7,
    /// The broadcasting device is some kind of foldable.
    Foldable = 8,
    /// The broadcasting device is a car.
    Automotive = 9,
    /// The broadscasting device is a speaker.
    Speaker = 10,
}

/// The "Connectivity Info" data element
///
/// # Examples
/// Sample YAML:
/// ```yaml
/// !ConnectivityInfo
///    ble_info: !BleConnectivityInfo
///       mac_address: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]
///       gatt_service_identifier: [0xFE, 0xEE, 0xD0]
///       psm: [0xAB, 0xE0],
///       device_token: [0xBE, 0xEF]
///    wifi_lan_info: !WifiLanConnectivityInfo
///       ip: [192, 168, 1, 100]
///       port: 3724,
///       bssid: [0xA2, 0xC1, 0x0B, 0x93, 0x26, 0x12],
/// ```
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct ConnectivityInfoDE {
    /// Bluetooth Low Energy (BLE) connectivity information.
    pub ble_info: Option<BleConnectivityInfo>,
    /// Wifi-LAN connectivity information.
    pub wifi_lan_info: Option<WifiLanConnectivityInfo>,
}

/// Bluetooth Low Energy (BLE) connectivity info.
///
/// # Examples
/// Sample YAML:
/// ```yaml
/// !BleConnectivityInfo
///    mac_address: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]
///    gatt_service_identifier: [0xFE, 0xEE, 0xD0]
///    psm: [0xAB, 0xE0],
///    device_token: [0xBE, 0xEF]
/// ```
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct BleConnectivityInfo {
    /// Optional six-byte MAC address.
    pub mac_address: Option<[u8; 6]>,
    /// Optional GATT service identifier.
    /// If populated, this could be a UUID + instance ID (17 bytes),
    /// an attribute handle + instance ID (3 bytes),
    /// or just a UUID (16 bytes) or attribute handle (2 bytes).
    pub gatt_service_identifier: Option<Vec<u8>>,
    /// Optional PSM (L2CAP) port to connect on.
    pub psm: Option<[u8; 2]>,
    /// Optional physical identifier ("device token") for the device.
    pub device_token: Option<[u8; 2]>,
}

/// Wi-fi LAN connectivity info.
///
/// # Examples
/// Sample YAML:
/// ```yaml
/// !WifiLanConnectivityInfo
///    ip: [192, 168, 1, 100]
///    port: 3724,
///    bssid: [0xA2, 0xC1, 0x0B, 0x93, 0x26, 0x12],
/// ```
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct WifiLanConnectivityInfo {
    /// Optional Ipv4 (4 bytes) or IPv6 (16 bytes) address
    /// for the device to connect to.
    pub ip: Option<Vec<u8>>,
    /// Optional port number of the device to connect to.
    pub port: Option<u16>,
    /// Optional BSSID of the device to connect to.
    pub bssid: Option<[u8; 6]>,
}

/// High-level representation of an action
/// as part of an advertisement's action fields
/// (for both v0 and v1)
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub enum Action {
    /// Denotes that the Cross Device SDK is supported by the advertiser.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !CrossDevSdk
    /// ```
    CrossDevSdk,
    /// Denotes that Call Transfer is supported by the advertiser.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !CallTransfer
    /// ```
    CallTransfer,
    /// Denotes that Active Unlock is supported by the advertiser.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !ActiveUnlock
    /// ```
    ActiveUnlock,
    /// Denotes that Nearby Share is supported by the advertiser.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !NearbyShare
    /// ```
    NearbyShare,
    /// Denotes that Instant Tether is supported by the advertiser.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !InstantTether
    /// ```
    InstantTether,
    /// Denotes that PhoneHub is supported by the advertiser.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !PhoneHub
    /// ```
    PhoneHub,
    /// Denotes that Tap-to-Transfer (Tap-to-Cast) is supported by the advertiser.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !TapToTransfer
    /// ```
    TapToTransfer,
    /// A generic action with the given byte value in a v1 advertisement.
    ///
    /// Sample V1 (byte value) YAML:
    /// ```yaml
    /// !Generic 250
    /// ```
    Generic(u8),
}

/// A "generic" data element with the given type header
/// and payload.
///
/// # Examples
/// Sample YAML:
/// ```yaml
/// !Generic
///   de_type: 100
///   payload: [0x01, 0x02, 0x03, 0x04]
/// ```
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct GenericDE {
    /// The type header for this generic DE.
    pub de_type: u32,
    /// Payload bytes for this generic DE.
    pub payload: Vec<u8>,
}

/// A v1 advertisement section, which has its own associated
/// [`Encoding`] and corresponding payload comprised of [`DataElement`]s.
///
/// # Examples
/// Sample YAML:
/// ```yaml
/// !V1
///   sections:
///     - encoding: !Unencrypted
///       data_elements:
///         ...
///     - encoding: !Encrypted [Mic, Host]
///       salt: !Random
///       data_elements:
///         ...
/// ```
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Section {
    // TODO support short and extended salts in unencrypted and mic sections
    /// The salt to use for an encrypted section (if applicable)
    pub salt: Option<Salt>,
    /// The identity to use for the section.
    pub encoding: Encoding,
    /// The data elements included as this section's payload.
    pub data_elements: Vec<DataElement>,
}

impl Section {
    /// Checks whether or not two YAML V1 sections
    /// _could_ serialize to the same bytes, assuming that
    /// nothing is known about the stored credentials on the host.
    pub fn possibly_equivalent_if_credentials_unknown(&self, other: &Self) -> bool {
        possibly_equivalent_optional_salts(&self.salt, &other.salt)
            && self.encoding.possibly_equivalent(&other.encoding)
            && self.data_elements == other.data_elements
    }
}

impl<M: MatchedCredential> TryFrom<&V1DeserializedSection<'_, M>> for Section {
    type Error = DataElementParseError;

    fn try_from(section: &V1DeserializedSection<M>) -> Result<Self, Self::Error> {
        Ok(match section {
            V1DeserializedSection::Plaintext(plaintext_section) => Section {
                salt: None,
                encoding: Encoding::Unencrypted,
                data_elements: plaintext_section
                    .iter_data_elements()
                    .map(|result| result.map(|de| DataElement::from(&de)))
                    .collect::<Result<Vec<_>, _>>()?,
            },
            V1DeserializedSection::Decrypted(decrypted_section) => Section {
                salt: Some(Salt::Specific(decrypted_section.contents().salt().as_slice().to_vec())),
                encoding: {
                    Encoding::Encrypted(
                        match decrypted_section.contents().verification_mode() {
                            V1VerificationMode::Mic => Encryption::Mic,
                        },
                        UserCredential::IdentityToken(
                            decrypted_section.contents().identity_token().bytes().to_vec(),
                        ),
                    )
                },
                data_elements: decrypted_section
                    .contents()
                    .iter_data_elements()
                    .map(|result| result.map(|de| DataElement::from(&de)))
                    .collect::<Result<Vec<_>, _>>()?,
            },
        })
    }
}

/// The encoding of a broadcast (v0) or
/// of a section (v1)
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub enum Encoding {
    /// Unencrypted format, for contents which are meant to be readable
    /// by anyone within range.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !Unencrypted
    /// ```
    Unencrypted,
    /// Encrypted format, for contents meant to only be readable
    /// by recipients who have access to the same key material as the broadcaster.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !Encrypted [Ldt, Host]
    /// ```
    Encrypted(Encryption, UserCredential),
}

impl Encoding {
    /// If there is an associated [`UserCredential`] specified with
    /// this identity, return it, otherwise None.
    pub fn get_user_credential(&self) -> Option<&UserCredential> {
        match &self {
            Encoding::Unencrypted => Option::None,
            Encoding::Encrypted(_, x) => Option::Some(x),
        }
    }
    fn possibly_equivalent(&self, other: &Self) -> bool {
        match (&self, &other) {
            (Self::Unencrypted, Self::Unencrypted) => true,
            (Self::Encrypted(my_encryption, _), Self::Encrypted(other_encryption, _)) => {
                my_encryption == other_encryption
            }
            _ => false,
        }
    }
}

/// Filter on broadcast credentials.
#[derive(PartialEq, Eq, Hash, Debug, Clone, Serialize, Deserialize)]
pub enum UserCredential {
    /// Wildcard credential which is the current local credential of the currently-advertising host,
    /// if only one exists. Otherwise, this will always pick the most recently-added credential.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// Host
    /// ```
    Host,
    /// A user credential associated with the given identity token (produced from the credential
    /// store).
    // TODO: Ensure that the format of this in YAML is consistent with its plaintext
    // np_creds_interchange format printing - will require base64 encoding, and "Vec<u8>" is
    // likely inappropriate.
    // TODO: Once stabilized, docs should get an example.
    IdentityToken(Vec<u8>),
    /// Credential filter on descriptive names as included as part of the vendor information
    /// corresponding to a credential in a credentials-interchange-format file.
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// !Name "MyCredential"
    /// ```
    Name(String),
}

/// Information about the encryption+verification used
/// in association with a given identity
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub enum Encryption {
    /// Indicates LDT-based encryption and verification (V0).
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// Ldt
    /// ```
    Ldt,
    /// Indicates MIC-based encryption and verification (V1).
    ///
    /// # Examples
    /// Sample YAML:
    /// ```yaml
    /// Mic
    /// ```
    Mic,
}
