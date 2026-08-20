// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::{
    credentials::{
        providers::{IdentityHandleProvider, TlsAuthProvider},
        saved_devices::SavedDevices,
    },
    errors::{AuthenticationError, CredentialsError},
    identity_storage::credentials_database::SavedDevicesDatabase,
    types::{CredentialDomain, IdentityHandle},
};
use arc_swap::ArcSwap;
use chrono::Utc;
use credential_proto::proto::{
    SavedDeviceRecord, SavedDeviceRecordBook, VisibilityScope as ProtoVisibilityScope,
};
use crypto_provider::{
    ed25519::{PrivateKey, RawPrivateKeyPermit},
    CryptoProvider, CryptoRng,
};
use keystore::KeyStore;
use std::{marker::PhantomData, sync::Arc};
use unified_protocol_common::{ProviderName, VisibilityScope};

#[derive(Clone)]
struct SavedDevice {
    id: i64,
    state: SdrState,
    visibility_scope: VisibilityScope,
    start_time_millis: i64,
    end_time_millis: i64,
}

#[derive(Clone)]
enum SdrState {
    PendingPeerKey {
        encrypted_private_key: Vec<u8>,
        signing_public_key: Vec<u8>,
    },
    Complete {
        encrypted_private_key: Vec<u8>,
        signing_public_key: Vec<u8>,
        peer_public_key: Vec<u8>,
        peer_metadata: Option<credential_proto::proto::DeviceIdentityMetaData>,
    },
}

impl SavedDevice {
    fn from_proto(proto: SavedDeviceRecord) -> Result<Self, CredentialsError> {
        let visibility_scope =
            credential_proto::proto_to_visibility_scope(proto.visibility_scope())
                .map_err(|_| CredentialsError::InvalidVisibilityScope)?;
        let state = if proto.peer_public_key().is_empty() {
            SdrState::PendingPeerKey {
                encrypted_private_key: proto.encrypted_signing_private_key().to_vec(),
                signing_public_key: proto.signing_public_key().to_vec(),
            }
        } else {
            let peer_metadata = if proto.has_peer_metadata() {
                Some(proto.peer_metadata().to_owned())
            } else {
                None
            };
            SdrState::Complete {
                encrypted_private_key: proto.encrypted_signing_private_key().to_vec(),
                signing_public_key: proto.signing_public_key().to_vec(),
                peer_public_key: proto.peer_public_key().to_vec(),
                peer_metadata,
            }
        };
        Ok(Self {
            id: proto.id(),
            state,
            visibility_scope,
            start_time_millis: proto.start_time_millis(),
            end_time_millis: proto.end_time_millis(),
        })
    }

    fn into_proto(self) -> SavedDeviceRecord {
        let mut proto = SavedDeviceRecord::new();
        proto.set_id(self.id);
        proto.set_start_time_millis(self.start_time_millis);
        proto.set_end_time_millis(self.end_time_millis);

        let visibility = match self.visibility_scope {
            VisibilityScope::SelfScope => ProtoVisibilityScope::SelfGroup,
            VisibilityScope::Family => ProtoVisibilityScope::FamilyGroup,
            VisibilityScope::Organization => ProtoVisibilityScope::OrganizationGroup,
            VisibilityScope::Contacts => ProtoVisibilityScope::ContactsGroup,
            VisibilityScope::Everyone => ProtoVisibilityScope::Everyone,
        };
        proto.set_visibility_scope(visibility);

        match self.state {
            SdrState::PendingPeerKey { encrypted_private_key, signing_public_key } => {
                proto.set_encrypted_signing_private_key(encrypted_private_key);
                proto.set_signing_public_key(signing_public_key);
            }
            SdrState::Complete {
                encrypted_private_key,
                signing_public_key,
                peer_public_key,
                peer_metadata,
            } => {
                proto.set_encrypted_signing_private_key(encrypted_private_key);
                proto.set_signing_public_key(signing_public_key);
                proto.set_peer_public_key(peer_public_key);
                if let Some(metadata) = peer_metadata {
                    proto.set_peer_metadata(metadata);
                }
            }
        }
        proto
    }
}

const MAX_SAVED_DEVICES: usize = 30;

