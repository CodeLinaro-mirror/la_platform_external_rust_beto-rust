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
#![allow(dead_code)]

pub(crate) mod builder;
pub(crate) mod device_settings;

use crate::credentials::lazy_book::LazyDiscoveryCredentialBook;
#[cfg(any(feature = "sqlite", feature = "test-fake", test))]
use crate::identity_storage::create_preferences_storage;
use crate::{
    api::IdentityManager,
    credentials::{
        credential_manager::CredentialManager,
        identity::{CredentialUpdateTrigger, IdentityCredential},
        saved_devices::SavedDevices,
        temporary::TemporaryCredential,
        KEY_SEED_LEN,
    },
    errors::IdentityManagerError,
    identity_storage::{PreferencesManager, DEVICE_ID_LENGTH},
    manager_impl::{builder::IdentityManagerBuilder, device_settings::DeviceSettingsManager},
    types::{
        BackgroundVisibilityChangedReceiver, BroadcastSessionId, CredentialScope,
        DiscoveryCredentialsChangesReceiver, IdentityHandle, IdentityProviderConfig,
        SavedDeviceRecord, Settings, StableDeviceId,
    },
    IDENTITY_TAG,
};
use async_trait::async_trait;
use credential_proto::proto::DeviceIdentityMetaData;
use crypto_provider::CryptoProvider;
use identity_provider::api::{IdentityProvider, IdentityProviderEvent};
use ldt_np_adv::V0Salt;
use std::{
    collections::HashMap,
    marker::PhantomData,
    sync::{Arc, RwLock},
};
use storage::{DatabaseStorage, PreferenceKeyValueStorage};
use tokio::{sync::mpsc, task::JoinHandle};
use unified_protocol_common::{DeviceType, ProviderName, VisibilityScope};
use up_adv::credential::{
    book::PrecalculatedOwnedCredentialBookWithId, fixed::FixedBroadcastCredential,
    standard::BroadcastCredential,
};

pub(crate) struct RegisteredIdentityProviders {
    pub(crate) providers: Arc<RwLock<HashMap<ProviderName, Arc<dyn IdentityProvider>>>>,
    pub(crate) local_update_senders:
        Arc<RwLock<HashMap<ProviderName, mpsc::Sender<Option<VisibilityScope>>>>>,
    pub(crate) tasks: Arc<RwLock<HashMap<ProviderName, JoinHandle<()>>>>,
    pub(crate) local_update_dispatcher: JoinHandle<()>,
}

impl RegisteredIdentityProviders {
    pub(crate) fn new(identity_credential_provider: Arc<dyn IdentityCredential>) -> Self {
        let local_update_senders = Arc::new(RwLock::new(HashMap::new()));
        let local_update_dispatcher =
            Self::spawn_dispatcher(identity_credential_provider, local_update_senders.clone());
        Self {
            providers: Arc::new(RwLock::new(HashMap::new())),
            local_update_senders,
            tasks: Arc::new(RwLock::new(HashMap::new())),
            local_update_dispatcher,
        }
    }

