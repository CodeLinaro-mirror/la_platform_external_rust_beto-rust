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

use crate::api_v2::{ConnectivityConfig, SectionEncoding, ServiceSpecificInfo};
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
use up_adv::extended::serialize::{
    AddDataElementError, AdvBuilder, SectionBuilder, UnencryptedSectionEncoder,
};
use up_adv::ArrayVec;

pub const WAKEUP_ADV_MAX_LEN: usize = 27;

#[cfg(not(feature = "encrypted_identity"))]
pub(crate) mod encode_v2_impl;

#[cfg(feature = "encrypted_identity")]
pub(crate) mod encode_v2_impl_encrypted;

impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C> {
    pub(crate) fn encode_service_ids_short<
        B: AdvBuffer,
        E: up_adv::extended::serialize::SectionEncoder,
    >(
        &self,
        section_builder: &mut SectionBuilder<&mut AdvBuilder<B>, E, B>,
        service_info_map: &HashMap<ServiceId, Option<ServiceSpecificInfo>>,
    ) -> Result<(), EncodingWithVisibilityError> {
        let mut up_service_ids = Vec::new();
        for service_id in service_info_map.keys() {
            let id_u128 = service_id.as_u128();
            if id_u128 < crate::api_v2::SHORT_FORMAT_SERVICE_ID_LIMIT {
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

    pub(crate) fn encode_service_ids_full<
        B: AdvBuffer,
        E: up_adv::extended::serialize::SectionEncoder,
    >(
        &self,
        section_builder: &mut SectionBuilder<&mut AdvBuilder<B>, E, B>,
        service_info_map: &HashMap<ServiceId, Option<ServiceSpecificInfo>>,
    ) -> Result<(), EncodingWithVisibilityError> {
        let mut up_supported_ids = Vec::new();
        let mut service_info_de = ServiceInformationDataElement::new();
        let mut has_service_info = false;

        for (service_id, ssi) in service_info_map {
            let id_u128 = service_id.as_u128();
            let up_id = UpServiceId(id_u128);
            if id_u128 < 64 && ssi.is_none() {
                // SUPPORTED_SERVICES_ID_LIMIT = 64
                up_supported_ids.push(up_id);
            } else {
                let ssi_bytes = ssi.as_ref().map(|s| s.0.as_slice()).unwrap_or(&[]);
                service_info_de.add_service(up_id, ssi_bytes).map_err(|e| match e {
                    AddServiceError::SsiTooLong => {
                        EncodingWithVisibilityError::from(AddDataElementError::InsufficientSpace)
                    }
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
}
