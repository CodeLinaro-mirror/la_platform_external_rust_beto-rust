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

use super::*;
use up_adv::credential::matched::{EmptyMatchedCredential, ReferencedMatchedCredential};

impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C> {
    pub(crate) fn decode_v2_public_only(
        &self,
        data: &[u8],
    ) -> Result<DecodingResult, DecodingWithVisibilityError> {
        use up_adv::credential::book::CredentialBookBuilder;

        let cred_book = CredentialBookBuilder::<EmptyMatchedCredential>::build_cached_slice_book::<
            0,
            0,
            C,
        >(&[], &[]);

        let mut buffer = default_vec_buffer();
        let arena = deserialization_arena!(&mut buffer);

        match deserialize_advertisement::<_, _, C>(arena, data, &cred_book)? {
            DeserializedAdvertisement::V0(_) => {
                Err(DecodingWithVisibilityError::InvalidAdvertisementFormat(
                    "V0 not supported in V2 public decoding".to_string(),
                ))
            }
            DeserializedAdvertisement::V1(adv_contents) => self.decode_v1_public(adv_contents),
        }
    }

    fn decode_v1_public(
        &self,
        adv_contents: V1AdvertisementContents<ReferencedMatchedCredential<EmptyMatchedCredential>>,
    ) -> Result<DecodingResult, DecodingWithVisibilityError> {
        if let Some(wakeup_res) = self.decode_wakeup(&adv_contents)? {
            return Ok(wakeup_res);
        }

        if adv_contents.sections().len() != 1 {
            // Public-only expects exactly one public section.
            return Err(DecodingWithVisibilityError::InvalidAdvertisementFormat(format!(
                "Expected exactly 1 section, found {}",
                adv_contents.sections().len()
            )));
        }

        let section = adv_contents
            .sections()
            .next()
            .ok_or(DecodingWithVisibilityError::InvalidPublicV1Frame)?;
        let plaintext_section = match section {
            V1DeserializedSection::Plaintext(p) => p,
            _ => {
                return Err(DecodingWithVisibilityError::InvalidAdvertisementFormat(
                    "Expected plaintext section in public decoding".to_string(),
                ))
            }
        };

        let parsed_de = self.parse_data_elements(plaintext_section.iter_data_elements())?;
        let device_name = parsed_de.device_name;
        let is_name_truncated = parsed_de.is_name_truncated;
        let form_factor = parsed_de.form_factor;
        let broadcast_session_id = parsed_de.broadcast_session_id;
        let connectivity_config = parsed_de.connectivity_config;
        let service_info_map = parsed_de.service_info_map;

        let device_unique_id = if let Some(id) = broadcast_session_id {
            DeviceUniqueId::Public(id)
        } else {
            return Err(DecodingWithVisibilityError::MissingBroadcastSessionId);
        };

        Ok(DecodingResult::Decoded {
            device_unique_id,
            visibility_scope: VisibilityScope::Everyone,
            decoded_device_info: DecodedDeviceInfo {
                device_name: DeviceName::new(device_name, is_name_truncated),
                device_image_url: None,
                form_factor,
            },
            connectivity_config,
            service_info: service_info_map,
            identity_handle: None,
            lost_visibilities: HashSet::new(),
            has_undecrypted_sections: adv_contents.invalid_sections_count() > 0,
        })
    }
}
