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

use crate::api::{
    Codec, ConnectivityConfig, CredentialScope, DecodingResult, FixedIdentityHash, SectionEncoding,
};
use crate::errors::{DecodingWithVisibilityError, EncodingWithVisibilityError};
use crate::types::AdvertisementServiceData;
use async_trait::async_trait;
use crypto_provider::{hkdf::Hkdf, CryptoProvider, CryptoRng};
use identity_manager::{
    api::IdentityManager,
    errors::IdentityManagerError,
    types::{
        BackgroundVisibilityChangedReceiver, BroadcastSessionId,
        DiscoveryCredentialsChangesReceiver, IdentityHandle, StableDeviceId,
        BROADCAST_SESSION_HASH_SIZE,
    },
};
use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::sync::{Arc, RwLock};
use unified_protocol_common::{ServiceId, VisibilityScope};

pub(crate) struct CodecImpl<C: CryptoProvider> {
    pub(crate) identity_manager: Arc<dyn IdentityManager>,
    #[allow(dead_code)]
    pub(crate) active_service_ids: RwLock<HashSet<ServiceId>>,
    crypto_provider: PhantomData<C>,
}

impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C> {
    pub(crate) fn new(identity_manager: Arc<dyn IdentityManager>) -> Self {
        Self {
            identity_manager,
            active_service_ids: RwLock::new(HashSet::new()),
            crypto_provider: PhantomData,
        }
    }
}

fn preprocess_sections(
    is_background_visibility_enabled: bool,
    sections: HashMap<CredentialScope, SectionEncoding>,
) -> (HashMap<CredentialScope, SectionEncoding>, HashMap<VisibilityScope, SectionEncoding>) {
    let mut sections_to_encode = HashMap::new();
    let mut failed_sections = HashMap::new();

    if let Some(everyone_encoding) =
        sections.get(&CredentialScope::Identity(VisibilityScope::Everyone))
    {
        match everyone_encoding {
            SectionEncoding::Normal { service_info_map: everyone_map } => {
                if is_background_visibility_enabled {
                    let _ = sections_to_encode.insert(
                        CredentialScope::Identity(VisibilityScope::Everyone),
                        everyone_encoding.clone(),
                    );
                    let mut contacts_map = everyone_map.clone();

                    if let Some(SectionEncoding::Normal { service_info_map: input_contacts_map }) =
                        sections.get(&CredentialScope::Identity(VisibilityScope::Contacts))
                    {
                        for (k, v) in input_contacts_map {
                            let _ = contacts_map.insert(*k, v.clone());
                        }
                    }
                    let _ = sections_to_encode.insert(
                        CredentialScope::Identity(VisibilityScope::Contacts),
                        SectionEncoding::Normal { service_info_map: contacts_map },
                    );

                    for (scope, encoding) in sections {
                        if scope != CredentialScope::Identity(VisibilityScope::Everyone)
                            && scope != CredentialScope::Identity(VisibilityScope::Contacts)
                        {
                            let _ = sections_to_encode.insert(scope, encoding);
                        }
                    }
                } else {
                    let _ = sections_to_encode.insert(
                        CredentialScope::Identity(VisibilityScope::Everyone),
                        everyone_encoding.clone(),
                    );
                    let _ = sections_to_encode.insert(
                        CredentialScope::Identity(VisibilityScope::Contacts),
                        SectionEncoding::Normal { service_info_map: everyone_map.clone() },
                    );

                    for (scope, encoding) in sections {
                        if scope != CredentialScope::Identity(VisibilityScope::Everyone) {
                            match scope {
                                CredentialScope::Identity(s) => {
                                    if let SectionEncoding::OnLost = encoding {
                                        let _ = sections_to_encode.insert(scope, encoding);
                                    } else {
                                        let _ = failed_sections.insert(s, encoding);
                                    }
                                }
                                CredentialScope::Temporary(_) => {
                                    let _ = sections_to_encode.insert(scope, encoding);
                                }
                            }
                        }
                    }
                }
            }
            SectionEncoding::OnLost => {
                if is_background_visibility_enabled {
                    sections_to_encode = sections;
                } else {
                    let _ = sections_to_encode.insert(
                        CredentialScope::Identity(VisibilityScope::Everyone),
                        everyone_encoding.clone(),
                    );
                    for (scope, encoding) in sections {
                        if scope != CredentialScope::Identity(VisibilityScope::Everyone) {
                            match scope {
                                CredentialScope::Identity(s) => {
                                    if let SectionEncoding::OnLost = encoding {
                                        let _ = sections_to_encode.insert(scope, encoding);
                                    } else {
                                        let _ = failed_sections.insert(s, encoding);
                                    }
                                }
                                CredentialScope::Temporary(_) => {
                                    let _ = sections_to_encode.insert(scope, encoding);
                                }
                            }
                        }
                    }
                }
            }
        }
    } else if is_background_visibility_enabled {
        sections_to_encode = sections;
    } else {
        for (scope, encoding) in sections {
            match scope {
                CredentialScope::Identity(s) => {
                    if let SectionEncoding::OnLost = encoding {
                        let _ = sections_to_encode.insert(scope, encoding);
                    } else {
                        let _ = failed_sections.insert(s, encoding);
                    }
                }
                CredentialScope::Temporary(_) => {
                    let _ = sections_to_encode.insert(scope, encoding);
                }
            }
        }
    }

    (sections_to_encode, failed_sections)
}

