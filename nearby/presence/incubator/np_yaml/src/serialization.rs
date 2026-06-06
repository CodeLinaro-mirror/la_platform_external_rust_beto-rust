// Copyright 2023 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::boxes::*;
use crate::checker::*;
use crate::context::{AdvertisementVersion, IdentityKind};
use crate::credential_resolution;
use crate::extended_boxes;
use crate::legacy_boxes;
use crate::legacy_boxes::ToBoxedActionElement;
use crate::parser::*;
use anyhow::anyhow;
use core::fmt::Debug;
use crypto_provider::CryptoProvider;
use ldt_np_adv::V0Salt;
use np_adv::extended::{data_elements as extended_data_elements, serialize::AdvBuilder};
use np_adv::legacy::data_elements::psm::PsmDataElement;
use np_adv::shared_data::{DeviceType, *};
use rand::Rng;
use thiserror::Error;

/// Representation of a serialized (V0 or V1) advertisement.
#[derive(Debug)]
pub struct SerializedAdvertisement {
    version: AdvertisementVersion,
    payload: Vec<u8>,
}

impl SerializedAdvertisement {
    /// Manually constructs a serialized (V0 or V1) NP advertisement
    pub fn new(version: AdvertisementVersion, payload: Vec<u8>) -> Self {
        Self { version, payload }
    }
    /// Returns true if this serialized advertisement is a BLE >=5.0
    /// ("extended") advertisement.
    pub fn is_extended(&self) -> bool {
        self.version == AdvertisementVersion::V1
    }
    /// Gets a read-only copy of the service data payload of this serialized advertisement
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
    /// Consumes this serialized advertisement and yields the service data payload
    pub fn into_payload(self) -> Vec<u8> {
        self.payload
    }
}

pub fn serialize_advertisement<C: CryptoProvider>(
    checked_advertisement: CheckedAdvertisement,
    broadcast_creds: impl Iterator<Item = BroadcastCredential>,
) -> anyhow::Result<SerializedAdvertisement> {
    match Advertisement::from(checked_advertisement) {
        Advertisement::V0 { salt, encoding, data_elements } => {
            let payload =
                serialize_v0_advertisement::<C>(salt, encoding, data_elements, broadcast_creds)?;
            Ok(SerializedAdvertisement { version: AdvertisementVersion::V0, payload })
        }
        Advertisement::V1 { sections } => {
            let payload = serialize_v1_advertisement::<C>(sections, broadcast_creds)?;
            Ok(SerializedAdvertisement { version: AdvertisementVersion::V1, payload })
        }
    }
}

fn build_ldt_identity_generator(
    salt: V0Salt,
    user_credential: UserCredential,
    broadcast_creds: impl Iterator<Item = BroadcastCredential>,
) -> Result<legacy_boxes::LdtIdentityGenerator, IdentityResolutionError> {
    let broadcast_credential =
        credential_resolution::try_get_resolution(user_credential, broadcast_creds)?;
    let v0_credential = broadcast_credential.into_v0()?;
    Ok(legacy_boxes::LdtIdentityGenerator::new(v0_credential, salt))
}

fn box_v0_identity<C: CryptoProvider>(
    identity: Encoding,
    salt: Option<V0Salt>,
    broadcast_creds: impl Iterator<Item = BroadcastCredential>,
) -> Result<legacy_boxes::BoxedEncoder<C>, IdentityResolutionError> {
    let generator = match identity {
        Encoding::Unencrypted => legacy_boxes::BoxedIdentityGenerator::Unencrypted,
        Encoding::Encrypted(_, user_credential) => build_ldt_identity_generator(
            salt.ok_or(IdentityResolutionError::SaltMissing("V0 Private"))?,
            user_credential,
            broadcast_creds,
        )?
        .into(),
    };
    Ok(generator.generate_boxed_encoder())
}

