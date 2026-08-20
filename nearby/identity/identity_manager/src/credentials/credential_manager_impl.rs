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

use super::credential_manager::CredentialManager;
use super::providers::{
    CredentialProvider, IdentityCredentialProvider, IdentityHandleProvider, TlsAuthProvider,
};
use crate::credentials::lazy_book::LazyDiscoveryCredentialBook;
use crate::credentials::{EncryptedMetadata, KEY_SEED_LEN};
use crate::errors::CredentialsError;
use crate::types::{CredentialDomain, CredentialDomainKind, CredentialScope, IdentityHandle};
use credential_proto::proto::DiscoveryCredential;
use crypto_provider::CryptoProvider;
use ldt_np_adv::V0Salt;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::{Arc, RwLock};
use tokio::sync::{broadcast, watch};
use unified_protocol_common::{ProviderName, VisibilityScope};
use up_adv::credential::{
    book::{CredentialBookBuilder, PrecalculatedOwnedCredentialBookWithId},
    fixed, standard, MatchableCredential,
};
use up_adv::v0::identity_hint::IdentityHint;

const IDENTITY_TOKEN_HMAC_KEY_LEN: usize = 32;

/// Thread-safe static coordinator orchestrating decoupled providers.
pub(crate) struct CredentialManagerImpl<C: CryptoProvider> {
    credential_providers: HashMap<CredentialDomainKind, Arc<dyn CredentialProvider>>,
    identity_handle_providers: Vec<Arc<dyn IdentityHandleProvider>>,
    identity_credential_provider: Arc<dyn IdentityCredentialProvider>,
    tls_auth_providers: HashMap<CredentialDomainKind, Arc<dyn TlsAuthProvider>>,
    primary_credential_book:
        Arc<RwLock<Option<Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>>>>>,
    frequent_contact_book:
        Arc<RwLock<Option<Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>>>>>,
    broadcast_credential_changes_tx: broadcast::Sender<VisibilityScope>,
    remote_discovery_credential_changes_tx: watch::Sender<()>,
    observer_tasks: Vec<tokio::task::JoinHandle<()>>,
    _crypto: PhantomData<C>,
}

impl<C: CryptoProvider> Drop for CredentialManagerImpl<C> {
    fn drop(&mut self) {
        for task in &self.observer_tasks {
            task.abort();
        }
    }
}

impl<C: CryptoProvider + 'static> CredentialManagerImpl<C> {
    /// Creates a new static registry orchestrator with injected providers.
    #[allow(clippy::expect_used)]
    pub(crate) fn new(
        credential_providers: HashMap<CredentialDomainKind, Arc<dyn CredentialProvider>>,
        identity_handle_providers: Vec<Arc<dyn IdentityHandleProvider>>,
        identity_credential_provider: Arc<dyn IdentityCredentialProvider>,
        tls_auth_providers: HashMap<CredentialDomainKind, Arc<dyn TlsAuthProvider>>,
    ) -> Self {
        let primary_credential_book = Arc::new(RwLock::new(None));
        let frequent_contact_book = Arc::new(RwLock::new(None));
        let mut observer_tasks = Vec::new();

        let (broadcast_credential_changes_tx, _) = broadcast::channel(10);
        let (remote_discovery_credential_changes_tx, _) = watch::channel(());

        for provider in credential_providers.values() {
            // 1. Remote discovery changes -> invalidates primary and frequent book caches and forwards event
            let mut rx_remote = provider.subscribe_remote_discovery_credential_changes();
            let cache_primary = primary_credential_book.clone();
            let cache_frequent = frequent_contact_book.clone();
            let tx_remote = remote_discovery_credential_changes_tx.clone();
            let task_remote = tokio::spawn(async move {
                while rx_remote.changed().await.is_ok() {
                    let mut write_guard_primary = cache_primary.write().expect("lock poisoned");
                    *write_guard_primary = None;
                    let mut write_guard_frequent = cache_frequent.write().expect("lock poisoned");
                    *write_guard_frequent = None;
                    let _ = tx_remote.send(());
                    let _ = rx_remote.borrow_and_update();
                }
            });
            observer_tasks.push(task_remote);

            // 2. Broadcast changes -> forwards to manager's broadcast tx
            let mut rx_broadcast = provider.subscribe_broadcast_credential_changes();
            let tx_broadcast = broadcast_credential_changes_tx.clone();
            let task_broadcast = tokio::spawn(async move {
                while let Ok(scope) = rx_broadcast.recv().await {
                    let _ = tx_broadcast.send(scope);
                }
            });
            observer_tasks.push(task_broadcast);
        }

        // 3. Frequent contacts changes -> invalidates frequent contact book cache
        let mut rx_frequent = identity_credential_provider.subscribe_frequent_contacts_changes();
        let cache_frequent = frequent_contact_book.clone();
        let task_frequent = tokio::spawn(async move {
            while rx_frequent.changed().await.is_ok() {
                let mut write_guard_frequent = cache_frequent.write().expect("lock poisoned");
                *write_guard_frequent = None;
                let _ = rx_frequent.borrow_and_update();
            }
        });
        observer_tasks.push(task_frequent);

        Self {
            credential_providers,
            identity_handle_providers,
            identity_credential_provider,
            tls_auth_providers,
            primary_credential_book,
            frequent_contact_book,
            broadcast_credential_changes_tx,
            remote_discovery_credential_changes_tx,
            observer_tasks,
            _crypto: PhantomData,
        }
    }
}