fn limit_records(records: &mut Vec<SavedDevice>) {
    while records.len() >= MAX_SAVED_DEVICES {
        let oldest_idx = records
            .iter()
            .enumerate()
            .min_by_key(|(_, record)| record.start_time_millis)
            .map(|(idx, _)| idx);
        if let Some(idx) = oldest_idx {
            let _ = records.remove(idx);
        } else {
            break;
        }
    }
}

pub struct SavedDevicesProviderImpl<C: CryptoProvider + Sync, K: KeyStore<C>> {
    db: Arc<dyn SavedDevicesDatabase>,
    keystore: K,
    cache: ArcSwap<Vec<SavedDevice>>,
    _crypto: PhantomData<C>,
}

impl<C: CryptoProvider + Sync, K: KeyStore<C>> SavedDevicesProviderImpl<C, K> {
    pub fn new(db: Arc<dyn SavedDevicesDatabase>, keystore: K) -> Self {
        let book = db.get_saved_device_records().unwrap_or_default();
        let mut records = Vec::new();
        for records_list in book.saved_device_records().values() {
            for r in records_list.records().iter() {
                if let Ok(sd) = SavedDevice::from_proto(r.to_owned()) {
                    records.push(sd);
                }
            }
        }
        Self { db, keystore, cache: ArcSwap::new(Arc::new(records)), _crypto: PhantomData }
    }

    fn get_cached_records(&self) -> Arc<Vec<SavedDevice>> {
        self.cache.load_full()
    }

    fn update_records(&self, records: Vec<SavedDevice>) -> Result<(), CredentialsError> {
        let mut book = SavedDeviceRecordBook::new();
        for r in records.clone() {
            let scope_val = match r.visibility_scope {
                VisibilityScope::SelfScope => ProtoVisibilityScope::SelfGroup,
                VisibilityScope::Family => ProtoVisibilityScope::FamilyGroup,
                VisibilityScope::Organization => ProtoVisibilityScope::OrganizationGroup,
                VisibilityScope::Contacts => ProtoVisibilityScope::ContactsGroup,
                VisibilityScope::Everyone => ProtoVisibilityScope::Everyone,
            };
            let scope_i32 = i32::from(scope_val);
            if book.saved_device_records_mut().get(scope_i32).is_none() {
                let _ = book
                    .saved_device_records_mut()
                    .insert(scope_i32, credential_proto::proto::SavedDeviceRecords::new());
            }
            if let Some(mut records_list) = book.saved_device_records_mut().get_mut(scope_i32) {
                records_list.records_mut().push(r.into_proto());
            }
        }
        self.db.insert_saved_device_records(book).map_err(|_| {
            CredentialsError::StorageError(storage::StorageError::FileBasedStorageError(
                "db insert failure".to_string(),
            ))
        })?;
        self.cache.store(Arc::new(records));
        Ok(())
    }
}

impl<C: CryptoProvider + Sync, K: KeyStore<C>> SavedDevices for SavedDevicesProviderImpl<C, K> {
    fn generate_saved_device_record(
        &self,
        visibility_scope: VisibilityScope,
    ) -> Result<(IdentityHandle, Vec<u8>), CredentialsError> {
        let private_key = PrivateKey::generate::<C::Ed25519>();
        let public_key = private_key.derive_public_key::<C::Ed25519>();
        let permit = RawPrivateKeyPermit::default();
        let raw_private_key = private_key.raw_private_key(&permit);
        let encrypted_private_key = self.keystore.encrypt(&raw_private_key).map_err(|_| {
            CredentialsError::StorageError(storage::StorageError::FileBasedStorageError(
                "keystore encrypt failure".to_string(),
            ))
        })?;

        let mut rng = C::CryptoRng::new();
        let mut id_bytes = [0u8; 8];
        rng.fill(&mut id_bytes);
        let id = i64::from_le_bytes(id_bytes);

        let mut records = (*self.get_cached_records()).clone();

        limit_records(&mut records);

        let start_time = Utc::now().timestamp_millis();
        let record = SavedDevice {
            id,
            state: SdrState::PendingPeerKey {
                encrypted_private_key,
                signing_public_key: public_key.clone().into_bytes().to_vec(),
            },
            visibility_scope,
            start_time_millis: start_time,
            end_time_millis: start_time + 3_600_000, // 1 hour for pending
        };

        records.push(record);
        self.update_records(records)?;

        let handle = IdentityHandle::new_with_domain(
            id,
            visibility_scope,
            CredentialDomain::SavedDevice,
            false,
        );

        Ok((handle, public_key.into_bytes().to_vec()))
    }

