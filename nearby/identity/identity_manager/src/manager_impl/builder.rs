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

use crate::{
    credentials::{
        credential_manager_impl::CredentialManagerImpl,
        identity::{provider::IdentityCredentialProviderImpl, IdentityCredential},
        providers::{CredentialProvider, IdentityHandleProvider, TlsAuthProvider},
        saved_devices::provider::SavedDevicesProviderImpl,
        temporary::provider::TemporaryCredentialProvider,
    },
    errors::IdentityManagerError,
    identity_storage::{
        create_preferences_manager, credentials_database::create_credentials_database,
    },
    manager_impl::{
        device_settings::DeviceSettingsManager, IdentityManagerImpl, RegisteredIdentityProviders,
    },
    types::CredentialDomainKind,
    IDENTITY_TAG,
};
use crypto_provider::CryptoProvider;
use std::{
    collections::HashMap,
    marker::PhantomData,
    sync::{Arc, RwLock},
};
use storage::{DatabaseStorage, PreferenceKeyValueStorage};

pub struct IdentityManagerBuilder<C, S, D, K> {
    preferences_storage: Option<S>,
    credentials_storage: Option<D>,
    keystore: Option<K>,
    crypto_provider: PhantomData<C>,
}

impl<C: CryptoProvider + Send + Sync + 'static, S, D, K> Default
    for IdentityManagerBuilder<C, S, D, K>
where
    S: PreferenceKeyValueStorage + 'static,
    D: DatabaseStorage + 'static,
    K: keystore::KeyStore<C> + 'static,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<C: CryptoProvider + Send + Sync + 'static, S, D, K> IdentityManagerBuilder<C, S, D, K>
where
    S: PreferenceKeyValueStorage + 'static,
    D: DatabaseStorage + 'static,
    K: keystore::KeyStore<C> + 'static,
{
    pub fn new() -> Self {
        Self {
            preferences_storage: None,
            credentials_storage: None,
            keystore: None,
            crypto_provider: PhantomData,
        }
    }

    pub fn with_preferences_storage(mut self, storage: S) -> Self {
        self.preferences_storage = Some(storage);
        self
    }

    pub fn with_credentials_storage(mut self, storage: D) -> Self {
        self.credentials_storage = Some(storage);
        self
    }

    pub fn with_keystore(mut self, keystore: K) -> Self {
        self.keystore = Some(keystore);
        self
    }

    pub fn build(self) -> Result<IdentityManagerImpl<C>, IdentityManagerError> {
        let preferences_storage =
            self.preferences_storage.ok_or(IdentityManagerError::GenericError)?;
        let credentials_storage =
            self.credentials_storage.ok_or(IdentityManagerError::GenericError)?;
        let keystore = self.keystore.ok_or(IdentityManagerError::GenericError)?;

        log::info!(target: IDENTITY_TAG, "Creating IdentityManagerImpl with injected storage");
        let (preferences, preferences_reader) = create_preferences_manager(preferences_storage);
        let credentials_database = create_credentials_database(credentials_storage);

        let identity_credential_provider = Arc::new(IdentityCredentialProviderImpl::<C>::new(
            preferences_reader.clone(),
            credentials_database.clone(),
        )?);

        let temporary_credential_provider = Arc::new(TemporaryCredentialProvider::<C>::new());
        let saved_devices_provider =
            Arc::new(SavedDevicesProviderImpl::<C, _>::new(credentials_database.clone(), keystore));
        let mut tls_auth_providers: HashMap<CredentialDomainKind, Arc<dyn TlsAuthProvider>> =
            HashMap::new();
        let _ = tls_auth_providers
            .insert(CredentialDomainKind::Identity, identity_credential_provider.clone());
        let _ = tls_auth_providers
            .insert(CredentialDomainKind::SavedDevice, saved_devices_provider.clone());

        let identity_handle_providers: Vec<Arc<dyn IdentityHandleProvider>> = vec![
            identity_credential_provider.clone(),
            saved_devices_provider.clone(),
            temporary_credential_provider.clone(),
        ];

        let mut credential_providers: HashMap<CredentialDomainKind, Arc<dyn CredentialProvider>> =
            HashMap::new();
        let _ = credential_providers
            .insert(CredentialDomainKind::Identity, identity_credential_provider.clone());
        let _ = credential_providers
            .insert(CredentialDomainKind::Temporary, temporary_credential_provider.clone());

        let credential_manager = Arc::new(CredentialManagerImpl::<C>::new(
            credential_providers,
            identity_handle_providers,
            identity_credential_provider.clone(),
            tls_auth_providers,
        ));

        let registered_idps =
            RegisteredIdentityProviders::new(identity_credential_provider.clone());

        let device_id = preferences_reader.borrow().device_id;
        let local_broadcast_session_id = Arc::new(RwLock::new(
            DeviceSettingsManager::<C>::generate_broadcast_session_id(&device_id),
        ));

        let device_settings = Arc::new(DeviceSettingsManager::new(
            preferences,
            preferences_reader,
            local_broadcast_session_id,
        ));

        identity_credential_provider.refresh_metadata()?;

        Ok(IdentityManagerImpl {
            credential_manager,
            identity_credential_provider,
            temporary_credential_provider,
            saved_devices_provider,
            registered_idps,
            device_settings,
            crypto_provider: PhantomData,
        })
    }
}