impl<C: CryptoProvider + 'static> CredentialManagerImpl<C> {
    #[allow(clippy::expect_used)]
    fn get_or_create_book<F>(
        &self,
        cache: &RwLock<Option<Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>>>>,
        load_creds: F,
    ) -> Result<Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>>, CredentialsError>
    where
        F: FnOnce() -> Result<Vec<DiscoveryCredential>, CredentialsError>,
    {
        {
            let read_guard = cache.read().expect("lock poisoned");
            if let Some(cached_book) = read_guard.as_ref() {
                return Ok(cached_book.clone());
            }
        }

        let creds = load_creds()?;
        let book = build_book_from_discovery_credentials::<C>(&creds);
        let mut write_guard = cache.write().expect("lock poisoned");
        *write_guard = Some(book.clone());

        Ok(book)
    }
}

impl<C: CryptoProvider + Sync + 'static> CredentialManager for CredentialManagerImpl<C> {
    fn get_fixed_broadcast_credential_with_salt(
        &self,
        scope: &CredentialScope,
    ) -> Result<(fixed::FixedBroadcastCredential, V0Salt), CredentialsError> {
        match scope {
            CredentialScope::Identity(visibility) => self
                .identity_credential_provider
                .get_fixed_broadcast_credential_with_salt(*visibility),
            CredentialScope::Temporary(handle) => {
                let provider = self
                    .credential_providers
                    .get(&CredentialDomainKind::Temporary)
                    .ok_or(CredentialsError::CredentialNotFound)?;
                provider.get_fixed_broadcast_credential_with_salt_by_handle(handle)
            }
        }
    }

    fn get_broadcast_credentials(
        &self,
        scope: &CredentialScope,
    ) -> Result<Vec<standard::BroadcastCredential>, CredentialsError> {
        match scope {
            CredentialScope::Identity(visibility) => self
                .credential_providers
                .get(&CredentialDomainKind::Identity)
                .ok_or(CredentialsError::CredentialNotFound)?
                .get_broadcast_credentials(visibility),
            CredentialScope::Temporary(handle) => {
                let provider = self
                    .credential_providers
                    .get(&CredentialDomainKind::Temporary)
                    .ok_or(CredentialsError::CredentialNotFound)?;
                let cred = provider.get_broadcast_credential_by_handle(handle)?;
                Ok(vec![cred])
            }
        }
    }

    fn get_remote_fih_key_seeds(&self) -> Result<Vec<[u8; KEY_SEED_LEN]>, CredentialsError> {
        self.identity_credential_provider.get_remote_fih_key_seeds()
    }

    fn get_primary_discovery_credential_book(
        &self,
    ) -> Result<Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>>, CredentialsError>
    {
        self.get_or_create_book(&self.primary_credential_book, || {
            let mut active_creds = Vec::new();
            for provider in self.credential_providers.values() {
                active_creds.extend(provider.get_primary_discovery_credentials()?);
            }
            Ok(active_creds)
        })
    }

    fn get_frequent_contact_discovery_credential_book(
        &self,
    ) -> Result<Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>>, CredentialsError>
    {
        self.get_or_create_book(&self.frequent_contact_book, || {
            self.identity_credential_provider.get_frequent_contacts()
        })
    }

    fn get_on_demand_contact_discovery_credential_book(
        &self,
    ) -> Result<LazyDiscoveryCredentialBook, CredentialsError> {
        self.identity_credential_provider.get_lazy_on_demand_contacts()
    }

    fn get_identity_handle_from_id(&self, id: i64) -> Option<IdentityHandle> {
        for provider in &self.identity_handle_providers {
            if let Some(handle) = provider.get_identity_handle_from_id(id) {
                return Some(handle);
            }
        }
        None
    }

    fn get_remote_public_key(&self, handle: &IdentityHandle) -> Result<Vec<u8>, CredentialsError> {
        self.tls_auth_providers
            .get(&CredentialDomainKind::from(&handle.domain))
            .ok_or(CredentialsError::CredentialNotFound)?
            .get_identity_public_key(handle)
            .map_err(|_| CredentialsError::CredentialNotFound)
    }

    fn get_active_local_identities(
        &self,
    ) -> Result<Vec<(IdentityHandle, Vec<u8>)>, CredentialsError> {
        let mut all_identities = Vec::new();
        for provider in self.tls_auth_providers.values() {
            if let Ok(identities) = provider.get_active_local_identities() {
                all_identities.extend(identities);
            }
        }
        Ok(all_identities)
    }

    fn get_active_remote_identities(
        &self,
        provider_name: &ProviderName,
    ) -> Result<Vec<(IdentityHandle, Vec<u8>, i64)>, CredentialsError> {
        self.tls_auth_providers
            .get(&CredentialDomainKind::Identity)
            .ok_or(CredentialsError::CredentialNotFound)?
            .get_active_remote_identities(provider_name)
    }

    fn get_active_local_public_key(
        &self,
        provider_name: &ProviderName,
        visibility_scope: VisibilityScope,
    ) -> Result<Vec<u8>, CredentialsError> {
        self.tls_auth_providers
            .get(&CredentialDomainKind::Identity)
            .ok_or(CredentialsError::CredentialNotFound)?
            .get_active_local_public_key(provider_name, visibility_scope)
    }

    fn subscribe_broadcast_credential_changes(&self) -> broadcast::Receiver<VisibilityScope> {
        self.broadcast_credential_changes_tx.subscribe()
    }

    fn subscribe_remote_discovery_credential_changes(&self) -> watch::Receiver<()> {
        self.remote_discovery_credential_changes_tx.subscribe()
    }
}

