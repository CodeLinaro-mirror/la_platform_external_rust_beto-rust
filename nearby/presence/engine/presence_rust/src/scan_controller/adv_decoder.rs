// Copyright 2025 Google LLC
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

use crate::fused_discovery_engine::device_state::DiscoveredDeviceInfo;
use crate::fused_discovery_engine::discovery_engine_request::PresenceAction;
use crate::fused_discovery_engine::discovery_engine_request::PresenceAction::Action;
use crate::fused_discovery_engine::endpoint_id::EndpointId;
use crate::fused_discovery_engine::endpoint_info::EndpointInfo;
use crate::scan_controller::decode_error::AdvDecodeError;
use crate::scan_controller::discovery_credential::MatchableCredentialV1;
use crate::scan_controller::discovery_credential::{
    DiscoveryCredential, EncryptedMetadata, MatchableCredentialV0,
};
use crypto_provider_default::CryptoProviderImpl;
use np_adv::credential::book::{CredentialBookBuilder, PrecalculatedOwnedCredentialBook};
use np_adv::credential::matched::{ReferencedMatchedCredential, WithMatchedCredential};
use np_adv::extended::data_elements::{
    ActionsDataElement, DeserializedActionsDE, TxPowerDataElement,
};
use np_adv::extended::de_type::HasDEType;
use np_adv::extended::deserialize::data_element::DataElementParsingIterator;
use np_adv::extended::deserialize::data_element::DeserializedDataElement as V1DeserializedDataElement;
use np_adv::extended::deserialize::section::intermediate::PlaintextSection;
use np_adv::extended::deserialize::{
    DecryptedSection, Section, V1AdvertisementContents, V1DeserializedSection,
};
use np_adv::legacy::deserialize::{
    DeIterator, DecryptedAdvContents, DeserializedDataElement, UnencryptedAdvContents,
};
use np_adv::legacy::{PacketFlavor, V0AdvertisementContents};
use np_adv::shared_data::TxPower;
use np_adv::{deserialization_arena, deserialize_advertisement, DeserializedAdvertisement};

/// [`AdvDecoder`] decodes Presence advertisements into [`DiscoveredDeviceInfo`].
pub(crate) struct AdvDecoder {
    credential_book: PrecalculatedOwnedCredentialBook<EncryptedMetadata>,
}

impl Default for AdvDecoder {
    fn default() -> Self {
        Self {
            credential_book: CredentialBookBuilder::build_precalculated_owned_book::<
                CryptoProviderImpl,
            >([], []),
        }
    }
}
impl AdvDecoder {
    /// Decode a Presence advertisement from a byte array into [`DiscoveredDeviceInfo`].
    /// Return [`AdvDecodeError`] for failures.
    pub(crate) fn decode(&self, data: &[u8]) -> Result<Vec<DiscoveredDeviceInfo>, AdvDecodeError> {
        let arena = deserialization_arena!();
        match deserialize_advertisement::<_, CryptoProviderImpl>(
            arena,
            data,
            &self.credential_book,
        )? {
            DeserializedAdvertisement::V0(v0) => match v0 {
                V0AdvertisementContents::Plaintext(adv_contents) => {
                    Ok(Vec::from([Self::decode_v0_plaintext(adv_contents)?]))
                }
                V0AdvertisementContents::Decrypted(with_matched_credential) => {
                    Ok(Vec::from([Self::decode_v0_decrypted(with_matched_credential)?]))
                }
                V0AdvertisementContents::NoMatchingCredentials => {
                    Err(AdvDecodeError::NoMatchingCredentials)
                }
            },
            DeserializedAdvertisement::V1(v1) => Self::decode_v1(v1),
        }
    }

    fn decode_v0_plaintext(
        adv_contents: UnencryptedAdvContents,
    ) -> Result<DiscoveredDeviceInfo, AdvDecodeError> {
        let v0_data_elements = Self::decode_v0_data_elements(adv_contents.data_elements())?;
        // TODO: pass the device name from the broadcaster through the NP protocol.
        // TODO: decode dedup_hint in the np_adv lib.
        let device_name = String::from("device name");
        let dedup_hint = vec![0x01];
        let endpoint_id = EndpointId::try_from((
            dedup_hint.clone(),
            device_name.as_str(),
            std::marker::PhantomData::<CryptoProviderImpl>,
        ))?;
        Ok(DiscoveredDeviceInfo {
            actions: v0_data_elements.actions,
            tx_power: v0_data_elements.tx_power,
            endpoint_info: EndpointInfo { psm: v0_data_elements.psm, ..Default::default() },
            device_name,
            endpoint_id,
            ..Default::default()
        })
    }

    fn decode_v0_decrypted(
        with_matched_credential: WithMatchedCredential<
            ReferencedMatchedCredential<'_, EncryptedMetadata>,
            DecryptedAdvContents,
        >,
    ) -> Result<DiscoveredDeviceInfo, AdvDecodeError> {
        let v0_data_elements =
            Self::decode_v0_data_elements(with_matched_credential.contents().data_elements())?;
        let decrypted_metadata =
            with_matched_credential.decrypt_metadata::<CryptoProviderImpl>()?;
        // TODO: pass the device name from the broadcaster through the NP protocol.
        // TODO: decode dedup_hint in the np_adv lib.
        let device_name = String::from("device name");
        let dedup_hint = vec![0x01];
        let endpoint_id = EndpointId::try_from((
            dedup_hint.clone(),
            device_name.as_str(),
            std::marker::PhantomData::<CryptoProviderImpl>,
        ))?;
        Result::Ok(DiscoveredDeviceInfo {
            actions: v0_data_elements.actions,
            tx_power: v0_data_elements.tx_power,
            psm: v0_data_elements.psm,
            decrypted_metadata,
            device_name,
            endpoint_id,
            ..Default::default()
        })
    }