    fn generate_saved_device_record_with_peer_rpk(
        &self,
        peer_public_key: &[u8],
        visibility_scope: VisibilityScope,
    ) -> Result<Vec<u8>, CredentialsError> {
        let private_key = PrivateKey::generate::<C::Ed25519>();
        let public_key = private_key.derive_public_key::<C::Ed25519>();
        let permit = RawPrivateKeyPermit::default();
        let raw_private_key = private_key.raw_private_key(&permit);
        let encrypted_private_key = self.keystore.encrypt(&raw_private_key).map_err(|_| {
            CredentialsError::StorageError(storage::StorageError::FileBasedStorageError(
                "keystore encrypt failure".to_string(),
            ))
        })?;

        let mut rng = C::CryptoRng::new();
        let mut id_bytes = [0u8; 8];
        rng.fill(&mut id_bytes);
        let id = i64::from_le_bytes(id_bytes);

        let mut records = (*self.get_cached_records()).clone();

        limit_records(&mut records);

        let start_time = Utc::now().timestamp_millis();
        let record = SavedDevice {
            id,
            state: SdrState::Complete {
                encrypted_private_key,
                signing_public_key: public_key.clone().into_bytes().to_vec(),
                peer_public_key: peer_public_key.to_vec(),
                peer_metadata: None,
            },
            visibility_scope,
            start_time_millis: start_time,
            end_time_millis: start_time + 15_552_000_000, // 180 days for complete
        };

        records.push(record);
        self.update_records(records)?;

        Ok(public_key.into_bytes().to_vec())
    }

    fn attach_public_key(
        &self,
        handle: &IdentityHandle,
        public_key: &[u8],
    ) -> Result<(), AuthenticationError> {
        if handle.domain != CredentialDomain::SavedDevice {
            return Err(AuthenticationError::AuthenticationSystemInternalError);
        }
        let mut records = (*self.get_cached_records()).clone();

        let mut found = false;
        for record in &mut records {
            if record.id == handle.credential_id {
                match &record.state {
                    SdrState::PendingPeerKey { encrypted_private_key, signing_public_key } => {
                        record.state = SdrState::Complete {
                            encrypted_private_key: encrypted_private_key.clone(),
                            signing_public_key: signing_public_key.clone(),
                            peer_public_key: public_key.to_vec(),
                            peer_metadata: None,
                        };
                        let start_time = Utc::now().timestamp_millis();
                        record.start_time_millis = start_time;
                        record.end_time_millis = start_time + 15_552_000_000; // Extend to 180 days
                        found = true;
                    }
                    SdrState::Complete { .. } => {
                        return Err(AuthenticationError::AuthenticationSystemInternalError);
                    }
                }
                break;
            }
        }
        if found {
            self.update_records(records)
                .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;
            Ok(())
        } else {
            Err(AuthenticationError::FilterMatchFailed)
        }
    }

    fn sign(
        &self,
        handle: &IdentityHandle,
        data: &[u8],
    ) -> Result<Vec<u8>, crate::errors::AuthenticationError> {
        if handle.domain != CredentialDomain::SavedDevice {
            return Err(AuthenticationError::AuthenticationSystemInternalError);
        }
        let records = self.get_cached_records();
        for record in records.iter() {
            if record.id == handle.credential_id {
                let encrypted_key = match &record.state {
                    SdrState::PendingPeerKey { encrypted_private_key, .. } => encrypted_private_key,
                    SdrState::Complete { encrypted_private_key, .. } => encrypted_private_key,
                };
                let decrypted_bytes = self
                    .keystore
                    .decrypt(encrypted_key)
                    .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;
                let permit = RawPrivateKeyPermit::default();
                let private_key = PrivateKey::from_raw_private_key(
                    decrypted_bytes
                        .try_into()
                        .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?,
                    &permit,
                );
                let signature = private_key.sign::<C::Ed25519>(data);
                return Ok(signature.to_bytes().to_vec());
            }
        }
        Err(AuthenticationError::FilterMatchFailed)
    }