    #[allow(clippy::expect_used)]
    fn spawn_dispatcher(
        identity_credential_provider: Arc<dyn IdentityCredential>,
        local_update_senders: Arc<
            RwLock<HashMap<ProviderName, mpsc::Sender<Option<VisibilityScope>>>>,
        >,
    ) -> JoinHandle<()> {
        let mut local_discovery_credentials_changed_rx =
            identity_credential_provider.subscribe_local_discovery_credential_changes();
        tokio::spawn(async move {
            loop {
                match local_discovery_credentials_changed_rx.recv().await {
                    Ok(CredentialUpdateTrigger::Replenish(provider, scope)) => {
                        let senders = local_update_senders
                            .read()
                            .expect("RwLock for local_update_senders was poisoned");
                        if let Some(sender) = senders.get(&provider) {
                            if let Err(err) = sender.try_send(scope) {
                                log::warn!(target: IDENTITY_TAG, "Dispatcher failed to send to provider {provider:?}: {err}");
                            }
                        } else {
                            log::warn!(target: IDENTITY_TAG, "Dispatcher received event for unregistered provider: {provider:?}");
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        log::warn!(target: IDENTITY_TAG, "Dispatcher lagged by {n} events, broadcasting replenish all");
                        let senders = local_update_senders
                            .read()
                            .expect("RwLock for local_update_senders was poisoned");
                        for (provider, sender) in senders.iter() {
                            if let Err(err) = sender.try_send(None) {
                                log::warn!(target: IDENTITY_TAG, "Dispatcher failed to broadcast to provider {provider:?}: {err}");
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        log::error!(target: IDENTITY_TAG, "Dispatcher channel closed unexpectedly");
                        break;
                    }
                }
            }
        })
    }
}

impl Drop for RegisteredIdentityProviders {
    fn drop(&mut self) {
        #[allow(clippy::expect_used)]
        let tasks = self.tasks.read().expect("RwLock for tasks was poisoned");
        for task in tasks.values() {
            task.abort();
        }
        self.local_update_dispatcher.abort();
    }
}

/// Orchestration manager containing Decoupled SQLite permanent identity credentials.
pub struct IdentityManagerImpl<C: CryptoProvider>
where
    C: Sync,
{
    pub(crate) credential_manager: Arc<dyn CredentialManager>,
    pub(crate) identity_credential_provider: Arc<dyn IdentityCredential>,
    pub(crate) temporary_credential_provider: Arc<dyn TemporaryCredential>,
    pub(crate) saved_devices_provider: Arc<dyn SavedDevices>,
    pub(crate) registered_idps: RegisteredIdentityProviders,
    pub(crate) device_settings: Arc<DeviceSettingsManager<C>>,
    pub(crate) crypto_provider: PhantomData<C>,
}

impl<C: CryptoProvider + Send + Sync + 'static> IdentityManagerImpl<C> {
    /// Create new manager using default SQLite and preferences storage.
    #[cfg(any(feature = "sqlite", feature = "test-fake", test))]
    pub fn new() -> Result<Self, IdentityManagerError> {
        log::info!(target: IDENTITY_TAG, "Creating IdentityManagerImpl");
        let preferences_storage = create_preferences_storage()?;
        let credentials_storage =
            crate::identity_storage::credentials_database::create_database_storage()?;

        IdentityManagerBuilder::<C, _, _, _>::new()
            .with_preferences_storage(preferences_storage)
            .with_credentials_storage(credentials_storage)
            .with_keystore(keystore::DefaultKeyStoreImpl::<C>::default())
            .build()
    }

    /// Create new V2 manager with injected storage targets and keystore.
    pub fn new_with_storage<S, D, K>(
        preferences_storage: S,
        credentials_storage: D,
        keystore: K,
    ) -> Result<Self, IdentityManagerError>
    where
        S: PreferenceKeyValueStorage + 'static,
        D: DatabaseStorage + 'static,
        K: keystore::KeyStore<C> + 'static,
    {
        IdentityManagerBuilder::<C, _, _, _>::new()
            .with_preferences_storage(preferences_storage)
            .with_credentials_storage(credentials_storage)
            .with_keystore(keystore)
            .build()
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(
        preferences: Arc<tokio::sync::Mutex<dyn PreferencesManager>>,
        preferences_reader: tokio::sync::watch::Receiver<
            crate::identity_storage::IdentityManagerPreferences,
        >,
        credential_manager: Arc<dyn CredentialManager>,
        identity_credential_provider: Arc<dyn crate::credentials::identity::IdentityCredential>,
        temporary_credential_provider: Arc<dyn TemporaryCredential>,
        saved_devices_provider: Arc<dyn SavedDevices>,
    ) -> Self {
        log::debug!(target: IDENTITY_TAG, "Creating IdentityManagerImpl for test");
        let registered_idps =
            RegisteredIdentityProviders::new(identity_credential_provider.clone());

        let device_id = preferences_reader.borrow().device_id;
        let local_broadcast_session_id = Arc::new(std::sync::RwLock::new(
            DeviceSettingsManager::<C>::generate_broadcast_session_id(&device_id),
        ));

        let device_settings = Arc::new(DeviceSettingsManager::new(
            preferences,
            preferences_reader,
            local_broadcast_session_id,
        ));

        Self {
            credential_manager,
            identity_credential_provider,
            temporary_credential_provider,
            saved_devices_provider,
            registered_idps,
            device_settings,
            crypto_provider: PhantomData,
        }
    }

    async fn execute_replenish_flow(
        provider_name: ProviderName,
        scope: Option<VisibilityScope>,
        identity_credential_provider: Arc<dyn IdentityCredential>,
        provider: Arc<dyn IdentityProvider>,
    ) -> Result<(), IdentityManagerError> {
        let mut local_credential_book = identity_credential_provider
            .prepare_credentials_for_provider(&provider_name, scope)
            .map_err(|err| {
                log::error!("Failed to prepare credentials: {err:?}");
                IdentityManagerError::GenericError
            })?;

        let discovery_credentials =
            identity_credential_provider.expand_local_discovery_credentials(&local_credential_book);

        let primed_creds = provider
            .update_local_discovery_credentials(discovery_credentials)
            .await
            .map_err(|err| {
                log::error!("Failed to update local discovery credentials for {provider_name:?} with: {err:?}");
                IdentityManagerError::GenericError
            })?;

        let keys: Vec<i32> = local_credential_book.local_credentials().keys().collect();
        for key in keys {
            if let Some(mut broadcast_creds) =
                local_credential_book.local_credentials_mut().get_mut(key)
            {
                let num_creds = broadcast_creds.converted_discovery_credentials().len();
                for i in 0..num_creds {
                    if let Some(mut discovery_cred) =
                        broadcast_creds.converted_discovery_credentials_mut().get_mut(i)
                    {
                        if let Some(primed_cred) =
                            primed_creds.iter().find(|pc| pc.id() == discovery_cred.id())
                        {
                            discovery_cred.set_connection_signature_verification_key(
                                primed_cred.connection_signature_verification_key().to_vec(),
                            );
                        }
                    }
                }
            }
        }

        identity_credential_provider
            .save_primed_credentials(&provider_name, local_credential_book)
            .map_err(|err| {
                log::error!(
                    "Failed to save primed credentials for {provider_name:?} with: {err:?}"
                );
                IdentityManagerError::GenericError
            })?;

        log::info!(target: IDENTITY_TAG, "Provider task for {provider_name:?}: saved primed credentials");
        Ok(())
    }

    // Identity provider unregistration logic: This runs when a channel closes.
    async fn execute_unregister_logic(
        provider_name: ProviderName,
        providers: Arc<RwLock<HashMap<ProviderName, Arc<dyn IdentityProvider>>>>,
        preferences: Arc<tokio::sync::Mutex<dyn PreferencesManager>>,
        identity_credential_provider: Arc<dyn IdentityCredential>,
    ) {
        log::info!(target: IDENTITY_TAG, "Unregistering identity provider: {provider_name:?}");
        #[allow(clippy::expect_used)]
        let _ =
            providers.write().expect("RwLock for providers was poisoned").remove(&provider_name);

        let mut prefs_lock = preferences.lock().await;
        #[allow(clippy::expect_used)]
        if providers.read().expect("RwLock for providers was poisoned").is_empty() {
            log::info!(target: IDENTITY_TAG, "All registered IdPs have been unregistered, wiping out device ID.");
            if let Err(err) = prefs_lock.set_device_id([0; DEVICE_ID_LENGTH]) {
                log::error!(target: IDENTITY_TAG, "Failed to wipeout device ID with: {err}");
            }
        }

        let mut provider_visibilities =
            prefs_lock.subscribe().borrow().provider_visibilities.clone();
        let _ = provider_visibilities.remove(&provider_name.0);
        if let Err(err) = prefs_lock.set_provider_visibilities(provider_visibilities) {
            log::error!(target: IDENTITY_TAG, "Failed to update provider visibilities: {err}");
        }

        let _ = identity_credential_provider.wipeout_credentials(&provider_name, None).map_err(|err| {
            log::error!(target: IDENTITY_TAG, "Failed to wipeout credentials for {provider_name:?} with: {err}.");
        });

        log::info!(target: IDENTITY_TAG, "Successfully executed unregister logic for provider: {}", provider_name.0);
    }

    async fn execute_rotate_credentials(
        provider_name: ProviderName,
        visibility_scope: VisibilityScope,
        providers: Arc<RwLock<HashMap<ProviderName, Arc<dyn IdentityProvider>>>>,
        preferences: Arc<tokio::sync::Mutex<dyn PreferencesManager>>,
        identity_credential_provider: Arc<dyn IdentityCredential>,
    ) -> Result<(), IdentityManagerError> {
        let mut prefs_lock = preferences.lock().await;

        if visibility_scope == VisibilityScope::SelfScope {
            log::info!(
                target: IDENTITY_TAG,
                "Account has been opted out of cross-device settings, regenerating the device ID and rotating SELF scope credentials for all registered IdPs."
            );
            let device_id = DeviceSettingsManager::<C>::generate_device_id();
            if let Err(err) = prefs_lock.set_device_id(device_id) {
                log::error!(target: IDENTITY_TAG, "Failed to set device id with: {err}");
            }
            #[allow(clippy::expect_used)]
            for name in providers.read().expect("RwLock for providers was poisoned").keys() {
                let _ = identity_credential_provider
                    .wipeout_credentials(name, Some(VisibilityScope::SelfScope))
                    .map_err(|err| {
                        log::error!(target: IDENTITY_TAG, "Failed to wipeout credentials for {name:?} with: {err}.");
                    });
                identity_credential_provider
                    .replenish_credentials(name, Some(VisibilityScope::SelfScope))?;
            }
        } else {
            identity_credential_provider
                .wipeout_credentials(&provider_name, Some(visibility_scope))?;
            identity_credential_provider
                .replenish_credentials(&provider_name, Some(visibility_scope))?;
        }
        Ok(())
    }
}

#[async_trait]
impl<C: CryptoProvider + Send + Sync + 'static> IdentityManager for IdentityManagerImpl<C> {
    fn register_identity_provider(
        &self,
        mut provider: Box<dyn IdentityProvider>,
        config: IdentityProviderConfig,
    ) {
        log::info!(target: IDENTITY_TAG, "Registering identity provider with name: {:?}", config.provider_name);
        let (identity_provider_event_tx, mut identity_provider_event_rx) = mpsc::channel(10);
        let (local_discovery_credentials_changed_tx, mut local_discovery_credentials_changed_rx) =
            mpsc::channel(32);
        #[allow(clippy::expect_used)]
        let _ = self
            .registered_idps
            .local_update_senders
            .write()
            .expect("RwLock for local_update_senders was poisoned")
            .insert(config.provider_name.clone(), local_discovery_credentials_changed_tx);
        let cloned_providers = self.registered_idps.providers.clone();
        let cloned_local_update_senders = self.registered_idps.local_update_senders.clone();
        let cloned_tasks = self.registered_idps.tasks.clone();
        let cloned_preferences = self.device_settings.preferences.clone();
        let cloned_identity_credential_provider = self.identity_credential_provider.clone();
        let provider_name = config.provider_name.clone();
        let provider_name_for_map = provider_name.clone();

        let task = tokio::spawn(async move {
            let my_id = tokio::task::id();
            let mut device_id_generated = false;
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            {
                let mut prefs_lock = cloned_preferences.lock().await;
                if prefs_lock.subscribe().borrow().device_id == [0; DEVICE_ID_LENGTH] {
                    log::info!(target: IDENTITY_TAG, "Generating new device ID as none was found in preferences.");
                    let device_id = DeviceSettingsManager::<C>::generate_device_id();
                    if let Err(err) = prefs_lock.set_device_id(device_id) {
                        log::error!(
                            target: IDENTITY_TAG,
                            "Failed to set device id with: {err}, aborting provider registration."
                        );
                        return;
                    }
                    device_id_generated = true;
                }
            }

            // Pass the sender to the IdentityProvider so it can send events
            provider.on_provider_registered(identity_provider_event_tx).await;
            let provider_arc: Arc<dyn IdentityProvider> = Arc::from(provider);
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let _ = cloned_providers
                .write()
                .expect("RwLock for providers was poisoned")
                .insert(config.provider_name.clone(), provider_arc.clone());

            {
                let mut prefs_lock = cloned_preferences.lock().await;
                let mut provider_visibilities =
                    prefs_lock.subscribe().borrow().provider_visibilities.clone();
                let _ = provider_visibilities.insert(
                    config.provider_name.0.clone(),
                    config
                        .visibility_scopes
                        .iter()
                        .filter(|v| **v != VisibilityScope::Everyone)
                        .map(|v| match v {
                            VisibilityScope::SelfScope => 0,
                            VisibilityScope::Family => 1,
                            VisibilityScope::Organization => 2,
                            VisibilityScope::Contacts => 3,
                            VisibilityScope::Everyone => 4,
                        })
                        .collect(),
                );
                if let Err(err) = prefs_lock.set_provider_visibilities(provider_visibilities) {
                    log::error!(
                        target: IDENTITY_TAG,
                        "Failed to set provider visibilities with: {err}, aborting provider registration."
                    );
                    return;
                }
                if device_id_generated {
                    if let Err(err) = cloned_identity_credential_provider.refresh_metadata() {
                        log::error!(
                            target: IDENTITY_TAG,
                            "Failed to refresh metadata after generating device ID: {err:?}"
                        );
                    }
                }
                let _ = cloned_identity_credential_provider
                    .replenish_credentials(&provider_name, None)
                    .map_err(|err| {
                        log::error!(
                            target: IDENTITY_TAG,
                            "Failed to replenish credentials for {provider_name:?} with: {err}."
                        );
                    });
            }

            log::info!(target: IDENTITY_TAG, "Successfully registered provider: {}", config.provider_name.0);

            // Start polling for events (both FFI events and local credential update triggers)
            loop {
                tokio::select! {
                    event = identity_provider_event_rx.recv() => {
                        if let Some(event) = event {
                            match event {
                                IdentityProviderEvent::RemoteCredentialsSynced { remote_credentials } => {
                                    log::info!(target: IDENTITY_TAG, "Remote credentials synced for {provider_name:?} with size: {}", remote_credentials.len());
                                    if let Err(err) = cloned_identity_credential_provider
                                        .update_remote_credentials(&provider_name, remote_credentials)
                                    {
                                        log::error!(target: IDENTITY_TAG, "Failed to update remote credentials for {provider_name:?} with: {err}");
                                    };
                                }
                                IdentityProviderEvent::RotateCredentials(visibility_level) => {
                                    log::info!(target: IDENTITY_TAG, "Rotate credentials event for {provider_name:?} with visibility level: {visibility_level:?}");
                                    if let Err(err) = Self::execute_rotate_credentials(
                                        provider_name.clone(),
                                        visibility_level,
                                        cloned_providers.clone(),
                                        cloned_preferences.clone(),
                                        cloned_identity_credential_provider.clone(),
                                    )
                                    .await
                                    {
                                        log::error!(
                                            target: IDENTITY_TAG,
                                            "Failed to rotate credentials for {provider_name:?} with: {err}"
                                        );
                                    };
                                }
                            }
                        } else {
                            // Channel closed (proxy disconnected).
                            break;
                        }
                    }
                    scope_opt = local_discovery_credentials_changed_rx.recv() => {
                        match scope_opt {
                            Some(scope) => {
                                log::info!(target: IDENTITY_TAG, "Provider task for {provider_name:?}: received replenish trigger");
                                if let Err(err) = Self::execute_replenish_flow(
                                    provider_name.clone(),
                                    scope,
                                    cloned_identity_credential_provider.clone(),
                                    provider_arc.clone(),
                                ).await {
                                    log::error!("Failed to replenish credentials for {provider_name:?}: {err:?}");
                                }
                            }
                            None => {
                                log::error!(target: IDENTITY_TAG, "Provider task for {provider_name:?}: replenishment channel closed unexpectedly");
                                break;
                            }
                        }
                    }
                }
            }

            // Channel closed (proxy disconnected). Remove from the active map, but DO NOT wipe out credentials.
            log::info!(target: IDENTITY_TAG, "Identity Provider proxy disconnected: {provider_name:?}");
            #[allow(clippy::expect_used)]
            {
                let mut providers =
                    cloned_providers.write().expect("RwLock for providers was poisoned");
                if let Some(current_provider) = providers.get(&provider_name) {
                    if Arc::ptr_eq(current_provider, &provider_arc) {
                        let _ = providers.remove(&provider_name);
                        log::info!(target: IDENTITY_TAG, "Removed provider from active map: {provider_name:?}");
                    } else {
                        log::info!(target: IDENTITY_TAG, "Active provider for {provider_name:?} has changed, not removing.");
                    }
                }
            }
            #[allow(clippy::expect_used)]
            {
                let mut senders = cloned_local_update_senders
                    .write()
                    .expect("RwLock for local_update_senders was poisoned");
                let mut tasks = cloned_tasks.write().expect("RwLock for tasks was poisoned");
                if let Some(current_task) = tasks.get(&provider_name) {
                    if current_task.id() == my_id {
                        let _ = tasks.remove(&provider_name);
                        let _ = senders.remove(&provider_name);
                        log::info!(target: IDENTITY_TAG, "Removed task and sender from active maps: {provider_name:?}");
                    }
                }
            }
        });

        // Store the join handle to the task
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut tasks = self.registered_idps.tasks.write().expect("RwLock for tasks was poisoned");
        let _ = tasks.insert(provider_name_for_map, task);
    }

    async fn unregister_identity_provider(
        &self,
        provider_name: unified_protocol_common::ProviderName,
    ) {
        #[allow(clippy::expect_used)]
        let _ = self
            .registered_idps
            .local_update_senders
            .write()
            .expect("RwLock for local_update_senders was poisoned")
            .remove(&provider_name);

        Self::execute_unregister_logic(
            provider_name.clone(),
            self.registered_idps.providers.clone(),
            self.device_settings.preferences.clone(),
            self.identity_credential_provider.clone(),
        )
        .await;

        #[allow(clippy::expect_used)]
        if let Some(task) = self
            .registered_idps
            .tasks
            .write()
            .expect("RwLock for tasks was poisoned")
            .remove(&provider_name)
        {
            task.abort();
        }
    }

    async fn set_settings(&self, settings: Settings) -> Result<(), IdentityManagerError> {
        self.device_settings.set_settings(settings).await?;
        self.identity_credential_provider.refresh_metadata()?;
        Ok(())
    }

    fn get_settings(&self) -> Result<Settings, IdentityManagerError> {
        self.device_settings.get_settings()
    }

    fn subscribe_to_settings_changes(&self) -> crate::api::SettingsChangesReceiver {
        self.device_settings.subscribe_to_settings_changes()
    }

    fn subscribe_to_background_visibility_changes(&self) -> BackgroundVisibilityChangedReceiver {
        self.device_settings.subscribe_to_background_visibility_changes()
    }
    async fn forget_saved_device(&self, _record_id: u64) -> Result<(), IdentityManagerError> {
        log::info!(target: IDENTITY_TAG, "forget_saved_device called (stub)");
        Ok(())
    }

    fn local_device_name(&self) -> String {
        self.device_settings.local_device_name()
    }

    fn local_device_type(&self) -> DeviceType {
        self.device_settings.local_device_type()
    }

    fn local_device_id(&self) -> StableDeviceId {
        self.device_settings.local_device_id()
    }

    fn rotate_broadcast_session_id(&self) {
        log::info!(target: IDENTITY_TAG, "Rotating broadcast session id");
        self.device_settings.rotate_local_broadcast_session_id()
    }

    fn local_broadcast_session_id(&self) -> BroadcastSessionId {
        self.device_settings.get_local_broadcast_session_id()
    }

    fn encrypted_local_identity(&self) -> Option<Vec<u8>> {
        // TODO: implement encrypted local identity
        None
    }

    fn get_fixed_broadcast_credential_with_salt(
        &self,
        scope: &CredentialScope,
    ) -> Result<(FixedBroadcastCredential, V0Salt), crate::errors::CredentialsError> {
        self.credential_manager.get_fixed_broadcast_credential_with_salt(scope)
    }

    fn get_broadcast_credentials(
        &self,
        scope: &CredentialScope,
    ) -> Result<Vec<BroadcastCredential>, crate::errors::CredentialsError> {
        self.credential_manager.get_broadcast_credentials(scope)
    }

    fn get_remote_fih_key_seeds(
        &self,
    ) -> Result<Vec<[u8; KEY_SEED_LEN]>, crate::errors::CredentialsError> {
        self.credential_manager.get_remote_fih_key_seeds()
    }

    fn get_private_group_discovery_credential_book(
        &self,
    ) -> Result<
        std::sync::Arc<
            PrecalculatedOwnedCredentialBookWithId<crate::credentials::EncryptedMetadata>,
        >,
        crate::errors::CredentialsError,
    > {
        self.credential_manager.get_primary_discovery_credential_book()
    }

    fn get_frequent_contact_discovery_credential_book(
        &self,
    ) -> Result<
        std::sync::Arc<
            PrecalculatedOwnedCredentialBookWithId<crate::credentials::EncryptedMetadata>,
        >,
        crate::errors::CredentialsError,
    > {
        self.credential_manager.get_frequent_contact_discovery_credential_book()
    }

    fn get_on_demand_contact_discovery_credential_book(
        &self,
    ) -> Result<LazyDiscoveryCredentialBook, crate::errors::CredentialsError> {
        self.credential_manager.get_on_demand_contact_discovery_credential_book()
    }

    fn notify_contact_credential_used(&self, id: i64) {
        if let Some(handle) = self.credential_manager.get_identity_handle_from_id(id) {
            self.identity_credential_provider.notify_contact_credential_used(&handle);
        }
    }

    fn get_identity_handle_from_id(&self, id: i64) -> Option<IdentityHandle> {
        self.credential_manager.get_identity_handle_from_id(id)
    }

    fn get_local_saved_device_public_keys(
        &self,
        visibility_scope: &VisibilityScope,
    ) -> Result<Vec<Vec<u8>>, IdentityManagerError> {
        let identities = self
            .saved_devices_provider
            .get_active_local_identities()
            .map_err(|_| IdentityManagerError::GenericError)?;
        let mut results = Vec::new();
        for (handle, public_key) in identities {
            if &handle.visibility_scope == visibility_scope {
                results.push(public_key);
            }
        }
        Ok(results)
    }

    fn get_saved_device_records(
        &self,
        visibility_scope: &VisibilityScope,
    ) -> Result<Vec<SavedDeviceRecord>, IdentityManagerError> {
        let records = self
            .saved_devices_provider
            .get_active_saved_device_records()
            .map_err(|_| IdentityManagerError::GenericError)?;
        let mut results = Vec::new();
        for record in records {
            if let Some(handle) = self.get_identity_handle_from_id(record.record_id) {
                if &handle.visibility_scope == visibility_scope {
                    results.push(record);
                }
            }
        }
        Ok(results)
    }

    async fn broadcast_credentials_changed(&self) -> Result<VisibilityScope, IdentityManagerError> {
        let mut receiver = self.credential_manager.subscribe_broadcast_credential_changes();
        receiver.recv().await.map(Ok).unwrap_or(Err(IdentityManagerError::ChannelDropped))
    }

    fn subscribe_to_discovery_credentials_changes(&self) -> DiscoveryCredentialsChangesReceiver {
        DiscoveryCredentialsChangesReceiver::new(
            self.credential_manager.subscribe_remote_discovery_credential_changes(),
        )
    }

    fn generate_temp_credentials(
        &self,
        parent_handle: Option<IdentityHandle>,
        seed: &[u8],
    ) -> Result<IdentityHandle, crate::errors::CredentialsError> {
        self.temporary_credential_provider.generate_temp_credentials(parent_handle, seed)
    }

    fn generate_temp_signing_key_pair(
        &self,
    ) -> Result<(IdentityHandle, Vec<u8>), crate::errors::CredentialsError> {
        self.temporary_credential_provider.generate_temp_signing_key_pair()
    }

    fn attach_public_key_with_metadata(
        &self,
        handle: &IdentityHandle,
        public_key: &[u8],
        metadata: Option<DeviceIdentityMetaData>,
    ) -> Result<(), crate::errors::AuthenticationError> {
        self.temporary_credential_provider
            .attach_public_key_with_metadata(handle, public_key, metadata)
    }
}