    // Returns a list of `PresenceAction` and TX Power (Optional) from a V0 `DeIterator`.
    // Returns `AdvDecodeError` for failure.
    fn decode_v0_data_elements<F: PacketFlavor>(
        de_iterator: DeIterator<F>,
    ) -> Result<V0DataElements, AdvDecodeError> {
        let mut v0_data_elements = V0DataElements::default();
        for data_element in de_iterator.collect::<Result<Vec<_>, _>>()? {
            match data_element {
                DeserializedDataElement::Actions(actions_de) => {
                    for action in
                        actions_de.action.actions().map(|action_type| Action(action_type.0 as u32))
                    {
                        v0_data_elements.actions.push(action);
                    }
                }
                DeserializedDataElement::TxPower(tx_power_de) => {
                    v0_data_elements.tx_power = Some(tx_power_de.tx_power.as_i8());
                }
                DeserializedDataElement::Psm(psm_de) => {
                    v0_data_elements.psm = Some(psm_de.value);
                }
                DeserializedDataElement::DeviceInfo(_) => {
                    // TODO: implement device info decoding.
                }
            }
        }
        Ok(v0_data_elements)
    }

    fn decode_v1(
        v1: V1AdvertisementContents<ReferencedMatchedCredential<'_, EncryptedMetadata>>,
    ) -> Result<Vec<DiscoveredDeviceInfo>, AdvDecodeError> {
        let mut discovered_info_list = Vec::new();
        for section in v1.sections() {
            match section {
                V1DeserializedSection::Plaintext(plain_section) => {
                    discovered_info_list.push(Self::decode_v1_plaintext(plain_section)?);
                }
                V1DeserializedSection::Decrypted(decrypted) => {
                    discovered_info_list.push(Self::decode_v1_decrypted(decrypted)?)
                }
            };
        }
        Ok(discovered_info_list)
    }

    fn decode_v1_plaintext(
        plain_section: &PlaintextSection,
    ) -> Result<DiscoveredDeviceInfo, AdvDecodeError> {
        let (actions, tx_power) =
            Self::decode_v1_data_elements(plain_section.iter_data_elements())?;
        Ok(DiscoveredDeviceInfo { actions, tx_power, ..Default::default() })
    }

    fn decode_v1_decrypted(
        decrypted: &WithMatchedCredential<
            ReferencedMatchedCredential<EncryptedMetadata>,
            DecryptedSection,
        >,
    ) -> Result<DiscoveredDeviceInfo, AdvDecodeError> {
        let (actions, tx_power) =
            Self::decode_v1_data_elements(decrypted.contents().iter_data_elements())?;
        let decrypted_metadata = decrypted.decrypt_metadata::<CryptoProviderImpl>()?;
        Ok(DiscoveredDeviceInfo { actions, tx_power, decrypted_metadata, ..Default::default() })
    }

    // Returns a list of `PresenceAction` and TX Power (Optional) from a V1 `DeIterator`.
    // Returns `AdvDecodeError` for failure.
    fn decode_v1_data_elements(
        iterator: DataElementParsingIterator,
    ) -> Result<(Vec<PresenceAction>, Option<i8>), AdvDecodeError> {
        let mut actions = vec![];
        let mut tx_power: Option<i8> = None;
        for de in iterator.collect::<Result<Vec<_>, _>>()? {
            match de.de_type() {
                TxPowerDataElement::DE_TYPE => {
                    let tx_power_de: TxPower =
                        TxPowerDataElement::try_deserialize(None, de.contents())?.into();
                    tx_power = Some(tx_power_de.as_i8())
                }
                ActionsDataElement::DE_TYPE => {
                    actions = DeserializedActionsDE::try_deserialize(None, de.contents())?
                        .collect_action_ids()
                        .into_iter()
                        .collect::<Result<Vec<_>, _>>()?
                        .iter()
                        .map(|id| PresenceAction::Action(id.as_u16().into()))
                        .collect::<Vec<PresenceAction>>();
                }
                _ => { /* TODO: pass other DEs. */ }
            }
        }
        Ok((actions, tx_power))
    }

    /// Update the [`Self::credential_book`] with a list of [`DiscoveryCredential`].
    pub(crate) fn update_credentials(
        &mut self,
        cred_iter: impl IntoIterator<Item = DiscoveryCredential>,
    ) {
        let mut v0_credentials: Vec<MatchableCredentialV0> = Vec::new();
        let mut v1_credentials: Vec<MatchableCredentialV1> = Vec::new();
        for credential in cred_iter {
            match credential {
                DiscoveryCredential::V0(v0_credential) => {
                    v0_credentials.push(v0_credential.into());
                }
                DiscoveryCredential::V1(v1_credential) => {
                    v1_credentials.push(v1_credential.into());
                }
            }
        }
        self.credential_book = CredentialBookBuilder::build_precalculated_owned_book::<
            CryptoProviderImpl,
        >(v0_credentials, v1_credentials);
    }
}

/// Intermediate decode result to hold V0 Data Elements.
#[derive(Default)]
struct V0DataElements {
    actions: Vec<PresenceAction>,
    tx_power: Option<i8>,
    psm: Option<u16>,
}