    fn get_active_saved_device_records(
        &self,
    ) -> Result<Vec<crate::types::SavedDeviceRecord>, CredentialsError> {
        let records = self.get_cached_records();
        let now = Utc::now().timestamp_millis();
        let mut results = Vec::new();
        for record in records.iter() {
            if now >= record.start_time_millis && now < record.end_time_millis {
                if let SdrState::Complete { peer_public_key, peer_metadata, .. } = &record.state {
                    results.push(crate::types::SavedDeviceRecord {
                        record_id: record.id,
                        peer_public_key: peer_public_key.clone(),
                        peer_metadata: peer_metadata.clone(),
                    });
                }
            }
        }
        Ok(results)
    }
}

impl<C: CryptoProvider + Sync, K: KeyStore<C>> TlsAuthProvider for SavedDevicesProviderImpl<C, K> {
    fn get_identity_public_key(
        &self,
        handle: &IdentityHandle,
    ) -> Result<Vec<u8>, AuthenticationError> {
        if handle.domain != CredentialDomain::SavedDevice {
            return Err(AuthenticationError::AuthenticationSystemInternalError);
        }
        let records = self.get_cached_records();
        for record in records.iter() {
            if record.id == handle.credential_id {
                if let SdrState::Complete { peer_public_key, .. } = &record.state {
                    return Ok(peer_public_key.clone());
                } else {
                    return Err(AuthenticationError::FilterMatchFailed);
                }
            }
        }
        Err(AuthenticationError::FilterMatchFailed)
    }

    fn get_active_local_identities(
        &self,
    ) -> Result<Vec<(IdentityHandle, Vec<u8>)>, CredentialsError> {
        let records = self.get_cached_records();
        let now = Utc::now().timestamp_millis();
        let mut results = Vec::new();
        for record in records.iter() {
            if now >= record.start_time_millis && now < record.end_time_millis {
                let public_key = match &record.state {
                    SdrState::PendingPeerKey { signing_public_key, .. } => signing_public_key,
                    SdrState::Complete { signing_public_key, .. } => signing_public_key,
                };
                let handle = IdentityHandle::new_with_domain(
                    record.id,
                    record.visibility_scope,
                    CredentialDomain::SavedDevice,
                    false,
                );
                results.push((handle, public_key.clone()));
            }
        }
        Ok(results)
    }

    fn get_active_remote_identities(
        &self,
        _provider_name: &ProviderName,
    ) -> Result<Vec<(IdentityHandle, Vec<u8>, i64)>, CredentialsError> {
        let records = self.get_cached_records();
        let now = Utc::now().timestamp_millis();
        let mut results = Vec::new();
        for record in records.iter() {
            if now >= record.start_time_millis && now < record.end_time_millis {
                if let SdrState::Complete { peer_public_key, .. } = &record.state {
                    let handle = IdentityHandle::new_with_domain(
                        record.id,
                        record.visibility_scope,
                        CredentialDomain::SavedDevice,
                        false,
                    );
                    results.push((handle, peer_public_key.clone(), record.end_time_millis));
                }
            }
        }
        Ok(results)
    }

    fn get_active_local_public_key(
        &self,
        _provider_name: &ProviderName,
        visibility_scope: VisibilityScope,
    ) -> Result<Vec<u8>, CredentialsError> {
        let identities = self.get_active_local_identities()?;
        for (handle, public_key) in identities {
            if handle.visibility_scope == visibility_scope {
                return Ok(public_key);
            }
        }
        Err(CredentialsError::CredentialNotFound)
    }
}

impl<C: CryptoProvider + Sync, K: KeyStore<C>> IdentityHandleProvider
    for SavedDevicesProviderImpl<C, K>
{
    fn get_identity_handle_from_id(&self, id: i64) -> Option<IdentityHandle> {
        let records = self.get_cached_records();
        records.iter().find(|r| r.id == id).map(|r| {
            let now = Utc::now().timestamp_millis();
            let thirty_days_ms = 30 * 24 * 60 * 60 * 1000;
            let is_eligible_for_sdr_upgrade = r.end_time_millis - now < thirty_days_ms;
            IdentityHandle::new_with_domain(
                r.id,
                r.visibility_scope,
                CredentialDomain::SavedDevice,
                is_eligible_for_sdr_upgrade,
            )
        })
    }
}
