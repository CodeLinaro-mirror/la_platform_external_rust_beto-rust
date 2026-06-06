// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

use crate::api_v2::{ConnectivityConfig, DecodedDeviceInfo, DecodingResult, ServiceSpecificInfo};
use crate::codec_impl::CodecImpl;
use crate::errors::DecodingWithVisibilityError;
use crate::types::DeviceUniqueId;
use crypto_provider::CryptoProvider;
use identity_manager::types::BroadcastSessionId;
use std::collections::{HashMap, HashSet};
use unified_protocol_common::{DeviceName, FormFactor, ServiceId, VisibilityScope};
use up_adv::credential::matched::MatchedCredential;
use up_adv::extended::deserialize::Section as _;
use up_adv::extended::deserialize::V1AdvertisementContents;
use up_adv::extended::deserialize::V1DeserializedSection;
use up_adv::{
    default_vec_buffer, deserialization_arena, deserialize_advertisement, DeserializedAdvertisement,
};

#[cfg(not(feature = "encrypted_identity"))]
pub(crate) mod decode_v2_impl;

#[cfg(feature = "encrypted_identity")]
pub(crate) mod decode_v2_impl_encrypted;

pub(crate) struct ParsedDataElements {
    pub(crate) device_name: String,
    pub(crate) is_name_truncated: bool,
    pub(crate) form_factor: FormFactor,
    pub(crate) broadcast_session_id: Option<BroadcastSessionId>,
    pub(crate) connectivity_config: ConnectivityConfig,
    pub(crate) service_info_map: HashMap<ServiceId, Option<ServiceSpecificInfo>>,
}

impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C> {
    pub(crate) fn decode_wakeup<'a, M: MatchedCredential>(
        &self,
        adv_contents: &V1AdvertisementContents<'a, M>,
    ) -> Result<Option<DecodingResult>, DecodingWithVisibilityError> {
        if !adv_contents.is_wakeup() {
            return Ok(None);
        }

        if adv_contents.sections().len() != 1 || adv_contents.invalid_sections_count() > 0 {
            return Err(DecodingWithVisibilityError::InvalidAdvertisementFormat(format!(
                "Invalid wakeup section count: expected 1, found {}",
                adv_contents.sections().len()
            )));
        }

        let section = adv_contents.sections().next().ok_or(
            DecodingWithVisibilityError::InvalidAdvertisementFormat(
                "No section present in wakeup".to_string(),
            ),
        )?;

        let parsed_de = match section {
            V1DeserializedSection::Plaintext(p) => {
                self.parse_data_elements(p.iter_data_elements())?
            }
            _ => {
                return Err(DecodingWithVisibilityError::InvalidAdvertisementFormat(
                    "Expected plaintext section for wakeup advertisement".to_string(),
                ))
            }
        };

        if parsed_de.service_info_map.len() != 1 {
            return Err(DecodingWithVisibilityError::InvalidAdvertisementFormat(format!(
                "Wakeup advertisement must yield exactly 1 service ID, found {}",
                parsed_de.service_info_map.len()
            )));
        }

        let service_id = *parsed_de.service_info_map.keys().next().ok_or(
            DecodingWithVisibilityError::InvalidAdvertisementFormat(
                "Missing service ID in wakeup".to_string(),
            ),
        )?;

        Ok(Some(DecodingResult::Wakeup { service_id, visibility_scope: VisibilityScope::Everyone }))
    }

    pub(crate) fn parse_data_elements<'a, I>(
        &self,
        de_iter: I,
    ) -> Result<ParsedDataElements, DecodingWithVisibilityError>
    where
        I: Iterator<
            Item = Result<
                up_adv::extended::deserialize::data_element::DataElement<'a>,
                up_adv::extended::deserialize::data_element::DataElementParseError,
            >,
        >,
    {
        use identity_manager::types::BROADCAST_SESSION_ID_SIZE;
        use up_adv::extended::data_elements::service_info::{
            DeserializedServiceInformationDE, SupportedServicesDataElement,
        };
        use up_adv::extended::data_elements::{
            BleL2capPsmDataElement, BroadcastSessionIdDataElement, DeviceInformationDataElement,
            WifiAwareSupportedDataElement,
        };
        use up_adv::extended::de_type::HasDEType;
        use up_adv::extended::deserialize::data_element::DeserializedDataElement;

        let mut device_name = String::new();
        let mut is_name_truncated = false;
        let mut form_factor = FormFactor::Unknown;
        let mut broadcast_session_id = None;
        let mut connectivity_config = ConnectivityConfig::default();
        let mut service_info_map = HashMap::new();

        for de_res in de_iter {
            let de = de_res?;
            match de.de_type() {
                DeviceInformationDataElement::DE_TYPE => {
                    let info = DeviceInformationDataElement::try_deserialize(None, de.contents())?;
                    device_name = info.name.unwrap_or("").to_string();
                    is_name_truncated = info.name_truncated;
                    form_factor = info.form_factor;
                }
                BroadcastSessionIdDataElement::DE_TYPE => {
                    let session_id_de =
                        BroadcastSessionIdDataElement::try_deserialize(None, de.contents())?;
                    let bytes = session_id_de.broadcast_session_id.as_slice();
                    if bytes.len() == BROADCAST_SESSION_ID_SIZE {
                        let mut arr = [0u8; BROADCAST_SESSION_ID_SIZE];
                        arr.copy_from_slice(bytes);
                        broadcast_session_id = Some(BroadcastSessionId::new(arr));
                    }
                }
                BleL2capPsmDataElement::DE_TYPE => {
                    let psm_de = BleL2capPsmDataElement::try_deserialize(None, de.contents())?;
                    connectivity_config.l2cap_coc_psm = Some(psm_de.psm);
                }
                WifiAwareSupportedDataElement::DE_TYPE => {
                    let _ = WifiAwareSupportedDataElement::try_deserialize(None, de.contents())?;
                    connectivity_config.wifi_aware_supported = true;
                }
                SupportedServicesDataElement::DE_TYPE => {
                    let supported_services =
                        SupportedServicesDataElement::try_deserialize(None, de.contents())?;
                    for up_sid in supported_services.service_ids() {
                        let sid = ServiceId::from_u128(up_sid.0);
                        let _ = service_info_map.entry(sid).or_insert(None);
                    }
                }
                DeserializedServiceInformationDE::DE_TYPE => {
                    let service_info =
                        DeserializedServiceInformationDE::try_deserialize(None, de.contents())?;
                    for entry_res in service_info.iter() {
                        let (up_sid, ssi_bytes) = entry_res?;
                        let sid = ServiceId::from_u128(up_sid.0);
                        if ssi_bytes.is_empty() {
                            let _ = service_info_map.entry(sid).or_insert(None);
                        } else {
                            let _ = service_info_map
                                .insert(sid, Some(ServiceSpecificInfo(ssi_bytes.to_vec())));
                        }
                    }
                }
                _ => {}
            }
        }

        Ok(ParsedDataElements {
            device_name,
            is_name_truncated,
            form_factor,
            broadcast_session_id,
            connectivity_config,
            service_info_map,
        })
    }
}