#[derive(Debug, Clone, Error)]
pub enum IdentityResolutionError {
    #[error("Encryption type {0:?} is not supported")]
    UnsupportedEncryptionType(Encryption),
    #[error("Version mismatch")]
    VersionMismatch(#[from] VersionMismatchError),
    #[error("Salt is required for {0}")]
    SaltMissing(
        /// The identity type as a string, e.g. "V0 Private"
        &'static str,
    ),
    #[error(transparent)]
    NoMatchingCredential(#[from] credential_resolution::NoMatchingLocalCredentialError),
}

fn build_v1_encrypted_identity_generator(
    encryption_type: Encryption,
    broadcast_cred: BroadcastCredential,
) -> Result<extended_boxes::EncryptedEncoderGenerator, IdentityResolutionError> {
    let encryption_type = match encryption_type {
        Encryption::Mic => extended_boxes::VerificationType::Mic,
        encryption => return Err(IdentityResolutionError::UnsupportedEncryptionType(encryption)),
    };
    let broadcast_cred = broadcast_cred.into_v1()?;
    Ok(extended_boxes::EncryptedEncoderGenerator::from_encryption_type_and_credential(
        encryption_type,
        broadcast_cred,
    ))
}

fn box_v1_encoding<C: CryptoProvider>(
    maybe_encryption_info: Option<(Encryption, BroadcastCredential)>,
) -> Result<extended_boxes::BoxedEncoder, IdentityResolutionError> {
    let generator = match maybe_encryption_info {
        None => extended_boxes::BoxedEncoderGenerator::Unencrypted,
        // TODO use specific salt if specified for section
        Some((encryption, broadcast_cred)) => {
            build_v1_encrypted_identity_generator(encryption, broadcast_cred)?.into()
        }
    };
    Ok(generator.generate_boxed_identity::<C>())
}

struct PsmDataElementGenerator {
    pub psm: u16,
}

impl From<PsmDataElementGenerator> for legacy_boxes::ToBoxedSerializeDataElement {
    fn from(value: PsmDataElementGenerator) -> Self {
        legacy_boxes::ToBoxedSerializeDataElement::Plaintext(Box::new(PsmDataElement {
            value: value.psm,
        }))
    }
}

struct ConnectivityInfoDataElementGenerator {
    pub connectivity_info: ConnectivityInfoDE,
}

impl From<ConnectivityInfoDataElementGenerator> for extended_boxes::BoxedWriteDataElement {
    fn from(generator: ConnectivityInfoDataElementGenerator) -> Self {
        let mut data_element = extended_data_elements::ConnectivityInfoDataElement::default();
        if let Some(BleConnectivityInfo {
            mac_address,
            gatt_service_identifier,
            psm,
            device_token,
        }) = generator.connectivity_info.ble_info
        {
            let gatt_service_identifier = gatt_service_identifier.map(|x| {
                x.as_slice()
                    .try_into()
                    .expect("GATT service identifier length checked in checker.rs")
            });
            data_element.ble_info = extended_data_elements::BleConnectivityInfo {
                mac_address,
                gatt_service_identifier,
                psm,
                device_token,
            };
        }
        if let Some(WifiLanConnectivityInfo { ip, port, bssid }) =
            generator.connectivity_info.wifi_lan_info
        {
            let ip = ip.map(|x| {
                let x = x.as_slice();
                if x.len() == 4 {
                    std::net::IpAddr::V4(TryInto::<[u8; 4]>::try_into(x).unwrap().into())
                } else {
                    std::net::IpAddr::V6(
                        TryInto::<[u8; 16]>::try_into(x)
                            .expect("IP length checked in checker.rs")
                            .into(),
                    )
                }
            });
            data_element.wifi_lan_info =
                extended_data_elements::WifiLanConnectivityInfo { ip, port, bssid };
        }
        extended_boxes::BoxedWriteDataElement::new(data_element)
    }
}

struct GenericDataElementGenerator {
    pub generic_data: GenericDE,
}

impl From<GenericDataElementGenerator> for extended_boxes::BoxedWriteDataElement {
    fn from(generator: GenericDataElementGenerator) -> Self {
        let de_type = generator
            .generic_data
            .de_type
            .try_into()
            .expect("DE type-code range checked in checker.rs");
        let data = generator.generic_data.payload.as_slice();
        let data_element = extended_data_elements::GenericDataElement::try_from(de_type, data)
            .expect("Generic DE well-formedness checked in checker.rs");
        extended_boxes::BoxedWriteDataElement::new(data_element)
    }
}

struct ActionsDataElementGenerator {
    pub actions: Vec<Action>,
    pub identity_kind: IdentityKind,
}

pub fn v1_action_to_byte(action: Action) -> u8 {
    match action {
        Action::CrossDevSdk => 1,
        Action::CallTransfer => 4,
        Action::ActiveUnlock => 8,
        Action::NearbyShare => 9,
        Action::InstantTether => 10,
        Action::PhoneHub => 11,
        Action::TapToTransfer => 12,
        Action::Generic(x) => x,
    }
}

pub fn v1_byte_to_action(action: u8) -> Action {
    match action {
        1 => Action::CrossDevSdk,
        4 => Action::CallTransfer,
        8 => Action::ActiveUnlock,
        9 => Action::NearbyShare,
        10 => Action::InstantTether,
        11 => Action::PhoneHub,
        12 => Action::TapToTransfer,
        x => Action::Generic(x),
    }
}

pub fn v0_action_to_boxed_action_element(action: Action) -> ToBoxedActionElement {
    match action {
        Action::TapToTransfer => {
            panic!("V0 does not support tap-to-transfer - checked in checker.rs")
        }
        Action::Generic(_) => panic!("V0 does not support generic actions - checked in checker.rs"),
        action => ToBoxedActionElement { action: v1_action_to_byte(action), value: true },
    }
}

impl From<ActionsDataElementGenerator> for extended_boxes::BoxedWriteDataElement {
    fn from(generator: ActionsDataElementGenerator) -> Self {
        let actions = generator
            .actions
            .into_iter()
            .map(|b| {
                (v1_action_to_byte(b) as u16)
                    .try_into()
                    .expect("u8 will always fit into a valid u16 action id range")
            })
            .collect();
        extended_data_elements::ActionsDataElement::try_from_actions(actions)
            .expect("Actions bytes payload too long - should be checked in checker.rs")
            .into()
    }
}

impl From<ActionsDataElementGenerator> for legacy_boxes::ToBoxedSerializeDataElement {
    fn from(generator: ActionsDataElementGenerator) -> Self {
        let packet_flavor = generator.identity_kind.to_packet_flavor();
        let mut action_bits = legacy_boxes::BoxedActionBits::new(packet_flavor);
        for action in generator.actions {
            let action_element = v0_action_to_boxed_action_element(action);
            action_bits
                .set_action(action_element)
                .expect("V0 action identity kinds should be checked in checker.rs");
        }
        action_bits.into()
    }
}

fn de_to_generator(data_element: DataElement, identity_kind: IdentityKind) -> DataElementGenerator {
    match data_element {
        DataElement::TxPower(tx_power) => {
            let tx_power =
                TxPower::try_from(tx_power).expect("Tx Power range checked in checker.rs");
            DataElementGenerator::new_both(tx_power)
        }
        DataElement::Psm(psm) => DataElementGenerator::new_v0(PsmDataElementGenerator { psm }),
        DataElement::ConnectivityInfo(connectivity_info) => {
            let connectivity_info = ConnectivityInfoDataElementGenerator { connectivity_info };
            DataElementGenerator::new_v1(connectivity_info)
        }
        DataElement::ContextSyncSeqNum(context_sync_seq_num) => {
            let context_sync_seq_num = ContextSyncSeqNum::try_from(context_sync_seq_num)
                .expect("Context sync seq number range checked in checker.rs");
            DataElementGenerator::new_v1(context_sync_seq_num)
        }
        DataElement::Generic(generic_data) => {
            DataElementGenerator::new_v1(GenericDataElementGenerator { generic_data })
        }
        DataElement::Actions(actions) => {
            DataElementGenerator::new_both(ActionsDataElementGenerator { actions, identity_kind })
        }
        DataElement::DeviceInfo(device_info) => {
            let device_type = DeviceType::from_repr(device_info.device_type as u8)
                .expect("device type should map successfully.");
            let device_name = device_info.device_name;
            let device_info = DeviceInfo::try_from((
                device_type,
                device_info.is_name_truncated,
                device_name.as_slice(),
            ))
            .expect("Device name range checked in checker.rs");
            DataElementGenerator::new_both(device_info)
        }
    }
}

fn add_data_elements<'a, C: CryptoProvider + 'a>(
    data_element_container_builder: &mut DataElementContainerBuilder<C>,
    mut data_elements: Vec<DataElement>,
) -> Result<(), BoxedAddDataElementError> {
    let is_encrypted = data_element_container_builder.is_encrypted();
    let identity_kind =
        if is_encrypted { IdentityKind::Encrypted } else { IdentityKind::Plaintext };

    for data_element in data_elements.drain(..) {
        let data_element_generator = de_to_generator(data_element, identity_kind);
        data_element_container_builder.add_data_element(data_element_generator)?;
    }
    Ok(())
}

fn build_legacy_salt(salt: Salt) -> V0Salt {
    match salt {
        Salt::Random => {
            let x: [u8; 2] = rand::thread_rng().gen::<[u8; 2]>();
            V0Salt::from(x)
        }
        Salt::Specific(x) => {
            let x: [u8; 2] = x.try_into().expect("Salt size is checked in checker.rs");
            V0Salt::from(x)
        }
    }
}

fn serialize_v0_advertisement<C: CryptoProvider>(
    maybe_salt: Option<Salt>,
    encoding: Encoding,
    data_elements: Vec<DataElement>,
    broadcast_creds: impl Iterator<Item = BroadcastCredential>,
) -> anyhow::Result<Vec<u8>> {
    let maybe_legacy_salt = maybe_salt.map(build_legacy_salt);
    let boxed_identity = box_v0_identity(encoding, maybe_legacy_salt, broadcast_creds)?;
    let adv_builder = legacy_boxes::BoxedAdvBuilder::new(boxed_identity);

    let mut data_element_container_builder: DataElementContainerBuilder<C> =
        DataElementContainerBuilder::V0(adv_builder);
    add_data_elements(&mut data_element_container_builder, data_elements)?;
    let adv_builder =
        data_element_container_builder.into_v0().expect("Adv version should not mutate from v0");

    let serialized_array_view = adv_builder.into_advertisement().map_err(|e| anyhow!("{e:?}"))?;
    Ok(serialized_array_view.as_slice().to_vec())
}

struct CredentialMatchFailures {
    failures: Vec<credential_resolution::NoMatchingLocalCredentialError>,
}

impl Debug for CredentialMatchFailures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
        for failure in &self.failures {
            failure.fmt(f)?;
        }
        Ok(())
    }
}

