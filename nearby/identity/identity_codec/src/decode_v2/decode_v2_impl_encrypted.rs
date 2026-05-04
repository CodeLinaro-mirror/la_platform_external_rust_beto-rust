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
use credential_proto::proto::DeviceIdentityMetaData;
use identity_manager::credentials::lazy_book::LazyDiscoveryCredentialBook;
use identity_manager::credentials::EncryptedMetadata;
use identity_manager::types::IdentityHandle;
use protobuf::Parse;
use std::collections::HashMap;
use up_adv::credential::book::{ChainedCredentialBook, PrecalculatedOwnedCredentialBookWithId};
use up_adv::credential::matched::MatchedMetadataDecryptionError;

impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C> {
    pub(crate) fn decode_v2(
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
            DeserializedAdvertisement::V0(_) => {
                Err(DecodingWithVisibilityError::InvalidAdvertisementFormat(
                    "V0 not supported in V2 decoding".to_string(),
                ))
            }
            DeserializedAdvertisement::V1(adv_contents) => self.decode_v1_encrypted(adv_contents),
        }
    }

    fn decode_v1_encrypted(
        &self,
        adv_contents: V1AdvertisementContents<EncryptedMetadata>,
    ) -> Result<DecodingResult, DecodingWithVisibilityError> {
        if let Some(wakeup_res) = self.decode_wakeup(&adv_contents)? {
            return Ok(wakeup_res);
        }

        let has_undecrypted_sections = adv_contents.invalid_sections_count() > 0;

        let mut merged_service_info = HashMap::new();
        let mut best_scope: Option<VisibilityScope> = None;
        let mut device_unique_id: Option<DeviceUniqueId> = None;
        let mut decoded_device_info: Option<DecodedDeviceInfo> = None;
        let mut connectivity_config: Option<ConnectivityConfig> = None;
        let mut identity_handle: Option<IdentityHandle> = None;
        let lost_visibilities = HashSet::new();

        for section in adv_contents.sections() {
            match section {
                V1DeserializedSection::Plaintext(p) => {
                    let parsed_de = self.parse_data_elements(p.iter_data_elements())?;

                    for (k, v) in parsed_de.service_info_map {
                        let _ = merged_service_info.insert(k, v);
                    }

                    let scope = VisibilityScope::Everyone;
                    let is_better = match best_scope {
                        None => true,
                        Some(b_scope) => scope < b_scope,
                    };

                    if is_better {
                        best_scope = Some(scope);
                        if let Some(id) = parsed_de.broadcast_session_id {
                            device_unique_id = Some(DeviceUniqueId::Public(id));
                        }
                        decoded_device_info = Some(DecodedDeviceInfo {
                            device_name: DeviceName::new(
                                parsed_de.device_name,
                                parsed_de.is_name_truncated,
                            ),
                            device_image_url: None,
                            form_factor: parsed_de.form_factor,
                        });
                        connectivity_config = Some(parsed_de.connectivity_config);
                        identity_handle = None;
                    }
                }
                V1DeserializedSection::Decrypted(d) => {
                    let parsed_de = self.parse_data_elements(d.contents().iter_data_elements())?;

                    for (k, v) in parsed_de.service_info_map {
                        let _ = merged_service_info.insert(k, v);
                    }

                    let id = d.matched_credential().id();
                    let handle = self
                        .identity_manager
                        .get_identity_handle_from_id(id)
                        .ok_or(DecodingWithVisibilityError::InvalidPublicV1Frame)?;

                    let scope = handle.visibility_scope;

                    if scope == VisibilityScope::Contacts {
                        self.identity_manager.notify_contact_credential_used(id);
                    }

                    let is_better = match best_scope {
                        None => true,
                        Some(b_scope) => scope < b_scope,
                    };

                    if is_better {
                        best_scope = Some(scope);
                        let decrypted_metadata =
                            d.decrypt_metadata::<C>().map_err(|err| match err {
                                MatchedMetadataDecryptionError::RetrievalFailed(source_err) => {
                                    DecodingWithVisibilityError::MetadataRetrievalFailed(format!(
                                        "{source_err:?}"
                                    ))
                                }
                                MatchedMetadataDecryptionError::DecryptionFailed => {
                                    DecodingWithVisibilityError::MetadataDecryptionFailed
                                }
                            })?;

                        let decoded_metadata = DeviceIdentityMetaData::parse(&decrypted_metadata)?;
                        let device_name = decoded_metadata.device_name().to_string();
                        let form_factor =
                            credential_proto::proto_to_device_type(decoded_metadata.device_type());

                        device_unique_id = if scope == VisibilityScope::SelfScope {
                            Some(DeviceUniqueId::Stable(decoded_metadata.device_id().try_into()?))
                        } else if let Some(sid) = parsed_de.broadcast_session_id {
                            Some(DeviceUniqueId::Public(sid))
                        } else {
                            return Err(DecodingWithVisibilityError::MissingBroadcastSessionId);
                        };

                        decoded_device_info = Some(DecodedDeviceInfo {
                            device_name: DeviceName::new(device_name, parsed_de.is_name_truncated),
                            device_image_url: None,
                            form_factor,
                        });

                        connectivity_config = Some(parsed_de.connectivity_config);
                        identity_handle = Some(handle);
                    }
                }
            }
        }

        if let (Some(unique_id), Some(scope), Some(info), Some(conn)) =
            (device_unique_id, best_scope, decoded_device_info, connectivity_config)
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
        } else {
            Err(DecodingWithVisibilityError::InvalidAdvertisementFormat(
                "No valid sections decoded".to_string(),
            ))
        }
    }
}
