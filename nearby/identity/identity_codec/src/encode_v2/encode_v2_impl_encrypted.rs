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
use up_adv::extended::data_elements::{
    BleL2capPsmDataElement, BroadcastSessionIdDataElement, DeviceInformationDataElement,
    WifiAwareSupportedDataElement,
};

impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C>
where
    C::CryptoRng: CryptoRng,
{
    pub(crate) fn encode_v2(
        &self,
        sections: HashMap<VisibilityScope, SectionEncoding>,
        short_format: bool,
        connectivity_config: ConnectivityConfig,
    ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
        // TODO: Implement short format support for encrypted mode.
        let has_encrypted_scope = sections.keys().any(|scope| *scope != VisibilityScope::Everyone);
        let mut builder = if has_encrypted_scope {
            let mut rng = C::CryptoRng::new();
            AdvBuilder::new_with_random_salt(default_vec_buffer(), &mut rng)
        } else {
            AdvBuilder::new_unsalted(default_vec_buffer())
        };

        for (scope, encoding) in sections {
            let service_info_map = match encoding {
                SectionEncoding::Normal { service_info_map } => service_info_map,
                SectionEncoding::OnLost => {
                    return Err(EncodingWithVisibilityError::UnsupportedApiRequest);
                }
            };

            if scope == VisibilityScope::Everyone {
                let mut section_builder = builder.section_builder(UnencryptedSectionEncoder)?;
                self.populate_section(
                    &mut section_builder,
                    &service_info_map,
                    short_format,
                    &connectivity_config,
                    true, // add_device_info
                )?;
                section_builder.add_to_advertisement::<C>();
                continue;
            }

            let creds = self.identity_manager.get_v1_broadcast_credentials(&scope)?;

            for v1_cred in creds {
                let mut section_builder = builder.mic_encrypted_section_builder::<C>(&v1_cred)?;

                self.populate_section(
                    &mut section_builder,
                    &service_info_map,
                    short_format,
                    &connectivity_config,
                    false, // add_device_info
                )?;

                section_builder.add_to_advertisement::<C>();
            }
        }

        let adv = builder.into_advertisement();
        Ok(AdvertisementServiceData { data: adv.as_slice().to_vec() })
    }

    fn populate_section<B: AdvBuffer, E: up_adv::extended::serialize::SectionEncoder>(
        &self,
        section_builder: &mut SectionBuilder<&mut AdvBuilder<B>, E, B>,
        service_info_map: &HashMap<ServiceId, Option<ServiceSpecificInfo>>,
        short_format: bool,
        connectivity_config: &ConnectivityConfig,
        add_device_info: bool,
    ) -> Result<(), EncodingWithVisibilityError> {
        // 1. Session ID
        let mut broadcast_session_id = ArrayVec::new();
        broadcast_session_id
            .extend_from_slice(self.identity_manager.local_broadcast_session_id().as_bytes());
        let broadcast_session_id_de = BroadcastSessionIdDataElement::from(broadcast_session_id);
        section_builder.add_de(&broadcast_session_id_de)?;

        // 2. BLE L2CAP PSM
        if let Some(psm) = connectivity_config.l2cap_coc_psm {
            let psm_de = BleL2capPsmDataElement::from(psm);
            section_builder.add_de(&psm_de)?;
        }

        // 3. Service ID encoding
        if short_format {
            self.encode_service_ids_short(section_builder, service_info_map)?;
        } else {
            self.encode_service_ids_full(section_builder, service_info_map)?;
        }

        // 4. Wi-Fi Aware Supported
        if connectivity_config.wifi_aware_supported {
            let wifi_aware_de = WifiAwareSupportedDataElement;
            section_builder.add_de(&wifi_aware_de)?;
        }

        // 5. Device Information
        if add_device_info {
            let device_name = self.identity_manager.local_device_name();
            let form_factor = self.identity_manager.local_device_type();
            let mut name_to_use = device_name.as_str();
            let mut name_truncated = false;

            if short_format && device_name.len() > 6 {
                let mut end = 6;
                while end > 0 && !device_name.is_char_boundary(end) {
                    end -= 1;
                }
                name_to_use = &device_name[..end];
                name_truncated = true;
            }

            let device_info_de = DeviceInformationDataElement::new(
                form_factor,
                name_truncated,
                if name_to_use.is_empty() { None } else { Some(name_to_use) },
            );
            section_builder.add_de(&device_info_de)?;
        }

        Ok(())
    }

    pub(crate) fn encode_wakeup_v2(
        &self,
        visibility_scope: VisibilityScope,
        service_id: ServiceId,
    ) -> Result<Vec<AdvertisementServiceData>, EncodingWithVisibilityError> {
        if visibility_scope != VisibilityScope::Everyone {
            return Err(EncodingWithVisibilityError::UnsupportedApiRequest);
        }

        // TODO: Use real FixedIdentityHash in a later CL.
        let mut builder = AdvBuilder::new_wakeup_with_fih(default_vec_buffer(), [0u8; 3]);
        let mut section_builder = builder.section_builder(UnencryptedSectionEncoder)?;

        let mut service_info_de = ServiceInformationDataElement::new();
        let id_u128 = service_id.as_u128();
        let up_service_id = UpServiceId(id_u128);

        service_info_de
            .add_service(up_service_id, &[])
            .map_err(|_| EncodingWithVisibilityError::UnsupportedApiRequest)?;

        section_builder.add_de(&service_info_de)?;
        section_builder.add_to_advertisement::<C>();

        let adv = builder.into_advertisement();
        if adv.as_slice().len() > WAKEUP_ADV_MAX_LEN {
            return Err(EncodingWithVisibilityError::from(AddDataElementError::InsufficientSpace));
        }
        Ok(vec![AdvertisementServiceData { data: adv.as_slice().to_vec() }])
    }
}
