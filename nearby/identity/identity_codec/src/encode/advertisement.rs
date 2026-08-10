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
use identity_manager::types::{CredentialScope, SHORT_BROADCAST_SESSION_ID_LEN};
use up_adv::credential::standard::BroadcastCredential;
use up_adv::v0::data_elements::{
    BleL2capPsmDataElement, BroadcastSessionIdDataElement, DeviceInformationDataElement,
    SavedDeviceFilterDataElement, WifiAwareSupportedDataElement,
};
use up_adv::v0::hash::derive_fixed_identity_hash;
use up_adv::v0::serialize::fixed_format::{
    EncryptedFixFormatAdvBuilder, LdtFixFormatEncoder, UnencryptedFixFormatAdvBuilder,
    MAX_SUPPORTED_SERVICE_IDS,
};

struct MergedCredential {
    credential: BroadcastCredential,
    service_info: HashMap<ServiceId, Option<ServiceSpecificInfo>>,
    is_temporary: bool,
}

impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C>
where
    C::CryptoRng: CryptoRng,
{
    pub(crate) fn encode_advertisement(
        &self,
        sections: HashMap<CredentialScope, SectionEncoding>,
        short_format: bool,
        connectivity_config: ConnectivityConfig,
    ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
        let (merged_credentials, failed_sections) = self.resolve_and_merge(&sections);

        let has_encrypted_scope = !merged_credentials.is_empty();

        if short_format {
            if has_encrypted_scope {
                return self.encode_encrypted_fixed_format(sections, connectivity_config);
            } else {
                // TODO: BroadcastSessionId type and identity_manager.local_broadcast_session_id()
                // do not support 4-byte format yet. Skip unencrypted fixed format for now and fall back to
                // normal advertisement encoding logic below.
                // return self.encode_unencrypted_fixed_format(&sections, &connectivity_config);
            }
        }

        let adv_data = self.build_advertisement(
            &sections,
            &merged_credentials,
            short_format,
            &connectivity_config,
        )?;

        Ok(AdvertisementServiceData {
            data: adv_data,
            failed_sections: if failed_sections.is_empty() { None } else { Some(failed_sections) },
        })
    }

    fn resolve_and_merge(
        &self,
        sections: &HashMap<CredentialScope, SectionEncoding>,
    ) -> (Vec<MergedCredential>, HashMap<VisibilityScope, SectionEncoding>) {
        let mut merged = HashMap::new();
        let mut failed_sections = HashMap::new();
        let empty_map = HashMap::new();

        for (scope, encoding) in sections {
            if let CredentialScope::Identity(VisibilityScope::Everyone) = scope {
                continue;
            }
            let service_info_map = match encoding {
                SectionEncoding::Normal { service_info_map } => service_info_map,
                SectionEncoding::OnLost => &empty_map,
            };
            let is_temp = matches!(scope, CredentialScope::Temporary(_));

            match self.identity_manager.get_broadcast_credentials(scope) {
                Ok(creds) => {
                    if !creds.is_empty() {
                        for cred in creds {
                            let entry =
                                merged.entry(cred.key_seed).or_insert_with(|| MergedCredential {
                                    credential: cred.clone(),
                                    service_info: HashMap::new(),
                                    is_temporary: false,
                                });
                            entry.is_temporary |= is_temp;
                            for (sid, info) in service_info_map {
                                let _ = entry.service_info.insert(*sid, info.clone());
                            }
                        }
                    } else if let CredentialScope::Identity(s) = scope {
                        let _ = failed_sections.insert(*s, encoding.clone());
                    }
                }
                Err(e) => {
                    log::debug!(
                        target: "nearby_core",
                        "Skipping scope {scope:?} in V1 advertisement due to credentials error: {e:?}"
                    );
                    if let CredentialScope::Identity(s) = scope {
                        let _ = failed_sections.insert(*s, encoding.clone());
                    }
                }
            }
        }

        let merged_vec = merged.into_values().collect();
        (merged_vec, failed_sections)
    }

    fn build_advertisement(
        &self,
        sections: &HashMap<CredentialScope, SectionEncoding>,
        merged_credentials: &[MergedCredential],
        short_format: bool,
        connectivity_config: &ConnectivityConfig,
    ) -> Result<Vec<u8>, EncodingWithVisibilityError> {
        let has_encrypted_scope = !merged_credentials.is_empty();
        let mut builder = if has_encrypted_scope {
            let mut rng = C::CryptoRng::new();
            AdvBuilder::new_with_random_salt(default_vec_buffer(), &mut rng)
        } else {
            AdvBuilder::new_unsalted(default_vec_buffer())
        };

        let has_contacts_scope = sections.keys().any(|scope| match scope {
            CredentialScope::Identity(s) => *s == VisibilityScope::Contacts,
            _ => false,
        });

        let mut everyone_service_info = None;
        let mut contacts_service_ids = Vec::new();
        let empty_map = HashMap::new();

        // Pass 1: Gather info
        for (scope, encoding) in sections {
            let service_info_map = match encoding {
                SectionEncoding::Normal { service_info_map } => service_info_map,
                SectionEncoding::OnLost => &empty_map,
            };
            match scope {
                CredentialScope::Identity(VisibilityScope::Everyone) => {
                    everyone_service_info = Some(service_info_map);
                }
                CredentialScope::Identity(VisibilityScope::Contacts) => {
                    for service_id in service_info_map.keys() {
                        contacts_service_ids.push(service_id.as_u128());
                    }
                }
                _ => {}
            }
        }

        // Pass 2: Build unencrypted section (salted filter or regular unsalted)
        let mut filter_de = None;
        if has_contacts_scope && !short_format && !contacts_service_ids.is_empty() {
            if let Ok(local_keys) =
                self.identity_manager.get_local_saved_device_public_keys(&VisibilityScope::Contacts)
            {
                if !local_keys.is_empty() {
                    filter_de = Some(SavedDeviceFilterDataElement::<C>::new(
                        local_keys,
                        contacts_service_ids,
                    ));
                }
            }
        }

        let is_everyone_on_lost = matches!(
            sections.get(&CredentialScope::Identity(VisibilityScope::Everyone)),
            Some(SectionEncoding::OnLost)
        );

        // If there are no encrypted scopes, no Everyone public section, and no Contacts filter element,
        // there are zero sections to encode. Return empty data (vec![]) instead of a 1-byte header-only
        // advertisement ([0x20]).
        if !has_encrypted_scope && everyone_service_info.is_none() && filter_de.is_none() {
            return Ok(vec![]);
        }

        if let Some(filter) = filter_de {
            let mut section_builder = builder.unencrypted_salted_section_builder::<C>()?;
            section_builder.add_de(&filter)?;

            let empty_map = HashMap::new();
            let (service_info, add_device_info) = if let Some(everyone_info) = everyone_service_info
            {
                (everyone_info, true)
            } else {
                (&empty_map, false)
            };

            self.populate_section(
                &mut section_builder,
                is_everyone_on_lost,
                service_info,
                short_format,
                connectivity_config,
                add_device_info && !is_everyone_on_lost,
            )?;
            section_builder.add_to_advertisement::<C>();
        } else if let Some(everyone_info) = everyone_service_info {
            let mut section_builder = builder.section_builder(UnencryptedSectionEncoder)?;
            self.populate_section(
                &mut section_builder,
                is_everyone_on_lost,
                everyone_info,
                short_format,
                connectivity_config,
                !is_everyone_on_lost, // add_device_info
            )?;
            section_builder.add_to_advertisement::<C>();
        }

        // Pass 3: Build encrypted sections
        for merged_cred in merged_credentials {
            let mut section_builder =
                builder.mic_encrypted_section_builder::<C>(&merged_cred.credential)?;

            let is_on_lost_section = sections.iter().any(|(scope, enc)| match scope {
                CredentialScope::Identity(_s) => {
                    matches!(enc, SectionEncoding::OnLost)
                }
                CredentialScope::Temporary(_) => matches!(enc, SectionEncoding::OnLost),
            });

            self.populate_section(
                &mut section_builder,
                is_on_lost_section,
                &merged_cred.service_info,
                short_format,
                connectivity_config,
                merged_cred.is_temporary, // add_device_info for OOB
            )?;

            section_builder.add_to_advertisement::<C>();
        }

        let adv = builder.into_advertisement();
        Ok(adv.as_slice().to_vec())
    }

    fn encode_encrypted_fixed_format(
        &self,
        sections: HashMap<CredentialScope, SectionEncoding>,
        connectivity_config: ConnectivityConfig,
    ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
        // Find the encrypted scope
        let (scope, encoding) = sections
            .iter()
            .find_map(|(k, v)| match k {
                CredentialScope::Identity(s) if *s != VisibilityScope::Everyone => {
                    Some((k.clone(), v))
                }
                CredentialScope::Temporary(_) => Some((k.clone(), v)),
                _ => None,
            })
            .ok_or(EncodingWithVisibilityError::UnsupportedApiRequest)?;

        let empty_map = HashMap::new();
        let service_info_map = match encoding {
            SectionEncoding::Normal { service_info_map } => service_info_map,
            SectionEncoding::OnLost => &empty_map,
        };

        let (fixed_cred, fixed_salt) = match self
            .identity_manager
            .get_fixed_broadcast_credential_with_salt(&scope)
        {
            Ok(res) => res,
            Err(e) => {
                log::debug!(
                    target: "nearby_core",
                    "Skipping Fixed advertisement for scope {scope:?} due to credentials error: {e:?}"
                );
                let mut failed_sections = HashMap::new();
                if let CredentialScope::Identity(s) = &scope {
                    let _ = failed_sections.insert(*s, encoding.clone());
                }
                return Ok(AdvertisementServiceData {
                    data: vec![],
                    failed_sections: Some(failed_sections),
                });
            }
        };

        let ldt_enc = LdtFixFormatEncoder::<C>::new(fixed_salt, &fixed_cred);

        if matches!(encoding, SectionEncoding::OnLost) {
            let builder = EncryptedFixFormatAdvBuilder::<C>::new_on_lost(
                ldt_enc,
                fixed_cred.identity_token.bytes(),
            );
            let data = builder
                .into_advertisement()
                .map_err(|_| EncodingWithVisibilityError::UnsupportedApiRequest)?;
            return Ok(AdvertisementServiceData { data, failed_sections: None });
        }

        let psm = connectivity_config.l2cap_coc_psm.unwrap_or(0);
        let service_ids: Vec<u16> = service_info_map.keys().map(|s| s.as_u128() as u16).collect();

        if service_ids.is_empty() || service_ids.len() > MAX_SUPPORTED_SERVICE_IDS {
            return Err(EncodingWithVisibilityError::UnsupportedApiRequest);
        }

        let primary_service_id =
            *service_ids.first().ok_or(EncodingWithVisibilityError::UnsupportedApiRequest)?;

        let mut builder = EncryptedFixFormatAdvBuilder::<C>::new(
            ldt_enc,
            fixed_cred.identity_token.bytes(),
            psm,
            primary_service_id,
        );

        if let Some(&secondary_service_id) = service_ids.get(1) {
            builder
                .try_add_service_id(secondary_service_id)
                .map_err(|_| EncodingWithVisibilityError::UnsupportedApiRequest)?;
        }

        let data = builder
            .into_advertisement()
            .map_err(|_| EncodingWithVisibilityError::UnsupportedApiRequest)?;

        Ok(AdvertisementServiceData { data, failed_sections: None })
    }

    /// Encodes a public unencrypted advertisement in fixed format (24 bytes).
    /// Used when `short_format` is requested and no encrypted credentials/sections are present.
    #[allow(dead_code)]
    fn encode_unencrypted_fixed_format(
        &self,
        sections: &HashMap<CredentialScope, SectionEncoding>,
        connectivity_config: &ConnectivityConfig,
    ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
        let encoding = sections
            .get(&CredentialScope::Identity(VisibilityScope::Everyone))
            .ok_or(EncodingWithVisibilityError::UnsupportedApiRequest)?;

        // TODO: BroadcastSessionId type and local_broadcast_session_id() do not support 4-byte format yet.
        let session_id_bytes = self.identity_manager.local_broadcast_session_id();
        let session_id: [u8; SHORT_BROADCAST_SESSION_ID_LEN] = session_id_bytes.as_bytes()
            [..SHORT_BROADCAST_SESSION_ID_LEN]
            .try_into()
            .map_err(|_| EncodingWithVisibilityError::UnsupportedApiRequest)?;

        if matches!(encoding, SectionEncoding::OnLost) {
            let builder = UnencryptedFixFormatAdvBuilder::new_on_lost(session_id);
            let data = builder.into_advertisement();
            return Ok(AdvertisementServiceData { data, failed_sections: None });
        }

        let SectionEncoding::Normal { service_info_map } = encoding else {
            return Err(EncodingWithVisibilityError::UnsupportedApiRequest);
        };

        let psm = connectivity_config.l2cap_coc_psm.unwrap_or(0);
        let service_id = service_info_map
            .keys()
            .next()
            .map(|s| s.as_u128() as u16)
            .ok_or(EncodingWithVisibilityError::UnsupportedApiRequest)?;

        let device_name = self.identity_manager.local_device_name();
        let form_factor = self.identity_manager.local_device_type();

        let builder = UnencryptedFixFormatAdvBuilder::new(
            psm,
            session_id,
            service_id,
            form_factor,
            &device_name,
        );

        let data = builder.into_advertisement();
        Ok(AdvertisementServiceData { data, failed_sections: None })
    }

    fn populate_section<B: AdvBuffer, E: up_adv::v0::serialize::SectionEncoder>(
        &self,
        section_builder: &mut SectionBuilder<&mut AdvBuilder<B>, E, B>,
        is_on_lost_section: bool,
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

        if is_on_lost_section {
            return Ok(());
        }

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
            let (name_to_use, name_truncated) = if short_format {
                up_adv::helpers::truncate_device_name(&device_name, 6)
            } else {
                (device_name.as_str(), false)
            };

            let device_info_de = DeviceInformationDataElement::new(
                form_factor,
                name_truncated,
                if name_to_use.is_empty() { None } else { Some(name_to_use) },
            );
            section_builder.add_de(&device_info_de)?;
        }

        Ok(())
    }

    pub(crate) fn encode_service_ids_short<
        B: AdvBuffer,
        E: up_adv::v0::serialize::SectionEncoder,
    >(
        &self,
        section_builder: &mut SectionBuilder<&mut AdvBuilder<B>, E, B>,
        service_info_map: &HashMap<ServiceId, Option<ServiceSpecificInfo>>,
    ) -> Result<(), EncodingWithVisibilityError> {
        let mut type_6_ids = Vec::new();
        let mut type_5_de = ServiceInformationDataElement::new();
        let mut has_type_5 = false;

        for (service_id, ssi) in service_info_map {
            let id_u128 = service_id.as_u128();
            if id_u128 < crate::api::SHORT_FORMAT_SERVICE_ID_LIMIT && ssi.is_none() {
                type_6_ids.push(UpServiceId(id_u128));
            } else {
                let ssi_bytes = ssi.as_ref().map(|x| x.0.as_slice()).unwrap_or(&[]);
                type_5_de.add_service(UpServiceId(id_u128), ssi_bytes).map_err(|e| match e {
                    AddServiceError::SsiTooLong => {
                        EncodingWithVisibilityError::from(AddDataElementError::InsufficientSpace)
                    }
                    _ => EncodingWithVisibilityError::UnsupportedApiRequest,
                })?;
                has_type_5 = true;
            }
        }
        if !type_6_ids.is_empty() {
            let supported_services_de =
                SupportedServicesDataElement::try_from_service_ids(&type_6_ids).map_err(|e| {
                    EncodingWithVisibilityError::ServiceIdEncodingError { source: e }
                })?;
            section_builder.add_de(&supported_services_de)?;
        }
        if has_type_5 {
            section_builder.add_de(&type_5_de)?;
        }
        Ok(())
    }

    pub(crate) fn encode_service_ids_full<
        B: AdvBuffer,
        E: up_adv::v0::serialize::SectionEncoder,
    >(
        &self,
        section_builder: &mut SectionBuilder<&mut AdvBuilder<B>, E, B>,
        service_info_map: &HashMap<ServiceId, Option<ServiceSpecificInfo>>,
    ) -> Result<(), EncodingWithVisibilityError> {
        let mut up_supported_ids = Vec::new();
        let mut service_info_de = ServiceInformationDataElement::new();
        let mut has_service_info = false;

        for (service_id, ssi) in service_info_map {
            let id_u128: u128 = service_id.as_u128();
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
            .map_err(|e| EncodingWithVisibilityError::ServiceIdEncodingError { source: e })?;
            section_builder.add_de(&supported_services_de)?;
        }

        if has_service_info {
            section_builder.add_de(&service_info_de)?;
        }

        Ok(())
    }

    pub(crate) fn encode_wakeup_internal(
        &self,
        visibility_scope: VisibilityScope,
        service_id: ServiceId,
    ) -> Result<Vec<AdvertisementServiceData>, EncodingWithVisibilityError> {
        if visibility_scope != VisibilityScope::SelfScope
            && visibility_scope != VisibilityScope::Everyone
        {
            // TODO: Support for Type 2 wake up will be added at a later date.
            return Err(EncodingWithVisibilityError::UnsupportedApiRequest);
        }

        let creds_result = self
            .identity_manager
            .get_broadcast_credentials(&CredentialScope::Identity(VisibilityScope::SelfScope));
        let id_u128 = service_id.as_u128();

        let mut results = Vec::new();
        match creds_result {
            Ok(creds) => {
                let time_slot = chrono::Utc::now().timestamp() as u64 / 900;
                for (index, cred) in creds.iter().enumerate() {
                    let Some(fih) =
                        derive_fixed_identity_hash::<C>(&cred.key_seed, id_u128, time_slot)
                    else {
                        continue;
                    };

                    let mut builder = AdvBuilder::new_wakeup_with_fih(default_vec_buffer(), fih);

                    if visibility_scope == VisibilityScope::Everyone && index == 0 {
                        let mut section_builder =
                            builder.section_builder(UnencryptedSectionEncoder)?;
                        let mut service_info_de = ServiceInformationDataElement::new();
                        let up_service_id = UpServiceId(id_u128);

                        service_info_de
                            .add_service(up_service_id, &[])
                            .map_err(|_| EncodingWithVisibilityError::UnsupportedApiRequest)?;

                        section_builder.add_de(&service_info_de)?;
                        section_builder.add_to_advertisement::<C>();
                    }

                    let adv = builder.into_advertisement();
                    if adv.as_slice().len() > WAKEUP_ADV_MAX_LEN {
                        return Err(EncodingWithVisibilityError::from(
                            AddDataElementError::InsufficientSpace,
                        ));
                    }
                    results.push(AdvertisementServiceData {
                        data: adv.as_slice().to_vec(),
                        failed_sections: None,
                    });
                }
            }
            Err(e) => {
                log::debug!(
                    "Skipping FIH in wake up advertisement due to missing credentials: {e:?}"
                );
                if visibility_scope == VisibilityScope::Everyone {
                    let mut builder = AdvBuilder::new_wakeup(default_vec_buffer());

                    let mut section_builder = builder.section_builder(UnencryptedSectionEncoder)?;
                    let mut service_info_de = ServiceInformationDataElement::new();
                    let up_service_id = UpServiceId(id_u128);

                    service_info_de
                        .add_service(up_service_id, &[])
                        .map_err(|_| EncodingWithVisibilityError::UnsupportedApiRequest)?;

                    section_builder.add_de(&service_info_de)?;
                    section_builder.add_to_advertisement::<C>();

                    let adv = builder.into_advertisement();
                    if adv.as_slice().len() > WAKEUP_ADV_MAX_LEN {
                        return Err(EncodingWithVisibilityError::from(
                            AddDataElementError::InsufficientSpace,
                        ));
                    }
                    results.push(AdvertisementServiceData {
                        data: adv.as_slice().to_vec(),
                        failed_sections: None,
                    });
                } else {
                    return Err(EncodingWithVisibilityError::from(e));
                }
            }
        }

        if results.is_empty() {
            return Err(EncodingWithVisibilityError::UnsupportedApiRequest);
        }

        Ok(results)
    }

    pub(crate) fn encode_migration_session_id_internal(
        &self,
        session_id: [u8; 7],
    ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
        let mut builder = AdvBuilder::new_unsalted(default_vec_buffer());
        let mut section_builder = builder.section_builder(UnencryptedSectionEncoder)?;
        let mut broadcast_session_id = up_adv::ArrayVec::new();
        broadcast_session_id.extend_from_slice(&session_id);
        let broadcast_session_id_de = BroadcastSessionIdDataElement::from(broadcast_session_id);
        section_builder.add_de(&broadcast_session_id_de)?;
        section_builder.add_to_advertisement::<C>();
        let adv = builder.into_advertisement();

        Ok(AdvertisementServiceData { data: adv.as_slice().to_vec(), failed_sections: None })
    }
}
