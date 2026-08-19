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
use crate::api::{get_closest_time_slots, FixedIdentityHash};
use credential_proto::proto::DeviceIdentityMetaData;
use identity_manager::credentials::lazy_book::LazyDiscoveryCredentialBook;
use identity_manager::credentials::EncryptedMetadata;
use identity_manager::types::{
    CredentialDomain, IdentityHandle, TempDeviceId, BROADCAST_SESSION_ID_SIZE,
    SHORT_BROADCAST_SESSION_ID_LEN,
};
#[allow(unused_imports)]
use protobuf::Parse;
use std::collections::HashMap;
use unified_protocol_common::DeviceType;
use up_adv::credential::book::{ChainedCredentialBook, PrecalculatedOwnedCredentialBookWithId};
use up_adv::credential::matched::MatchedMetadataDecryptionError;
use up_adv::v0::data_elements::saved_device_filter::DeserializedSavedDeviceFilterDE;
use up_adv::v0::de_type::DeType;
use up_adv::v0::deserialize::data_element::DeserializedDataElement;
use up_adv::v0::deserialize::{
    DecryptedSection, EncryptedFixedFormatContents, UnencryptedFixedFormatContents,
};
use up_adv::v0::hash::derive_fixed_identity_hash;

impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C> {
    pub(crate) fn decode_advertisement(
        &self,
        data: &[u8],
    ) -> Result<DecodingResult, DecodingWithVisibilityError> {
        let private_book = self.identity_manager.get_private_group_discovery_credential_book()?;
        let frequent_book =
            self.identity_manager.get_frequent_contact_discovery_credential_book()?;
        let on_demand_book =
            self.identity_manager.get_on_demand_contact_discovery_credential_book()?;

        let cred_book = ChainedCredentialBook::new(&*private_book, &*frequent_book, on_demand_book);

        let mut buffer = default_vec_buffer();
        let arena = deserialization_arena!(&mut buffer);

        // We use the concrete types for ChainedCredentialBook as in legacy.
        type Book<'a> = ChainedCredentialBook<
            &'a PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>,
            &'a PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>,
            LazyDiscoveryCredentialBook,
        >;

        match deserialize_advertisement::<Book, _, C>(arena, data, &cred_book)? {
            DeserializedAdvertisement::Standard(adv_contents) => self.decode_standard(adv_contents),
            DeserializedAdvertisement::EncryptedFixedFormat(fixed_contents) => {
                self.decode_encrypted_fixed_format(fixed_contents)
            }
            DeserializedAdvertisement::UnencryptedFixedFormat(fixed_contents) => {
                self.decode_unencrypted_fixed_format(fixed_contents)
            }
        }
    }

    fn decode_encrypted_fixed_format(
        &self,
        fixed_contents: EncryptedFixedFormatContents<EncryptedMetadata>,
    ) -> Result<DecodingResult, DecodingWithVisibilityError> {
        let parsed_payload_res = fixed_contents.matched_credential().contents().parse_payload();

        let id = fixed_contents.matched_credential().matched_credential().id();
        let handle = self
            .identity_manager
            .get_identity_handle_from_id(id)
            .ok_or(DecodingWithVisibilityError::InvalidPublicFrame)?;

        let scope = handle.visibility_scope;

        let decrypted_metadata = fixed_contents
            .matched_credential()
            .decrypt_metadata::<C>()
            .map_err(|err| match err {
                MatchedMetadataDecryptionError::RetrievalFailed(source_err) => {
                    DecodingWithVisibilityError::MetadataRetrievalFailed(format!("{source_err:?}"))
                }
                MatchedMetadataDecryptionError::DecryptionFailed => {
                    DecodingWithVisibilityError::MetadataDecryptionFailed
                }
            })?;

        let decoded_metadata = DeviceIdentityMetaData::parse(&decrypted_metadata)?;

        let device_unique_id = if scope == VisibilityScope::SelfScope {
            DeviceUniqueId::Stable(decoded_metadata.device_id().try_into()?)
        } else {
            return Err(DecodingWithVisibilityError::MissingBroadcastSessionId);
        };

        if let Ok(parsed_payload) = parsed_payload_res {
            let mut merged_service_info = HashMap::new();
            for &sid in &parsed_payload.service_ids {
                let _ = merged_service_info.insert(ServiceId::from_u128(sid as u128), None);
            }

            let connectivity_config = ConnectivityConfig {
                l2cap_coc_psm: if parsed_payload.psm != 0 {
                    Some(parsed_payload.psm)
                } else {
                    None
                },
                wifi_aware_supported: false,
            };

            if scope == VisibilityScope::Contacts {
                self.identity_manager.notify_contact_credential_used(id);
            }

            let device_name = decoded_metadata.device_name().to_string();
            let form_factor =
                credential_proto::proto_to_device_type(decoded_metadata.device_type());

            let decoded_device_info = DecodedDeviceInfo {
                device_name: DeviceName::new(device_name, false),
                device_image_url: None,
                device_type: form_factor,
            };

            Ok(DecodingResult::Decoded {
                device_unique_id,
                visibility_scope: scope,
                decoded_device_info,
                connectivity_config,
                service_info: merged_service_info,
                identity_handle: Some(handle),
                lost_visibilities: HashSet::new(),
                has_undecrypted_sections: false,
            })
        } else {
            let mut lost_visibilities = HashSet::new();
            let _ = lost_visibilities.insert(scope);
            Ok(DecodingResult::OnLost { device_unique_id, lost_visibilities })
        }
    }

    /// Decodes a public unencrypted fixed format advertisement into a `DecodingResult`.
    fn decode_unencrypted_fixed_format(
        &self,
        unencrypted_contents: UnencryptedFixedFormatContents<'_>,
    ) -> Result<DecodingResult, DecodingWithVisibilityError> {
        // TODO: BroadcastSessionId type does not support 4-byte format yet. Pad 4-byte session_id to 5 bytes for now.
        let mut session_id_arr = [0u8; BROADCAST_SESSION_ID_SIZE];
        session_id_arr[..SHORT_BROADCAST_SESSION_ID_LEN]
            .copy_from_slice(&unencrypted_contents.session_id());
        let session_id = identity_manager::types::BroadcastSessionId::new(session_id_arr);
        let device_unique_id = DeviceUniqueId::Public(session_id);

        if unencrypted_contents.is_on_lost() {
            let mut lost_visibilities = HashSet::new();
            let _ = lost_visibilities.insert(VisibilityScope::Everyone);
            return Ok(DecodingResult::OnLost { device_unique_id, lost_visibilities });
        }

        let mut service_info = HashMap::new();
        let _ = service_info
            .insert(ServiceId::from_u128(unencrypted_contents.service_id() as u128), None);

        let connectivity_config = ConnectivityConfig {
            l2cap_coc_psm: if unencrypted_contents.psm() != 0 {
                Some(unencrypted_contents.psm())
            } else {
                None
            },
            wifi_aware_supported: false,
        };

        let decoded_device_info = DecodedDeviceInfo {
            device_name: DeviceName::new(
                unencrypted_contents.device_name().to_string(),
                unencrypted_contents.is_name_truncated(),
            ),
            device_image_url: None,
            device_type: unencrypted_contents.device_type(),
        };

        Ok(DecodingResult::Decoded {
            device_unique_id,
            visibility_scope: VisibilityScope::Everyone,
            decoded_device_info,
            connectivity_config,
            service_info,
            identity_handle: None,
            lost_visibilities: HashSet::new(),
            has_undecrypted_sections: false,
        })
    }

    fn decode_standard(
        &self,
        adv_contents: AdvertisementContents<EncryptedMetadata>,
    ) -> Result<DecodingResult, DecodingWithVisibilityError> {
        if let Some(wakeup_res) = self.decode_wakeup(&adv_contents)? {
            return Ok(wakeup_res);
        }

        if let Some(migration_res) = self.decode_migration_session_id(&adv_contents)? {
            return Ok(migration_res);
        }

        let has_undecrypted_sections = adv_contents.invalid_sections_count() > 0;

        let mut merged_service_info = HashMap::new();
        let mut best_scope: Option<VisibilityScope> = None;
        let mut device_unique_id: Option<DeviceUniqueId> = None;
        let mut decoded_device_info: Option<DecodedDeviceInfo> = None;
        let mut connectivity_config: Option<ConnectivityConfig> = None;
        let mut identity_handle: Option<IdentityHandle> = None;
        let mut lost_visibilities = HashSet::new();

        let mut saved_device_filters = Vec::new();

        for section in adv_contents.sections() {
            if let DeserializedSection::Plaintext(p) = section {
                let parsed_de = self.parse_data_elements(p.iter_data_elements())?;

                for (k, v) in parsed_de.service_info_map {
                    let _ = merged_service_info.insert(k, v);
                }

                if let Some(id) = parsed_de.broadcast_session_id {
                    device_unique_id = Some(DeviceUniqueId::Public(id));
                }

                if connectivity_config.is_none() {
                    connectivity_config = Some(parsed_de.connectivity_config);
                }

                for de_res in p.iter_data_elements() {
                    let de = de_res?;
                    if de.de_type() == DeType::const_from(0x0C) {
                        let filter = DeserializedSavedDeviceFilterDE::try_deserialize(
                            de.salt().as_ref(),
                            de.contents(),
                        )?;
                        saved_device_filters.push(filter);
                    }
                }
            }
        }

        let has_decrypted_sections =
            adv_contents.sections().any(|s| matches!(s, DeserializedSection::Decrypted(_)));

        // If the advertisement's encrypted sections could not be decrypted (e.g. because we do not
        // have the peer's contact credentials), but the advertisement contains a "saved device filter"
        // in its plaintext sections, we attempt to match the filter against our saved device records.
        // This allows identifying saved devices (for which we store a public key) even if we cannot
        // decrypt the advertisement.
        if !has_decrypted_sections && !saved_device_filters.is_empty() {
            let records_res =
                self.identity_manager.get_saved_device_records(&VisibilityScope::Contacts);
            if let Ok(records) = records_res {
                let mut candidate_service_ids = std::collections::HashSet::new();
                for &sid in merged_service_info.keys() {
                    let _ = candidate_service_ids.insert(sid);
                }
                if let Ok(active_ids) = self.active_service_ids.read() {
                    for &sid in active_ids.iter() {
                        let _ = candidate_service_ids.insert(sid);
                    }
                }
                for record in records {
                    let mut matched_sids = std::collections::HashMap::new();
                    for &service_id in &candidate_service_ids {
                        for filter in &saved_device_filters {
                            let matches = filter
                                .contains_key::<C>(&record.peer_public_key, service_id.as_u128());
                            if matches {
                                let _ = matched_sids.insert(service_id, None);
                            }
                        }
                    }

                    if !matched_sids.is_empty() {
                        let id = record.record_id;
                        let handle = self
                            .identity_manager
                            .get_identity_handle_from_id(id)
                            .ok_or(DecodingWithVisibilityError::InvalidPublicFrame)?;

                        self.identity_manager.notify_contact_credential_used(id);

                        let (device_name, device_type) = if let Some(meta) = &record.peer_metadata {
                            (
                                meta.device_name().to_string(),
                                credential_proto::proto_to_device_type(meta.device_type()),
                            )
                        } else {
                            ("".to_string(), DeviceType::Unknown)
                        };

                        let decoded_device_info = DecodedDeviceInfo {
                            device_name: DeviceName::new(device_name, false),
                            device_image_url: None,
                            device_type,
                        };

                        for (k, v) in matched_sids {
                            let _ = merged_service_info.insert(k, v);
                        }

                        return Ok(DecodingResult::Decoded {
                            device_unique_id: device_unique_id
                                .ok_or(DecodingWithVisibilityError::MissingBroadcastSessionId)?,
                            visibility_scope: VisibilityScope::Contacts,
                            decoded_device_info,
                            connectivity_config: connectivity_config.unwrap_or_default(),
                            service_info: merged_service_info,
                            identity_handle: Some(handle),
                            lost_visibilities,
                            has_undecrypted_sections,
                        });
                    }
                }
            }
        }

        for section in adv_contents.sections() {
            match section {
                DeserializedSection::Plaintext(p) => {
                    let parsed_de = self.parse_data_elements(p.iter_data_elements())?;
                    let scope = VisibilityScope::Everyone;
                    let is_on_lost = self.is_section_on_lost(&parsed_de);

                    if is_on_lost {
                        let _ = lost_visibilities.insert(scope);
                    }

                    let is_better = match best_scope {
                        None => true,
                        Some(b_scope) => scope < b_scope,
                    };

                    if is_better {
                        best_scope = Some(scope);
                        if let Some(id) = parsed_de.broadcast_session_id {
                            device_unique_id = Some(DeviceUniqueId::Public(id));
                        }
                        if !is_on_lost {
                            decoded_device_info = Some(DecodedDeviceInfo {
                                device_name: DeviceName::new(
                                    parsed_de.device_name.clone(),
                                    parsed_de.is_name_truncated,
                                ),
                                device_image_url: None,
                                device_type: parsed_de.form_factor,
                            });
                            connectivity_config = Some(parsed_de.connectivity_config);
                            identity_handle = None;
                        }
                    }
                }
                DeserializedSection::Decrypted(d) => {
                    let parsed_de = self.parse_data_elements(d.contents().iter_data_elements())?;

                    let id = d.matched_credential().id();
                    let handle = self
                        .identity_manager
                        .get_identity_handle_from_id(id)
                        .ok_or(DecodingWithVisibilityError::InvalidPublicFrame)?;

                    let scope = handle.visibility_scope;
                    let is_on_lost = self.is_section_on_lost(&parsed_de);

                    if is_on_lost {
                        let _ = lost_visibilities.insert(scope);
                        let is_better = match best_scope {
                            None => true,
                            Some(b_scope) => scope < b_scope,
                        };
                        if is_better {
                            best_scope = Some(scope);
                            device_unique_id = Some(if scope == VisibilityScope::SelfScope {
                                let decoded_metadata = self.decrypt_and_parse_metadata(d)?;
                                DeviceUniqueId::Stable(decoded_metadata.device_id().try_into()?)
                            } else {
                                DeviceUniqueId::Public(parsed_de.broadcast_session_id.ok_or(
                                    DecodingWithVisibilityError::MissingBroadcastSessionId,
                                )?)
                            });
                        }
                    } else {
                        for (k, v) in parsed_de.service_info_map {
                            let _ = merged_service_info.insert(k, v);
                        }

                        if scope == VisibilityScope::Contacts {
                            self.identity_manager.notify_contact_credential_used(id);
                        }

                        let is_better = match best_scope {
                            None => true,
                            Some(b_scope) => scope < b_scope,
                        };

                        if is_better {
                            best_scope = Some(scope);
                            let decoded_metadata = self.decrypt_and_parse_metadata(d)?;
                            let mut device_name = decoded_metadata.device_name().to_string();
                            let mut form_factor = credential_proto::proto_to_device_type(
                                decoded_metadata.device_type(),
                            );

                            if handle.domain == CredentialDomain::Temporary {
                                if !parsed_de.device_name.is_empty() {
                                    device_name = parsed_de.device_name.clone();
                                }
                                if parsed_de.form_factor != DeviceType::Unknown {
                                    form_factor = parsed_de.form_factor;
                                }
                            }

                            device_unique_id = if scope == VisibilityScope::SelfScope {
                                Some(DeviceUniqueId::Stable(
                                    decoded_metadata.device_id().try_into()?,
                                ))
                            } else if let Some(sid) = parsed_de.broadcast_session_id {
                                Some(DeviceUniqueId::Public(sid))
                            } else if handle.domain == CredentialDomain::Temporary {
                                let temp_device_id =
                                    TempDeviceId::try_from(decoded_metadata.device_id())?;
                                Some(DeviceUniqueId::TempId(temp_device_id))
                            } else {
                                return Err(DecodingWithVisibilityError::MissingBroadcastSessionId);
                            };

                            decoded_device_info = Some(DecodedDeviceInfo {
                                device_name: DeviceName::new(
                                    device_name,
                                    parsed_de.is_name_truncated,
                                ),
                                device_image_url: None,
                                device_type: form_factor,
                            });

                            connectivity_config = Some(parsed_de.connectivity_config);
                            identity_handle = Some(handle);
                        }
                    }
                }
            }
        }

        if let (Some(unique_id), Some(scope), Some(info), Some(conn)) =
            (device_unique_id.clone(), best_scope, decoded_device_info, connectivity_config)
        {
            Ok(DecodingResult::Decoded {
                device_unique_id: unique_id,
                visibility_scope: scope,
                decoded_device_info: info,
                connectivity_config: conn,
                service_info: merged_service_info,
                identity_handle,
                lost_visibilities,
                has_undecrypted_sections,
            })
        } else if let (Some(unique_id), false) = (device_unique_id, lost_visibilities.is_empty()) {
            Ok(DecodingResult::OnLost { device_unique_id: unique_id, lost_visibilities })
        } else if has_undecrypted_sections {
            Ok(DecodingResult::NotDecoded)
        } else {
            Err(DecodingWithVisibilityError::InvalidAdvertisementFormat(
                "No valid sections decoded".to_string(),
            ))
        }
    }

    pub(crate) fn get_fixed_identity_hashes(
        &self,
        service_ids: Vec<ServiceId>,
        time_slots: Vec<u64>,
    ) -> Vec<FixedIdentityHash> {
        let Ok(key_seeds) = self.identity_manager.get_remote_fih_key_seeds() else {
            return Vec::new();
        };

        let mut results = Vec::new();
        for key_seed in &key_seeds {
            for service_id in &service_ids {
                let sid = service_id.as_u128();
                for &time_slot in &time_slots {
                    if let Some(fih) = derive_fixed_identity_hash::<C>(key_seed, sid, time_slot) {
                        results.push(FixedIdentityHash(fih));
                    }
                }
            }
        }
        results
    }

    fn decrypt_and_parse_metadata(
        &self,
        d: &up_adv::credential::matched::WithMatchedCredential<
            EncryptedMetadata,
            DecryptedSection<'_>,
        >,
    ) -> Result<DeviceIdentityMetaData, DecodingWithVisibilityError> {
        let decrypted_metadata = d.decrypt_metadata::<C>().map_err(|err| match err {
            MatchedMetadataDecryptionError::RetrievalFailed(source_err) => {
                DecodingWithVisibilityError::MetadataRetrievalFailed(format!("{source_err:?}"))
            }
            MatchedMetadataDecryptionError::DecryptionFailed => {
                DecodingWithVisibilityError::MetadataDecryptionFailed
            }
        })?;
        Ok(DeviceIdentityMetaData::parse(&decrypted_metadata)?)
    }

    pub(crate) fn match_fixed_identity_hash(&self, target_fih: [u8; 3]) -> Option<ServiceId> {
        let Ok(key_seeds) = self.identity_manager.get_remote_fih_key_seeds() else {
            return None;
        };

        let active_service_ids = {
            let Ok(ids) = self.active_service_ids.read() else {
                return None;
            };
            ids.clone()
        };

        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let time_slots = get_closest_time_slots(now_secs);

        for key_seed in &key_seeds {
            for service_id in &active_service_ids {
                let sid = service_id.as_u128();
                for &time_slot in &time_slots {
                    if let Some(fih) = derive_fixed_identity_hash::<C>(key_seed, sid, time_slot) {
                        if fih == target_fih {
                            return Some(*service_id);
                        }
                    }
                }
            }
        }
        None
    }
}
