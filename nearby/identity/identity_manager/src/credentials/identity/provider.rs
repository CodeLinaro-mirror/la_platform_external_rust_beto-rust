// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

pub(crate) const EXPECTED_NUM_LOCAL_CREDENTIALS: usize = 6;
use crate::credentials::{
    identity::{CredentialUpdateTrigger, IdentityCredential},
    providers::{
        AuthMaterials, CredentialProvider, IdentityCredentialProvider, IdentityHandleProvider,
        TlsAuthProvider,
    },
    utils::credentials::{
        are_broadcast_credentials_valid, create_credential_pair, find_active_credential,
        is_active_credential, is_expired_credential, replace_credential_encrypted_metadata,
    },
};
use crate::credentials::{lazy_book::LazyDiscoveryCredentialBook, EncryptedMetadata, KEY_SEED_LEN};
use crate::errors::{AuthenticationError, CredentialsError};
use crate::identity_storage::DEVICE_ID_LENGTH;
use crate::identity_storage::{
    credentials_database::CredentialsDatabase, IdentityManagerPreferences,
};
use crate::types::{CredentialDomain, CredentialDomainKind, IdentityHandle};
use crate::IDENTITY_TAG;
use arc_swap::ArcSwap;
use chrono::{TimeZone as _, Utc};
use credential_proto::proto::{
    BroadcastCredential, BroadcastCredentialView, DeviceIdentityMetaData, DeviceType,
    DiscoveryCredential, InstanceType, LocalCredentialBook, RemoteCredentialBook,
    VisibilityScope as ProtoVisibilityScope,
};
use crypto_provider::{CryptoProvider, CryptoRng};
use ldt_np_adv::{V0IdentityToken, V0Salt, V0_IDENTITY_TOKEN_LEN};
use protobuf::Enum as _;
use protobuf::{Parse as _, Serialize as _};
use std::cmp::max;
use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::sync::{Arc, RwLock};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use unified_protocol_common::{ProviderName, VisibilityScope};
use up_adv::credential::{
    fixed::FixedBroadcastCredential, standard::BroadcastCredential as StandardBroadcastCredential,
};
use up_adv::v0::identity_hint::IdentityHint;
use up_adv::v0::{IdentityToken, IDENTITY_TOKEN_LEN};

const MAX_NUM_SALTS: usize = 32768;
const MAX_NUM_RETRIES: usize = 256;
const V0_SALT_LEN: usize = 2;
const MAX_CACHED_CONTACT_CREDENTIALS: usize = 100;

#[derive(Clone)]
struct IdentityCredentialInner {
    broadcast_credentials: HashMap<ProviderName, HashMap<i32, Vec<BroadcastCredential>>>,
    frequent_contact_credentials: Vec<DiscoveryCredential>,
    unscoped_metadata: DeviceIdentityMetaData,
    provider_names: Vec<ProviderName>,
}

/// Credential provider for registered identity providers.
pub(crate) struct IdentityCredentialProviderImpl<C: CryptoProvider>
where
    C: Sync,
{
    inner: Arc<ArcSwap<IdentityCredentialInner>>,
    preferences: watch::Receiver<IdentityManagerPreferences>,
    pub(crate) credentials_storage: Arc<dyn CredentialsDatabase>,
    broadcast_credentials_changed: broadcast::Sender<VisibilityScope>,
    local_discovery_credentials_changed: broadcast::Sender<CredentialUpdateTrigger>,
    remote_discovery_credentials_changed: watch::Sender<()>,
    pub(crate) frequent_contacts_changed: watch::Sender<()>,
    _crypto: PhantomData<C>,
}