fn build_book_from_discovery_credentials<C: CryptoProvider>(
    credentials: &[DiscoveryCredential],
) -> Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>> {
    let fixed_creds = credentials.iter().filter_map(|cred| {
        let key_seed: [u8; 32] = cred.key_seed().try_into().ok()?;
        let identity_token_hmac_key_v0: [u8; IDENTITY_TOKEN_HMAC_KEY_LEN] =
            cred.identity_token_hmac_key_v0().try_into().ok()?;
        Some(MatchableCredential {
            discovery_credential: fixed::FixedDiscoveryCredential::new(
                key_seed,
                identity_token_hmac_key_v0,
            ),
            match_data: EncryptedMetadata::new(
                cred.encrypted_metadata_bytes_v0().to_vec(),
                cred.id(),
            ),
        })
    });
    let standard_creds = credentials.iter().filter_map(|cred| {
        let key_seed: [u8; 32] = cred.key_seed().try_into().ok()?;
        let identity_token_short_salt_adv_hmac_key: [u8; 32] =
            cred.identity_token_short_salt_adv_hmac_key_v1().try_into().ok()?;
        let identity_token_extended_salt_hmac_key: [u8; 32] =
            cred.identity_token_extended_salt_adv_hmac_key_v1().try_into().ok()?;
        Some(MatchableCredential {
            discovery_credential: standard::DiscoveryCredential::new(
                key_seed,
                IdentityHint::from_byte(0x00),
                identity_token_short_salt_adv_hmac_key,
                identity_token_extended_salt_hmac_key,
            ),
            match_data: EncryptedMetadata::new(
                cred.encrypted_metadata_bytes_v1().to_vec(),
                cred.id(),
            ),
        })
    });

    Arc::new(CredentialBookBuilder::build_precalculated_owned_book_with_id::<C>(
        fixed_creds,
        standard_creds,
    ))
}