impl std::fmt::Display for CredentialMatchFailures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
        <CredentialMatchFailures as Debug>::fmt(self, f)
    }
}

impl std::error::Error for CredentialMatchFailures {}

fn serialize_v1_advertisement<C: CryptoProvider>(
    mut sections: Vec<Section>,
    broadcast_creds: impl Iterator<Item = BroadcastCredential>,
) -> anyhow::Result<Vec<u8>> {
    let mut adv_builder: np_adv_dynamic::extended::BoxedAdvBuilder = AdvBuilder::new().into();
    // Collect all of the `UserCredential`s mentioned in sections.
    let section_creds: Vec<_> =
        sections.iter().filter_map(|x| x.encoding.get_user_credential().cloned()).collect();

    // Try to resolve all the mentioned `UserCredential`s.
    let section_creds: Vec<
        Result<BroadcastCredential, credential_resolution::NoMatchingLocalCredentialError>,
    > = credential_resolution::try_get_resolutions(&section_creds, broadcast_creds);

    // Promote any resolution failures to one unified reported error.
    let (section_creds, failures): (Vec<_>, Vec<_>) =
        section_creds.into_iter().partition(Result::is_ok);
    if !failures.is_empty() {
        let failures = failures
            .into_iter()
            .map(|x| x.map(|_| ())) // Clear out broadcast creds to
            // avoid Debug requirement.
            .map(|x| x.unwrap_err())
            .collect();
        let failures = CredentialMatchFailures { failures };
        return Err(failures.into());
    }
    let mut section_creds: Vec<_> = section_creds.into_iter().map(|x| x.unwrap()).collect();

    // Reverse the section creds, because we'll be popping from the end every time we encounter
    // a need for a credential.
    section_creds.reverse();

    // Now we go through all the sections, serializing and possibly pulling creds as we go.
    for section in sections.drain(..) {
        let maybe_encryption_info = match section.encoding {
            Encoding::Unencrypted => None,
            Encoding::Encrypted(encryption, _) => {
                // Unwrapping is safe because we pop as many times as we've pushed.
                let section_cred = section_creds.pop().unwrap();
                Some((encryption, section_cred))
            }
        };
        let boxed_identity = box_v1_encoding::<C>(maybe_encryption_info)?;
        let section_builder = adv_builder.section_builder(boxed_identity)?;

        let mut data_element_container_builder: DataElementContainerBuilder<C> =
            DataElementContainerBuilder::V1(section_builder);
        add_data_elements(&mut data_element_container_builder, section.data_elements)?;
        let section_builder = data_element_container_builder
            .into_v1()
            .expect("Adv version should not mutate from v1");

        section_builder.add_to_advertisement::<C>()
    }
    let encoded_advertisement = adv_builder.into_advertisement();
    Ok(encoded_advertisement.as_slice().to_vec())
}