impl<C: CryptoProvider + Sync + 'static> IdentityCredentialProviderImpl<C>
where
    C: Sync,
{
    /// Create a new provider mapping directly to database and preferences storage.
    pub(crate) fn new(
        preferences: watch::Receiver<IdentityManagerPreferences>,
        credentials_storage: Arc<dyn CredentialsDatabase>,
    ) -> Result<Self, CredentialsError> {
        let initial_prefs = preferences.borrow().clone();
        let unscoped_metadata = Self::extract_unscoped_metadata(initial_prefs);
        let inner = Arc::new(ArcSwap::from_pointee(IdentityCredentialInner {
            broadcast_credentials: HashMap::new(),
            frequent_contact_credentials: Vec::new(),
            unscoped_metadata,
            provider_names: Vec::new(),
        }));

        let (broadcast_credentials_changed, _) = broadcast::channel(10);
        let (local_discovery_credentials_changed, _) = broadcast::channel(100);
        let (remote_discovery_credentials_changed, _) = watch::channel(());
        let (frequent_contacts_changed, _) = watch::channel(());

        let provider = Self {
            inner,
            preferences,
            credentials_storage,
            broadcast_credentials_changed,
            local_discovery_credentials_changed,
            remote_discovery_credentials_changed,
            frequent_contacts_changed,
            _crypto: PhantomData,
        };

        Ok(provider)
    }

    pub(crate) fn reload_inner(&self) -> Result<(), CredentialsError> {
        let prefs = self.preferences.borrow().clone();
        let provider_names: Vec<ProviderName> =
            prefs.provider_visibilities.keys().map(|s| ProviderName(s.clone())).collect();
        let unscoped_metadata = Self::extract_unscoped_metadata(prefs);

        let mut broadcast_credentials = HashMap::new();
        for name in &provider_names {
            let local_creds =
                self.credentials_storage.get_local_credentials(name).unwrap_or_default();
            let mut mapped = HashMap::new();
            for (scope_key, scoped) in local_creds.local_credentials() {
                let mut creds = Vec::new();
                for cred in scoped.broadcast_credentials() {
                    creds.push(cred.to_owned());
                }
                let _ = mapped.insert(scope_key, creds);
            }
            let _ = broadcast_credentials.insert(name.clone(), mapped);
        }

        let frequent_contact_credentials = self.inner.load().frequent_contact_credentials.clone();

        self.inner.store(Arc::new(IdentityCredentialInner {
            broadcast_credentials,
            frequent_contact_credentials,
            unscoped_metadata,
            provider_names,
        }));

        Ok(())
    }

    fn refresh_encrypted_metadata_for_all_credentials(
        new_metadata: DeviceIdentityMetaData,
        preferences: watch::Receiver<IdentityManagerPreferences>,
        credentials_storage: Arc<dyn CredentialsDatabase>,
        inner: Arc<ArcSwap<IdentityCredentialInner>>,
        local_discovery_credentials_changed: broadcast::Sender<CredentialUpdateTrigger>,
    ) -> Result<(), CredentialsError> {
        log::debug!(target: IDENTITY_TAG,"Refresh encrypted metadata for all credentials!");
        // First, update the in-memory cache.
        let _ = inner.rcu(|old_inner| {
            let mut new_inner = old_inner.as_ref().clone();
            new_inner.unscoped_metadata = new_metadata.clone();
            new_inner
        });

        for provider_name in inner.load().provider_names.iter() {
            let Ok(mut local_credential_book) =
                credentials_storage.get_local_credentials(provider_name)
            else {
                // If there are no credentials for this provider, just skip it.
                continue;
            };

            // Go through all scopes (self, contact, etc.) for the provider.
            let keys: Vec<i32> = local_credential_book.local_credentials().keys().collect();
            for key in keys {
                if let Some(mut scoped_creds) =
                    local_credential_book.local_credentials_mut().get_mut(key)
                {
                    let broadcast_creds_map: HashMap<i64, _> =
                        scoped_creds.broadcast_credentials().iter().map(|c| (c.id(), c)).collect();

                    let updated_discovery_credentials: Vec<DiscoveryCredential> = scoped_creds
                        .converted_discovery_credentials()
                        .iter()
                        .filter_map(|discovery_cred| {
                            broadcast_creds_map.get(&discovery_cred.id()).map(|broadcast_cred| {
                                let mut metadata = new_metadata.clone();
                                // Only SELF scope credentials should have the stable device ID.
                                if discovery_cred.visibility_scope()
                                    == ProtoVisibilityScope::SelfGroup
                                {
                                    metadata.set_device_id(preferences.borrow().device_id.to_vec());
                                }
                                metadata.set_visibility_scope(discovery_cred.visibility_scope());

                                replace_credential_encrypted_metadata::<C>(
                                    &broadcast_cred.to_owned(),
                                    &discovery_cred.to_owned(),
                                    &metadata,
                                )
                            })
                        })
                        .collect();
                    scoped_creds.set_converted_discovery_credentials(
                        updated_discovery_credentials.into_iter(),
                    );
                }
            }

            // Save the updated credential book back to storage first.
            credentials_storage
                .insert_local_credentials(provider_name, local_credential_book.clone())?;

            Self::notify_provider_of_local_credentials_change(
                provider_name.clone(),
                local_discovery_credentials_changed.clone(),
            );
        }

        log::info!(target: IDENTITY_TAG, "Metadata updated and credentials refreshed!");
        Ok(())
    }

    fn notify_provider_of_local_credentials_change(
        provider_name: ProviderName,
        local_discovery_credentials_changed: broadcast::Sender<CredentialUpdateTrigger>,
    ) {
        if let Err(e) = local_discovery_credentials_changed
            .send(CredentialUpdateTrigger::Replenish(provider_name.clone(), None))
        {
            log::error!(target: IDENTITY_TAG, "Failed to notify credentials change: {e:?}");
        }
    }

    fn extract_unscoped_metadata(new_prefs: IdentityManagerPreferences) -> DeviceIdentityMetaData {
        let mut metadata = DeviceIdentityMetaData::new();
        metadata.set_device_name(new_prefs.device_name);
        metadata.set_device_type(DeviceType::from(new_prefs.device_type as i32));
        metadata.set_device_manufacturer(new_prefs.device_manufacturer);
        metadata.set_device_model_name(new_prefs.device_model_name);
        metadata.set_instance_type(InstanceType::from(new_prefs.instance_type as i32));
        metadata.set_device_profile_uri(new_prefs.device_profile_uri);
        metadata
    }

    fn create_scoped_metadata(
        &self,
        visibility_scope: &VisibilityScope,
        stable_device_id: Option<[u8; DEVICE_ID_LENGTH]>,
    ) -> DeviceIdentityMetaData {
        let mut metadata = self.inner.load().unscoped_metadata.clone();
        metadata
            .set_visibility_scope(credential_proto::visibility_scope_to_proto(*visibility_scope));
        if let Some(id) = stable_device_id {
            metadata.set_device_id(id.to_vec());
        }
        metadata
    }

    fn verify_credential_validity(
        &self,
        local_credential_book: &LocalCredentialBook,
        provider_name: &ProviderName,
    ) -> Result<(), CredentialsError> {
        for scoped_broadcast_credentials in local_credential_book.local_credentials().values() {
            let creds: Vec<_> = scoped_broadcast_credentials
                .broadcast_credentials()
                .into_iter()
                .map(|c| c.to_owned())
                .collect();
            if !are_broadcast_credentials_valid(&creds) {
                log::warn!(target: IDENTITY_TAG, "Invalid credentials detected for provider {provider_name:?}, triggering replenishment.");
                self.wipeout_credentials(provider_name, None)?;
                self.replenish_credentials(provider_name, None)?;
                return Err(CredentialsError::InvalidCredentialMaterial);
            }

            if find_active_credential(&creds).is_none() {
                log::warn!(target: IDENTITY_TAG, "No active credential found for provider {provider_name:?}, triggering replenishment.");
                self.wipeout_credentials(provider_name, None)?;
                self.replenish_credentials(provider_name, None)?;
                return Err(CredentialsError::InvalidCredentialMaterial);
            }
        }
        Ok(())
    }

    fn local_to_fixed_broadcast(
        cred: &BroadcastCredential,
    ) -> Result<FixedBroadcastCredential, CredentialsError> {
        let key_seed: [u8; KEY_SEED_LEN] =
            cred.key_seed().try_into().map_err(|_| CredentialsError::InvalidCredentialMaterial)?;

        let token_bytes: [u8; V0_IDENTITY_TOKEN_LEN] = cred
            .identity_token_v0()
            .to_vec()
            .try_into()
            .map_err(|_| CredentialsError::InvalidCredentialMaterial)?;
        let identity_token_v0 = V0IdentityToken::from(token_bytes);

        Ok(FixedBroadcastCredential::new(key_seed, identity_token_v0))
    }

    fn local_to_standard_broadcast(
        cred: BroadcastCredentialView<'_>,
    ) -> Result<StandardBroadcastCredential, CredentialsError> {
        let key_seed: [u8; KEY_SEED_LEN] =
            cred.key_seed().try_into().map_err(|_| CredentialsError::InvalidCredentialMaterial)?;

        let token_bytes: [u8; IDENTITY_TOKEN_LEN] = cred
            .identity_token_v1()
            .to_vec()
            .try_into()
            .map_err(|_| CredentialsError::InvalidCredentialMaterial)?;
        let identity_token_v1 = IdentityToken::from(token_bytes);

        Ok(StandardBroadcastCredential::new(
            key_seed,
            identity_token_v1,
            // TODO: Using a placeholder value of 0x00 (UNKNOWN, 0) for IdentityHint.
            // This should be replaced with a real IdentityHint derived from credential properties.
            IdentityHint::from_byte(0x00),
        ))
    }

    fn consume_salt_for_credential(
        &self,
        provider_name: &ProviderName,
        active_cred: &BroadcastCredential,
    ) -> Result<(FixedBroadcastCredential, V0Salt), CredentialsError> {
        let mut consumed_salts_book =
            self.credentials_storage.get_consumed_salts(provider_name).unwrap_or_default();

        let key = active_cred.id() as u32;
        let mut consumed_salts_for_cred: HashSet<Vec<u8>> = consumed_salts_book
            .consumed_salts_map()
            .get(key)
            .map(|consumed| consumed.salt().into_iter().map(|s| s.to_vec()).collect())
            .unwrap_or_default();

        if consumed_salts_for_cred.len() >= MAX_NUM_SALTS {
            self.wipeout_credentials(provider_name, None)?;
            self.replenish_credentials(provider_name, None)?;
            return Err(CredentialsError::InvalidCredentialMaterial);
        }

        let mut salt_bytes = [0u8; V0_SALT_LEN];
        let mut rng = C::CryptoRng::new();
        for _ in 0..MAX_NUM_RETRIES {
            rng.fill(&mut salt_bytes);
            let salt_vec = salt_bytes.to_vec();
            if consumed_salts_for_cred.contains(&salt_vec) {
                continue;
            }

            let salt = V0Salt::from(salt_bytes);

            // Add to consumed salts database
            let mut new_consumed_salts = credential_proto::proto::ConsumedSalts::new();
            let _ = consumed_salts_for_cred.insert(salt_vec);
            new_consumed_salts.salt_mut().extend(consumed_salts_for_cred.into_iter());
            let _ = consumed_salts_book
                .consumed_salts_map_mut()
                .insert(active_cred.id() as u32, new_consumed_salts);
            self.credentials_storage.insert_consumed_salts(provider_name, consumed_salts_book)?;

            let broadcast_credential = Self::local_to_fixed_broadcast(active_cred)?;
            return Ok((broadcast_credential, salt));
        }
        Err(CredentialsError::InvalidCredentialMaterial)
    }

    fn convert_scope_int_to_visibility_scope(
        scope: i32,
    ) -> Result<VisibilityScope, CredentialsError> {
        match scope {
            v if v == i32::from(ProtoVisibilityScope::SelfGroup) => Ok(VisibilityScope::SelfScope),
            v if v == i32::from(ProtoVisibilityScope::FamilyGroup) => Ok(VisibilityScope::Family),
            v if v == i32::from(ProtoVisibilityScope::OrganizationGroup) => {
                Ok(VisibilityScope::Organization)
            }
            v if v == i32::from(ProtoVisibilityScope::ContactsGroup) => {
                Ok(VisibilityScope::Contacts)
            }
            v if v == i32::from(ProtoVisibilityScope::Everyone) => Ok(VisibilityScope::Everyone),
            _ => Err(CredentialsError::InvalidVisibilityScope),
        }
    }
}