#[async_trait]
impl<C: CryptoProvider + Send + Sync + 'static> Codec for CodecImpl<C>
where
    C::CryptoRng: CryptoRng,
{
    fn encode(
        &self,
        sections: HashMap<CredentialScope, SectionEncoding>,
        short_format: bool,
        connectivity_config: ConnectivityConfig,
    ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
        let is_background_visibility_enabled = self
            .identity_manager
            .get_settings()
            .map(|s| s.is_background_visibility_enabled)
            .unwrap_or(false);

        let input_keys: Vec<CredentialScope> = sections.keys().cloned().collect();

        let (sections_to_encode, failed_sections) =
            preprocess_sections(is_background_visibility_enabled, sections);

        if sections_to_encode.is_empty() {
            return Ok(AdvertisementServiceData {
                data: vec![],
                failed_sections: Some(failed_sections),
            });
        }

        let mut res =
            self.encode_advertisement(sections_to_encode, short_format, connectivity_config)?;

        if let Some(mut existing_failed) = res.failed_sections {
            for (k, v) in failed_sections {
                let _ = existing_failed.insert(k, v);
            }
            res.failed_sections = Some(existing_failed);
        } else if !failed_sections.is_empty() {
            res.failed_sections = Some(failed_sections);
        }

        if let Some(ref mut failed) = res.failed_sections {
            failed.retain(|k, _| {
                input_keys.iter().any(|input_key| match input_key {
                    CredentialScope::Identity(vs) => vs == k,
                    CredentialScope::Temporary(handle) => &handle.visibility_scope == k,
                })
            });
        }

        Ok(res)
    }

    fn decode(&self, data: &[u8]) -> Result<DecodingResult, DecodingWithVisibilityError> {
        self.decode_advertisement(data)
    }

    fn encode_wakeup(
        &self,
        visibility_scope: VisibilityScope,
        service_id: ServiceId,
    ) -> Result<Vec<AdvertisementServiceData>, EncodingWithVisibilityError> {
        let is_background_visibility_enabled = self
            .identity_manager
            .get_settings()
            .map(|s| s.is_background_visibility_enabled)
            .unwrap_or(false);
        if !is_background_visibility_enabled {
            return Err(EncodingWithVisibilityError::UnsupportedApiRequest);
        }
        self.encode_wakeup_internal(visibility_scope, service_id)
    }

    fn is_decoded_device_valid(&self, identity_handle: IdentityHandle) -> bool {
        self.identity_manager
            .get_identity_handle_from_id(identity_handle.credential_id)
            .map(|h| h == identity_handle)
            .unwrap_or(false)
    }

    fn is_the_same_device(
        &self,
        stable_id: StableDeviceId,
        broadcast_session_id: BroadcastSessionId,
    ) -> bool {
        let salt = broadcast_session_id.salt();
        let id_hash = broadcast_session_id.hash();

        let mut derived_hash = [0u8; BROADCAST_SESSION_HASH_SIZE];
        let hkdf = C::HkdfSha256::new(Some(&salt), &stable_id.0);
        // TODO: Add info label for domain separation according to protocol specification.
        if hkdf.expand(&[], &mut derived_hash).is_ok() {
            return derived_hash == id_hash;
        }
        false
    }

    async fn broadcast_credentials_changed(&self) -> Result<VisibilityScope, IdentityManagerError> {
        self.identity_manager.broadcast_credentials_changed().await
    }

    fn subscribe_to_discovery_credentials_changes(&self) -> DiscoveryCredentialsChangesReceiver {
        self.identity_manager.subscribe_to_discovery_credentials_changes()
    }

    fn subscribe_to_background_visibility_changes(&self) -> BackgroundVisibilityChangedReceiver {
        self.identity_manager.subscribe_to_background_visibility_changes()
    }
    fn rotate_broadcast_session_id(&self) {
        self.identity_manager.rotate_broadcast_session_id()
    }

    fn local_broadcast_session_id(&self) -> BroadcastSessionId {
        self.identity_manager.local_broadcast_session_id()
    }

    fn set_active_service_ids(&self, active_service_ids: HashSet<ServiceId>) {
        if let Ok(mut ids) = self.active_service_ids.write() {
            *ids = active_service_ids;
        }
    }

    fn get_fixed_identity_hashes(
        &self,
        service_ids: Vec<ServiceId>,
        time_slots: Vec<u64>,
    ) -> Vec<FixedIdentityHash> {
        CodecImpl::get_fixed_identity_hashes(self, service_ids, time_slots)
    }

    fn encode_oob_payload(&self) -> Result<(String, IdentityHandle), EncodingWithVisibilityError> {
        self.encode_oob_payload_internal()
    }

    fn decode_oob_payload(
        &self,
        payload: &str,
    ) -> Result<IdentityHandle, DecodingWithVisibilityError> {
        self.decode_oob_payload_internal(payload)
    }

    fn encode_migration_session_id(
        &self,
        session_id: [u8; 7],
    ) -> Result<AdvertisementServiceData, EncodingWithVisibilityError> {
        self.encode_migration_session_id_internal(session_id)
    }
}
