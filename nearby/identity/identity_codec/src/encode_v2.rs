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

mod encode_v2_impl {
    use crate::api_v2::{
        ConnectivityConfig, SectionEncoding, ServiceSpecificInfo, SHORT_FORMAT_SERVICE_ID_LIMIT,
    };
    use crate::codec_impl::CodecImpl;
    use crate::errors::EncodingWithVisibilityError;
    use crate::types::AdvertisementServiceData;
    use crypto_provider::{CryptoProvider, CryptoRng};
    use std::collections::HashMap;
    use unified_protocol_common::{ServiceId, VisibilityScope};
    use up_adv::buffer::AdvBuffer;
    use up_adv::default_vec_buffer;
    use up_adv::extended::data_elements::service_info::{
        AddServiceError, ServiceId as UpServiceId, ServiceInformationDataElement,
        SupportedServicesDataElement,
    };
    use up_adv::extended::serialize::{AdvBuilder, SectionBuilder, UnencryptedSectionEncoder};
    use up_adv::ArrayVec;

    /// Advertisement capacity after 4 bytes of BLE header are reserved from a
    /// 31-byte advertisement.
    pub const WAKEUP_ADV_MAX_LEN: usize = 27;

    impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C>
    where
        C::CryptoRng: CryptoRng,
    {
        const SHORT_FORMAT_DE_BUDGET: usize = 21;
        const SUPPORTED_SERVICES_ID_LIMIT: u128 = 64;

        pub(crate) fn encode_v2_public_only(
            &self,
            sections: HashMap<VisibilityScope, SectionEncoding>,
            short_format: bool,
            connectivity_config: ConnectivityConfig,
        ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
            // Public-only implementation only supports Everyone scope.
            let section_encoding = sections
                .get(&VisibilityScope::Everyone)
                .ok_or(EncodingWithVisibilityError::UnsupportedApiRequest)?;

            let service_info_map = match section_encoding {
                SectionEncoding::Normal { service_info_map } => service_info_map,
                SectionEncoding::OnLost => {
                    return Err(EncodingWithVisibilityError::UnsupportedApiRequest);
                }
            };

            let mut builder = AdvBuilder::new_unsalted(default_vec_buffer());
            let mut section_builder = builder.section_builder(UnencryptedSectionEncoder)?;

            // 1. Session ID (type 0x01)
            let mut broadcast_session_id = ArrayVec::new();
            broadcast_session_id
                .extend_from_slice(self.identity_manager.local_broadcast_session_id().as_bytes());
            let broadcast_session_id_de =
                up_adv::extended::data_elements::BroadcastSessionIdDataElement::from(
                    broadcast_session_id,
                );
            section_builder.add_de(&broadcast_session_id_de)?;

            // 2. BLE L2CAP PSM (type 0x04)
            if let Some(psm) = connectivity_config.l2cap_coc_psm {
                let psm_de = up_adv::extended::data_elements::BleL2capPsmDataElement::from(psm);
                section_builder.add_de(&psm_de)?;
            }

            // 3. Service ID encoding (extracted)
            if short_format {
                self.encode_service_ids_short(&mut section_builder, service_info_map)?;
            } else {
                self.encode_service_ids_full(&mut section_builder, service_info_map)?;
            }

            // 4. Wi-Fi Aware Supported (type 0x08)
            if connectivity_config.wifi_aware_supported {
                let wifi_aware_de = up_adv::extended::data_elements::WifiAwareSupportedDataElement;
                section_builder.add_de(&wifi_aware_de)?;
            }

            // 5. Device Information (type 0x07) - with truncation for short_format
            let device_name = self.identity_manager.local_device_name();
            let form_factor = self.identity_manager.local_device_type();
            let mut name_to_use = device_name.as_str();
            let mut name_truncated = false;

            if short_format {
                let mut fixed_des_size = 6; // Session ID (0x01): 1B header + 5B value
                if connectivity_config.l2cap_coc_psm.is_some() {
                    fixed_des_size += 3; // 1B header + 2B value
                }
                if connectivity_config.wifi_aware_supported {
                    fixed_des_size += 1; // 1B header + 0B value
                }
                let mut up_service_ids_count = 0;
                let mut max_id = 0;
                for (sid, ssi) in service_info_map {
                    let id_u128 = sid.as_u128();
                    if id_u128 < SHORT_FORMAT_SERVICE_ID_LIMIT && ssi.is_none() {
                        up_service_ids_count += 1;
                        max_id = max_id.max(id_u128);
                    }
                }
                if up_service_ids_count > 0 {
                    let mask_len = if max_id < 8 { 1 } else { 2 };
                    fixed_des_size += 1 + mask_len;
                }
                let remaining_de_budget =
                    Self::SHORT_FORMAT_DE_BUDGET.saturating_sub(fixed_des_size);

                // Device Info DE (type 0x07) content is 1B (FF + flags) + name.
                // 1-byte header supports up to 7B content (max 6B name).
                // 2-byte header supports up to 255B content.
                // If budget < 10, 1-byte header is better or same for name length.
                // (e.g. Budget 9: 1-byte header -> 6B name (8B total), 2-byte header -> 6B name (9B total))
                // If budget >= 10, 2-byte header allows for a longer name.
                // (e.g. Budget 10: 2-byte header -> 7B name (10B total))
                let name_budget = if remaining_de_budget < 10 {
                    remaining_de_budget.saturating_sub(2).min(6)
                } else {
                    remaining_de_budget.saturating_sub(3)
                };

                if device_name.len() > name_budget {
                    // Truncate safely to name_budget bytes.
                    let mut end = name_budget;
                    while end > 0 && !device_name.is_char_boundary(end) {
                        end -= 1;
                    }
                    name_to_use = &device_name[..end];
                    name_truncated = true;
                }
            }

            let device_info_de = up_adv::extended::data_elements::DeviceInformationDataElement::new(
                form_factor,
                name_truncated,
                if name_to_use.is_empty() { None } else { Some(name_to_use) },
            );
            section_builder.add_de(&device_info_de)?;

            section_builder.add_to_advertisement::<C>();
            let adv = builder.into_advertisement();
            Ok(AdvertisementServiceData { data: adv.as_slice().to_vec() })
        }

        fn encode_service_ids_short<B: AdvBuffer>(
            &self,
            section_builder: &mut SectionBuilder<&mut AdvBuilder<B>, UnencryptedSectionEncoder, B>,
            service_info_map: &HashMap<ServiceId, Option<ServiceSpecificInfo>>,
        ) -> Result<(), EncodingWithVisibilityError> {
            let mut up_service_ids = Vec::new();
            for service_id in service_info_map.keys() {
                let id_u128 = service_id.as_u128();
                if id_u128 < SHORT_FORMAT_SERVICE_ID_LIMIT {
                    up_service_ids.push(UpServiceId(id_u128));
                }
            }
            if !up_service_ids.is_empty() {
                let supported_services_de = SupportedServicesDataElement::try_from_service_ids(
                    &up_service_ids,
                )
                .map_err(|e| EncodingWithVisibilityError::V1ServiceIdEncodingError { source: e })?;
                section_builder.add_de(&supported_services_de)?;
            }
            Ok(())
        }

        fn encode_service_ids_full<B: AdvBuffer>(
            &self,
            section_builder: &mut SectionBuilder<&mut AdvBuilder<B>, UnencryptedSectionEncoder, B>,
            service_info_map: &HashMap<ServiceId, Option<ServiceSpecificInfo>>,
        ) -> Result<(), EncodingWithVisibilityError> {
            let mut up_supported_ids = Vec::new();
            let mut service_info_de = ServiceInformationDataElement::new();
            let mut has_service_info = false;

            for (service_id, ssi) in service_info_map {
                let id_u128 = service_id.as_u128();
                let up_id = UpServiceId(id_u128);
                if id_u128 < Self::SUPPORTED_SERVICES_ID_LIMIT && ssi.is_none() {
                    up_supported_ids.push(up_id);
                } else {
                    let ssi_bytes = ssi.as_ref().map(|s| s.0.as_slice()).unwrap_or(&[]);
                    service_info_de.add_service(up_id, ssi_bytes).map_err(|e| match e {
                        AddServiceError::SsiTooLong => EncodingWithVisibilityError::from(
                            up_adv::extended::serialize::AddDataElementError::InsufficientSpace,
                        ),
                        _ => EncodingWithVisibilityError::UnsupportedApiRequest,
                    })?;
                    has_service_info = true;
                }
            }

            if !up_supported_ids.is_empty() {
                let supported_services_de = SupportedServicesDataElement::try_from_service_ids(
                    &up_supported_ids,
                )
                .map_err(|e| EncodingWithVisibilityError::V1ServiceIdEncodingError { source: e })?;
                section_builder.add_de(&supported_services_de)?;
            }

            if has_service_info {
                section_builder.add_de(&service_info_de)?;
            }

            Ok(())
        }

        pub(crate) fn encode_wakeup_v2_public_only(
            &self,
            visibility_scope: VisibilityScope,
            service_id: ServiceId,
        ) -> Result<Vec<AdvertisementServiceData>, EncodingWithVisibilityError> {
            if visibility_scope != VisibilityScope::Everyone {
                return Err(EncodingWithVisibilityError::UnsupportedApiRequest);
            }

            let mut builder = AdvBuilder::new_wakeup_with_fih(default_vec_buffer(), [0u8; 3]);
            let mut section_builder = builder.section_builder(UnencryptedSectionEncoder)?;

            // Add Service Information DE (0x05)
            let mut service_info_de = ServiceInformationDataElement::new();
            let id_u128 = service_id.as_u128();
            let up_service_id = UpServiceId(id_u128);

            // SSI is empty for wakeup
            service_info_de
                .add_service(up_service_id, &[])
                .map_err(|_| EncodingWithVisibilityError::UnsupportedApiRequest)?;

            section_builder.add_de(&service_info_de)?;
            section_builder.add_to_advertisement::<C>();

            let adv = builder.into_advertisement();
            if adv.as_slice().len() > WAKEUP_ADV_MAX_LEN {
                return Err(EncodingWithVisibilityError::from(
                    up_adv::extended::serialize::AddDataElementError::InsufficientSpace,
                ));
            }
            Ok(vec![AdvertisementServiceData { data: adv.as_slice().to_vec() }])
        }
    }
}