impl<C: CryptoProvider + Sync + 'static> CredentialProvider for IdentityCredentialProviderImpl<C> {
    fn get_broadcast_credentials(
        &self,
        visibility: &VisibilityScope,
    ) -> Result<Vec<StandardBroadcastCredential>, CredentialsError> {
        let scopes_to_try: &[VisibilityScope] = match visibility {
            VisibilityScope::Contacts => &[
                VisibilityScope::Contacts,
                VisibilityScope::Organization,
                VisibilityScope::Family,
                VisibilityScope::SelfScope,
            ],
            VisibilityScope::Organization => &[
                VisibilityScope::Organization,
                VisibilityScope::Family,
                VisibilityScope::SelfScope,
            ],
            VisibilityScope::Family => &[VisibilityScope::Family, VisibilityScope::SelfScope],
            VisibilityScope::SelfScope => &[VisibilityScope::SelfScope],
            _ => std::slice::from_ref(visibility),
        };

        let mut results = Vec::new();
        let inner = self.inner.load();

        for provider_name in &inner.provider_names {
            let mut standard_cred = None;
            for &scope in scopes_to_try {
                let scope_key = scope as i32;
                if let Some(active_cred) = inner
                    .broadcast_credentials
                    .get(provider_name)
                    .and_then(|scope_map| scope_map.get(&scope_key))
                    .and_then(|creds| find_active_credential(creds))
                {
                    if let Ok(cred) = Self::local_to_standard_broadcast(active_cred.as_view()) {
                        standard_cred = Some(cred);
                        break;
                    }
                }
            }

            if let Some(cred) = standard_cred {
                results.push(cred);
                continue;
            }

            // Cache miss or invalid in cache, load from storage and replenish cache.
            log::debug!(
                target: IDENTITY_TAG,
                "V1 broadcast credentials cache miss for provider: {provider_name:?}"
            );
            match self.credentials_storage.get_local_credentials(provider_name) {
                Ok(local_credential_book) => {
                    match self.verify_credential_validity(&local_credential_book, provider_name) {
                        Ok(_) => {
                            if let Err(e) = self.reload_inner() {
                                log::error!(
                                    target: IDENTITY_TAG,
                                    "Failed to reload inner credentials cache for provider: {provider_name:?}: {e:?}"
                                );
                                continue;
                            }
                            let inner = self.inner.load();

                            let mut reloaded_standard_cred = None;
                            for &scope in scopes_to_try {
                                let scope_key = scope as i32;
                                if let Some(active_cred) = inner
                                    .broadcast_credentials
                                    .get(provider_name)
                                    .and_then(|scope_map| scope_map.get(&scope_key))
                                    .and_then(|creds| find_active_credential(creds))
                                {
                                    if let Ok(cred) =
                                        Self::local_to_standard_broadcast(active_cred.as_view())
                                    {
                                        reloaded_standard_cred = Some(cred);
                                        break;
                                    }
                                }
                            }

                            if let Some(cred) = reloaded_standard_cred {
                                results.push(cred);
                            } else {
                                log::warn!(
                                    target: IDENTITY_TAG,
                                    "No active credential found in cache for provider: {provider_name:?} after replenishment"
                                );
                            }
                        }
                        Err(e) => {
                            log::warn!(
                                target: IDENTITY_TAG,
                                "Failed to verify credential validity for provider: {provider_name:?}: {e:?}"
                            );
                        }
                    }
                }
                Err(e) => {
                    log::warn!(
                        target: IDENTITY_TAG,
                        "Failed to load local credentials from storage for provider: {provider_name:?}: {e:?}"
                    );
                }
            }
        }

        if results.is_empty() {
            return Err(CredentialsError::CredentialNotFound);
        }
        Ok(results)
    }

    fn get_broadcast_credential_by_handle(
        &self,
        handle: &IdentityHandle,
    ) -> Result<StandardBroadcastCredential, CredentialsError> {
        let provider_name = handle.provider_name().ok_or(CredentialsError::CredentialNotFound)?;
        let local_credential_book =
            self.credentials_storage.get_local_credentials(provider_name)?;
        let visibility_key = handle.visibility_scope as i32;
        if let Some(scoped_creds) = local_credential_book.local_credentials().get(visibility_key) {
            for cred in scoped_creds.broadcast_credentials() {
                if cred.id() == handle.credential_id {
                    return Self::local_to_standard_broadcast(cred);
                }
            }
        }
        Err(CredentialsError::CredentialNotFound)
    }

    fn get_fixed_broadcast_credential_with_salt_by_handle(
        &self,
        handle: &IdentityHandle,
    ) -> Result<(FixedBroadcastCredential, V0Salt), CredentialsError> {
        let provider_name = handle.provider_name().ok_or(CredentialsError::CredentialNotFound)?;
        let local_credential_book =
            self.credentials_storage.get_local_credentials(provider_name)?;
        let visibility_key = handle.visibility_scope as i32;
        if let Some(scoped_creds) = local_credential_book.local_credentials().get(visibility_key) {
            for cred in scoped_creds.broadcast_credentials() {
                if cred.id() == handle.credential_id {
                    return self.consume_salt_for_credential(provider_name, &cred.to_owned());
                }
            }
        }
        Err(CredentialsError::CredentialNotFound)
    }

    fn get_primary_discovery_credentials(
        &self,
    ) -> Result<Vec<DiscoveryCredential>, CredentialsError> {
        let inner = self.inner.load();
        let mut results = Vec::new();
        for name in &inner.provider_names {
            let mut creds = self
                .credentials_storage
                .get_remote_credentials(name)
                .ok()
                .flatten()
                .map(|book| {
                    book.self_remote_credentials()
                        .into_iter()
                        .map(|c| c.to_owned())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            results.append(&mut creds);
        }
        Ok(results)
    }

    fn subscribe_broadcast_credential_changes(&self) -> broadcast::Receiver<VisibilityScope> {
        self.broadcast_credentials_changed.subscribe()
    }

    fn subscribe_remote_discovery_credential_changes(&self) -> watch::Receiver<()> {
        self.remote_discovery_credentials_changed.subscribe()
    }
}

impl<C: CryptoProvider + Sync + 'static> IdentityHandleProvider
    for IdentityCredentialProviderImpl<C>
{
    fn get_identity_handle_from_id(&self, id: i64) -> Option<IdentityHandle> {
        self.inner.load().provider_names.iter().find_map(|provider_name| {
            self.credentials_storage.get_remote_credentials(provider_name).ok().flatten().and_then(
                |remote_creds_book| {
                    remote_creds_book
                        .self_remote_credentials()
                        .into_iter()
                        .chain(remote_creds_book.contacts_remote_credentials())
                        .find(|cred| cred.id() == id)
                        .and_then(|cred| {
                            let visibility_scope = credential_proto::proto_to_visibility_scope(
                                cred.visibility_scope().to_owned(),
                            )
                            .ok()?;
                            Some(IdentityHandle::new(
                                cred.id(),
                                provider_name.clone(),
                                visibility_scope,
                            ))
                        })
                },
            )
        })
    }
}

impl<C: CryptoProvider + Sync + 'static> IdentityCredentialProvider
    for IdentityCredentialProviderImpl<C>
{
    fn get_fixed_broadcast_credential_with_salt(
        &self,
        visibility: VisibilityScope,
    ) -> Result<(FixedBroadcastCredential, V0Salt), CredentialsError> {
        let provider_name = ProviderName::default();
        let visibility_key = visibility as i32;
        let inner = self.inner.load();

        if !inner.provider_names.contains(&provider_name) {
            return Err(CredentialsError::CredentialNotFound);
        }

        // Try cache first
        if let Some(scope_map) = inner.broadcast_credentials.get(&provider_name) {
            if let Some(creds) = scope_map.get(&visibility_key) {
                if let Some(active_cred) = find_active_credential(creds) {
                    return self.consume_salt_for_credential(&provider_name, active_cred);
                }
            }
        }

        // Cache miss, load from storage
        let local_credential_book =
            self.credentials_storage.get_local_credentials(&provider_name)?;
        self.verify_credential_validity(&local_credential_book, &provider_name)?;

        // Replenish cache
        self.reload_inner()?;
        let inner = self.inner.load(); // reload

        if let Some(scope_map) = inner.broadcast_credentials.get(&provider_name) {
            if let Some(creds) = scope_map.get(&visibility_key) {
                if let Some(active_cred) = find_active_credential(creds) {
                    return self.consume_salt_for_credential(&provider_name, active_cred);
                }
            }
        }
        Err(CredentialsError::CredentialNotFound)
    }

    fn get_frequent_contacts(&self) -> Result<Vec<DiscoveryCredential>, CredentialsError> {
        Ok(self.inner.load().frequent_contact_credentials.clone())
    }

    fn get_lazy_on_demand_contacts(&self) -> Result<LazyDiscoveryCredentialBook, CredentialsError> {
        let inner = self.inner.load();
        Ok(LazyDiscoveryCredentialBook::new(
            self.credentials_storage.clone(),
            inner.provider_names.clone(),
        ))
    }

    fn subscribe_frequent_contacts_changes(&self) -> watch::Receiver<()> {
        self.frequent_contacts_changed.subscribe()
    }

    fn get_remote_fih_key_seeds(&self) -> Result<Vec<[u8; KEY_SEED_LEN]>, CredentialsError> {
        let inner = self.inner.load();
        let mut results = Vec::new();
        for provider_name in &inner.provider_names {
            if let Ok(Some(book)) = self.credentials_storage.get_remote_credentials(provider_name) {
                for cred in book.self_remote_credentials() {
                    if is_active_credential(cred.start_time_millis(), cred.end_time_millis()) {
                        if let Ok(seed) = cred.key_seed().try_into() {
                            results.push(seed);
                        }
                    }
                }
            }
        }
        if results.is_empty() {
            return Err(CredentialsError::CredentialNotFound);
        }
        Ok(results)
    }
}

impl<C: CryptoProvider + Sync + 'static> TlsAuthProvider for IdentityCredentialProviderImpl<C> {
    fn get_identity_public_key(
        &self,
        handle: &IdentityHandle,
    ) -> Result<Vec<u8>, AuthenticationError> {
        let provider_name = handle.provider_name().ok_or(AuthenticationError::ProviderNotFound)?;
        let remote_creds_book = self
            .credentials_storage
            .get_remote_credentials(provider_name)
            .map_err(|_| AuthenticationError::ProviderNotFound)?
            .ok_or(AuthenticationError::ProviderNotFound)?;

        let creds = match handle.visibility_scope {
            VisibilityScope::SelfScope => remote_creds_book.self_remote_credentials(),
            VisibilityScope::Contacts => remote_creds_book.contacts_remote_credentials(),
            _ => return Err(AuthenticationError::AuthenticationSystemInternalError),
        };

        for cred in creds {
            if cred.id() == handle.credential_id {
                return Ok(cred.connection_signature_verification_key().to_vec());
            }
        }
        Err(AuthenticationError::ProviderNotFound)
    }

    fn get_active_local_identities(
        &self,
    ) -> Result<Vec<(IdentityHandle, Vec<u8>)>, CredentialsError> {
        let inner = self.inner.load();
        let results: Vec<_> = inner
            .provider_names
            .iter()
            .filter_map(|provider_name| {
                self.credentials_storage
                    .get_local_credentials(provider_name)
                    .ok()
                    .map(|book| (provider_name, book))
            })
            .flat_map(|(provider_name, book)| {
                let results: Vec<_> = book
                    .local_credentials()
                    .iter()
                    .filter_map(|(level, scoped_creds)| {
                        let creds: Vec<_> = scoped_creds
                            .broadcast_credentials()
                            .into_iter()
                            .map(|c| c.to_owned())
                            .collect();
                        let active = find_active_credential(&creds)?;
                        let id = active.id();
                        let disc = scoped_creds
                            .converted_discovery_credentials()
                            .iter()
                            .find(|d| d.id() == id)?;
                        let visibility_scope =
                            Self::convert_scope_int_to_visibility_scope(level).ok()?;

                        Some((
                            IdentityHandle::new(id, provider_name.clone(), visibility_scope),
                            disc.connection_signature_verification_key().to_vec(),
                        ))
                    })
                    .collect();
                results.into_iter()
            })
            .collect();
        Ok(results)
    }

    fn get_active_remote_identities(
        &self,
        provider_name: &ProviderName,
    ) -> Result<Vec<(IdentityHandle, Vec<u8>, i64)>, CredentialsError> {
        let book = match self.credentials_storage.get_remote_credentials(provider_name)? {
            Some(book) => book,
            None => return Ok(Vec::new()),
        };
        let mut results = Vec::new();
        for cred in book.self_remote_credentials() {
            let handle =
                IdentityHandle::new(cred.id(), provider_name.clone(), VisibilityScope::SelfScope);
            let pub_key = cred.connection_signature_verification_key().to_vec();
            results.push((handle, pub_key, cred.start_time_millis()));
        }
        for cred in book.contacts_remote_credentials() {
            let handle =
                IdentityHandle::new(cred.id(), provider_name.clone(), VisibilityScope::Contacts);
            let pub_key = cred.connection_signature_verification_key().to_vec();
            results.push((handle, pub_key, cred.start_time_millis()));
        }
        Ok(results)
    }

    fn get_active_local_public_key(
        &self,
        provider_name: &ProviderName,
        visibility_scope: VisibilityScope,
    ) -> Result<Vec<u8>, CredentialsError> {
        self.get_active_local_identities()?
            .into_iter()
            .find_map(|(handle, key)| {
                if handle.provider_name() == Some(provider_name)
                    && handle.visibility_scope == visibility_scope
                {
                    Some(key)
                } else {
                    None
                }
            })
            .ok_or(CredentialsError::CredentialNotFound)
    }
}

impl<C: CryptoProvider + Sync + 'static> IdentityCredential for IdentityCredentialProviderImpl<C> {
    fn notify_contact_credential_used(&self, handle: &IdentityHandle) {
        if handle.provider_name().is_none() {
            return;
        }
        // Try to find the credential in our frequent list/cache or DB.
        let id = handle.credential_id;
        let inner = self.inner.load();
        let existing_index = inner.frequent_contact_credentials.iter().position(|c| c.id() == id);

        let credential_to_promote = if let Some(index) = existing_index {
            if index == 0 {
                // Optimization: Already at MRU (index 0).
                // Since the book is built from this vector, and index 0 is checked first,
                // we don't need to do anything.
                return;
            }
            let Some(cred) = inner.frequent_contact_credentials.get(index) else {
                // This should be unreachable since we just found the index,
                // but we return safely to avoid panicking in a rare race condition.
                return;
            };
            cred.clone()
        } else {
            // Not in cache, try to find in DB.
            let found_in_db = inner.provider_names.iter().find_map(|name| {
                self.credentials_storage.get_remote_credentials(name).ok().flatten().and_then(
                    |book| {
                        book.contacts_remote_credentials()
                            .into_iter()
                            .find(|c| c.id() == id)
                            .map(|c| c.to_owned())
                    },
                )
            });

            match found_in_db {
                Some(cred) => cred,
                None => return, // Credential not found anywhere.
            }
        };

        // We have a credential to promote to Index 0.
        let _ = self.inner.rcu(|current| {
            let mut new_inner = current.as_ref().clone();

            // Check again inside lock to see if it moved or was added.
            if let Some(current_index) =
                new_inner.frequent_contact_credentials.iter().position(|c| c.id() == id)
            {
                if current_index == 0 {
                    return current.clone();
                }
                let _ = new_inner.frequent_contact_credentials.remove(current_index);
            }

            // Insert at Head (MRU)
            new_inner.frequent_contact_credentials.insert(0, credential_to_promote.clone());

            // Evict LRU (Tail) if full
            if new_inner.frequent_contact_credentials.len() > MAX_CACHED_CONTACT_CREDENTIALS {
                let _ = new_inner.frequent_contact_credentials.pop();
            }

            new_inner.into()
        });

        // Notify the credential manager to rebuild the internal pre-calculated book to match the new order.
        let _ = self.frequent_contacts_changed.send(());
    }

    fn prepare_credentials_for_provider(
        &self,
        provider_name: &ProviderName,
        visibility_scope: Option<VisibilityScope>,
    ) -> Result<LocalCredentialBook, CredentialsError> {
        log::info!(target: IDENTITY_TAG, "Replenishing credentials for provider: {provider_name:?}");
        let mut local_credentials = self
            .credentials_storage
            .get_local_credentials(provider_name)
            .unwrap_or_else(|err| {
                log::info!(target: IDENTITY_TAG, "Failed to load local credentials for {provider_name:?} with {err:?}, replenishing from scratch.");
                LocalCredentialBook::default()
            })
            .local_credentials()
            .into_iter()
            .map(|(k, v)| (k, v.to_owned()))
            .collect::<std::collections::HashMap<_, _>>();

        let scopes_to_replenish = match visibility_scope {
            Some(scope) => vec![scope],
            None => self
                .preferences
                .borrow()
                .provider_visibilities
                .get(&provider_name.0)
                .map(|scopes| {
                    scopes
                        .iter()
                        .filter_map(|scope_int| {
                            Self::convert_scope_int_to_visibility_scope(*scope_int).ok()
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_else(|| vec![VisibilityScope::SelfScope, VisibilityScope::Contacts]),
        };

        for visibility_scope in scopes_to_replenish {
            let broadcast_credentials =
                local_credentials.entry(visibility_scope as i32).or_default();

            let mut start_time_millis = Utc::now().timestamp_millis();

            let mut valid_broadcast_creds = Vec::new();
            let mut valid_discovery_creds = Vec::new();

            for (local, shared) in broadcast_credentials
                .broadcast_credentials()
                .into_iter()
                .zip(broadcast_credentials.converted_discovery_credentials().into_iter())
            {
                let owned_local = local.to_owned();

                if !is_expired_credential(&owned_local) {
                    valid_broadcast_creds.push(owned_local);
                    valid_discovery_creds.push(shared.to_owned());
                    start_time_millis = max(start_time_millis, local.end_time_millis());
                }
            }

            broadcast_credentials.broadcast_credentials_mut().clear();
            broadcast_credentials.broadcast_credentials_mut().extend(valid_broadcast_creds);

            broadcast_credentials.converted_discovery_credentials_mut().clear();
            broadcast_credentials
                .converted_discovery_credentials_mut()
                .extend(valid_discovery_creds);

            let credential_count = broadcast_credentials.broadcast_credentials().len();

            let stable_device_id = if visibility_scope == VisibilityScope::SelfScope {
                Some(self.preferences.borrow().device_id)
            } else {
                None
            };

            for _ in credential_count..EXPECTED_NUM_LOCAL_CREDENTIALS {
                let start_time = match Utc.timestamp_millis_opt(start_time_millis).single() {
                    Some(time) => time,
                    None => {
                        log::error!(target: IDENTITY_TAG, "Failed to create a DateTime<Utc> from start_time_millis!");
                        break;
                    }
                };
                let device_identity_metadata =
                    self.create_scoped_metadata(&visibility_scope, stable_device_id);
                match create_credential_pair::<C>(start_time, &device_identity_metadata) {
                    Ok((broadcast_credential, discovery_credential)) => {
                        start_time_millis = broadcast_credential.end_time_millis();
                        broadcast_credentials
                            .broadcast_credentials_mut()
                            .push(broadcast_credential);
                        broadcast_credentials
                            .converted_discovery_credentials_mut()
                            .push(discovery_credential);
                    }
                    Err(err) => {
                        log::error!(target: IDENTITY_TAG, "Failed to generate credential pair with: {err}");
                    }
                }
            }
        }

        let mut local_credential_book = LocalCredentialBook::new();
        for (k, v) in local_credentials {
            let _ = local_credential_book.local_credentials_mut().insert(k, v);
        }

        Ok(local_credential_book)
    }

    fn replenish_credentials(
        &self,
        provider_name: &ProviderName,
        visibility_scope: Option<VisibilityScope>,
    ) -> Result<(), CredentialsError> {
        let _ = self
            .local_discovery_credentials_changed
            .send(CredentialUpdateTrigger::Replenish(provider_name.clone(), visibility_scope));
        Ok(())
    }

    fn wipeout_credentials(
        &self,
        provider_name: &ProviderName,
        visibility_scope: Option<VisibilityScope>,
    ) -> Result<(), CredentialsError> {
        let provider_name_str = provider_name.0.clone();
        match visibility_scope {
            None => {
                // Wipeout all credentials for the provider.
                self.credentials_storage.delete_credentials_for_provider(provider_name)?;

                let _ = self.inner.rcu(|inner| {
                    let mut new_inner = inner.as_ref().clone();
                    let _ = new_inner.broadcast_credentials.remove(provider_name);

                    // Remove all frequent credentials associated with this provider.
                    new_inner
                        .frequent_contact_credentials
                        .retain(|c| c.provider_name() != provider_name_str.as_str());

                    new_inner
                });
            }
            Some(scope) => {
                // Wipeout specific visibility scope credentials.
                let mut local_credential_book =
                    self.credentials_storage.get_local_credentials(provider_name)?;
                if local_credential_book.local_credentials_mut().remove(scope as i32) {
                    self.credentials_storage
                        .insert_local_credentials(provider_name, local_credential_book)?;

                    let _ = self.inner.rcu(|inner| {
                        let mut new_inner = inner.as_ref().clone();
                        if let Some(provider_creds) =
                            new_inner.broadcast_credentials.get_mut(provider_name)
                        {
                            let _ = provider_creds.remove(&(scope as i32));
                        }
                        new_inner
                    });
                }
            }
        }
        self.reload_inner()?;
        let _ = self
            .broadcast_credentials_changed
            .send(visibility_scope.unwrap_or(VisibilityScope::SelfScope));
        if visibility_scope.is_none() {
            let _ = self.remote_discovery_credentials_changed.send(());
            let _ = self.frequent_contacts_changed.send(());
        }
        Ok(())
    }

    fn update_remote_credentials(
        &self,
        provider_name: &ProviderName,
        credentials: Vec<DiscoveryCredential>,
    ) -> Result<(), CredentialsError> {
        let mut self_remote_credentials = Vec::new();
        let mut contacts_remote_credentials = Vec::new();

        for cred in credentials {
            let scope = cred.visibility_scope();
            match scope {
                ProtoVisibilityScope::SelfGroup => self_remote_credentials.push(cred),
                ProtoVisibilityScope::ContactsGroup => contacts_remote_credentials.push(cred),
                _ => {}
            }
        }

        let provider_name_str = provider_name.0.clone();
        let new_contact_cred_ids: HashSet<i64> =
            contacts_remote_credentials.iter().map(|c| c.id()).collect();

        let _ = self.inner.rcu(|old_inner| {
            let mut new_inner = old_inner.as_ref().clone();
            new_inner.frequent_contact_credentials.retain(|c| {
                if c.provider_name() == provider_name_str.as_str() {
                    new_contact_cred_ids.contains(&c.id())
                } else {
                    true
                }
            });
            new_inner
        });

        let mut remote_credentials = RemoteCredentialBook::new();
        remote_credentials.self_remote_credentials_mut().extend(self_remote_credentials);
        remote_credentials.contacts_remote_credentials_mut().extend(contacts_remote_credentials);

        self.credentials_storage.insert_remote_credentials(provider_name, remote_credentials)?;
        self.reload_inner()?;

        // Trigger remote discovery credential changes:
        let _ = self.remote_discovery_credentials_changed.send(());
        let _ = self.frequent_contacts_changed.send(());
        Ok(())
    }

    fn save_primed_credentials(
        &self,
        provider_name: &ProviderName,
        local_credential_book: LocalCredentialBook,
    ) -> Result<(), CredentialsError> {
        self.credentials_storage
            .insert_local_credentials(provider_name, local_credential_book.clone())?;
        self.reload_inner()?;

        let _ = self.broadcast_credentials_changed.send(VisibilityScope::SelfScope);
        Ok(())
    }

    fn subscribe_local_discovery_credential_changes(
        &self,
    ) -> broadcast::Receiver<CredentialUpdateTrigger> {
        self.local_discovery_credentials_changed.subscribe()
    }

    fn expand_local_discovery_credentials(
        &self,
        local_credential_book: &LocalCredentialBook,
    ) -> HashMap<VisibilityScope, Vec<DiscoveryCredential>> {
        log::debug!(target: crate::IDENTITY_TAG, "Expanding local discovery credentials");
        let mut expanded_credentials: HashMap<VisibilityScope, Vec<DiscoveryCredential>> =
            HashMap::new();

        let target_scopes: Vec<VisibilityScope> = local_credential_book
            .local_credentials()
            .keys()
            .filter_map(|k| {
                let scope = Self::convert_scope_int_to_visibility_scope(k).ok()?;
                if scope == VisibilityScope::Everyone {
                    None
                } else {
                    Some(scope)
                }
            })
            .collect();
        log::debug!(target: crate::IDENTITY_TAG, "Target scopes for expansion: {target_scopes:?}");

        for &target_scope in &target_scopes {
            log::debug!(target: crate::IDENTITY_TAG, "Expanding credentials for target scope {target_scope:?}");
            let mut target_creds = Vec::new();
            for &source_scope in &target_scopes {
                if source_scope >= target_scope {
                    let key_scope = source_scope as i32;
                    if let Some(scoped_creds) =
                        local_credential_book.local_credentials().get(key_scope)
                    {
                        let broadcast_creds_map: HashMap<i64, _> = scoped_creds
                            .broadcast_credentials()
                            .iter()
                            .map(|c| (c.id(), c))
                            .collect();
                        for discovery_cred in scoped_creds.converted_discovery_credentials() {
                            let mut copied_cred = discovery_cred.to_owned();
                            if source_scope != target_scope {
                                log::debug!(
                                    target: crate::IDENTITY_TAG,
                                    "Copying credential ID {} from source scope {source_scope:?} to target scope {target_scope:?}",
                                    discovery_cred.id()
                                );
                                copied_cred.set_visibility_scope(
                                    credential_proto::visibility_scope_to_proto(target_scope),
                                );
                                if target_scope == VisibilityScope::SelfScope {
                                    if let Some(broadcast_cred) =
                                        broadcast_creds_map.get(&discovery_cred.id())
                                    {
                                        let mut metadata =
                                            self.inner.load().unscoped_metadata.clone();
                                        metadata.set_device_id(
                                            self.preferences.borrow().device_id.to_vec(),
                                        );
                                        metadata.set_visibility_scope(
                                            credential_proto::visibility_scope_to_proto(
                                                target_scope,
                                            ),
                                        );

                                        copied_cred = replace_credential_encrypted_metadata::<C>(
                                            &broadcast_cred.to_owned(),
                                            &copied_cred,
                                            &metadata,
                                        );
                                    }
                                }
                            }
                            target_creds.push(copied_cred);
                        }
                    }
                }
            }
            if !target_creds.is_empty() {
                log::debug!(
                    target: crate::IDENTITY_TAG,
                    "Expanded credentials for target scope {target_scope:?}: count = {}",
                    target_creds.len()
                );
                let _ = expanded_credentials.insert(target_scope, target_creds);
            }
        }

        expanded_credentials
    }

    fn refresh_metadata(&self) -> Result<(), CredentialsError> {
        let prefs = self.preferences.borrow().clone();
        let new_metadata = Self::extract_unscoped_metadata(prefs);
        let old_metadata = &self.inner.load().unscoped_metadata;
        if new_metadata.device_type() == old_metadata.device_type()
            && new_metadata.device_name() == old_metadata.device_name()
            && new_metadata.device_profile_uri() == old_metadata.device_profile_uri()
            && new_metadata.device_manufacturer() == old_metadata.device_manufacturer()
            && new_metadata.device_model_name() == old_metadata.device_model_name()
            && new_metadata.instance_type() == old_metadata.instance_type()
            && new_metadata.device_id() == old_metadata.device_id()
        {
            log::info!("Metadata unchanged, skipping refresh.");
            return Ok(());
        }
        Self::refresh_encrypted_metadata_for_all_credentials(
            new_metadata,
            self.preferences.clone(),
            self.credentials_storage.clone(),
            self.inner.clone(),
            self.local_discovery_credentials_changed.clone(),
        )
    }

    #[cfg(test)]
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
