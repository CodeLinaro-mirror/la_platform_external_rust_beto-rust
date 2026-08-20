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
    errors::IdentityManagerError,
    identity_storage::{IdentityManagerPreferences, PreferencesManager, DEVICE_ID_LENGTH},
    types::{
        BackgroundVisibilityChangedReceiver, BroadcastSessionId, Settings, SettingsChangedEvent,
        StableDeviceId, BROADCAST_SESSION_HASH_SIZE, BROADCAST_SESSION_ID_SIZE,
        BROADCAST_SESSION_SALT_SIZE,
    },
    IDENTITY_TAG,
};
use crypto_provider::{hkdf::Hkdf, CryptoProvider, CryptoRng};
use std::{
    marker::PhantomData,
    sync::{Arc, RwLock},
};
use tokio::{sync::watch, task::JoinHandle};
use unified_protocol_common::{DeviceType, VisibilityScope};

pub(crate) struct DeviceSettingsManager<C: CryptoProvider> {
    pub(crate) preferences: Arc<tokio::sync::Mutex<dyn PreferencesManager>>,
    pub(crate) preferences_reader: watch::Receiver<IdentityManagerPreferences>,
    pub(crate) settings_listeners:
        Arc<RwLock<Vec<tokio::sync::mpsc::Sender<SettingsChangedEvent>>>>,
    pub(crate) local_broadcast_session_id: Arc<RwLock<BroadcastSessionId>>,
    pub(crate) background_visibility_sender: watch::Sender<bool>,
    _preferences_watcher_handle: JoinHandle<()>,
    crypto_provider: PhantomData<C>,
}

impl<C: CryptoProvider> DeviceSettingsManager<C> {
    pub fn new(
        preferences: Arc<tokio::sync::Mutex<dyn PreferencesManager>>,
        preferences_reader: watch::Receiver<IdentityManagerPreferences>,
        local_broadcast_session_id: Arc<RwLock<BroadcastSessionId>>,
    ) -> Self {
        let (background_visibility_sender, _) =
            watch::channel(preferences_reader.borrow().is_background_visibility_enabled);

        let mut preferences_reader_clone = preferences_reader.clone();
        let background_visibility_sender_clone = background_visibility_sender.clone();
        let _preferences_watcher_handle = tokio::spawn(async move {
            while preferences_reader_clone.changed().await.is_ok() {
                let val =
                    preferences_reader_clone.borrow_and_update().is_background_visibility_enabled;
                let _ = background_visibility_sender_clone.send_if_modified(|old_val| {
                    if *old_val != val {
                        *old_val = val;
                        true
                    } else {
                        false
                    }
                });
            }
        });
        Self {
            preferences,
            preferences_reader,
            settings_listeners: Arc::new(RwLock::new(Vec::new())),
            local_broadcast_session_id,
            background_visibility_sender,
            _preferences_watcher_handle,
            crypto_provider: PhantomData,
        }
    }

    pub fn generate_device_id() -> [u8; DEVICE_ID_LENGTH] {
        let mut rng = C::CryptoRng::new();
        let mut bytes = [0u8; DEVICE_ID_LENGTH];
        rng.fill(&mut bytes);
        bytes
    }

    pub fn generate_broadcast_session_id(
        device_id_bytes: &[u8; DEVICE_ID_LENGTH],
    ) -> BroadcastSessionId {
        let mut rng = C::CryptoRng::new();
        let mut salt = [0u8; BROADCAST_SESSION_SALT_SIZE];
        rng.fill(&mut salt);

        let hkdf = C::HkdfSha256::new(Some(&salt), device_id_bytes);
        let mut id_hash = [0u8; BROADCAST_SESSION_HASH_SIZE];
        #[allow(clippy::expect_used)]
        hkdf.expand(&[], &mut id_hash).expect("HKDF expand must succeed");

        let mut bytes = [0u8; BROADCAST_SESSION_ID_SIZE];
        bytes[0..BROADCAST_SESSION_SALT_SIZE].copy_from_slice(&salt);
        bytes[BROADCAST_SESSION_SALT_SIZE..BROADCAST_SESSION_ID_SIZE].copy_from_slice(&id_hash);
        BroadcastSessionId::new(bytes)
    }

    #[allow(clippy::expect_used)]
    pub(crate) fn rotate_local_broadcast_session_id(&self) {
        let device_id = self.preferences_reader.borrow().device_id;
        let new_broadcast_session_id = Self::generate_broadcast_session_id(&device_id);
        *self
            .local_broadcast_session_id
            .write()
            .expect("RwLock for local_broadcast_session_id was poisoned") =
            new_broadcast_session_id;
    }

    pub(crate) fn get_local_broadcast_session_id(&self) -> BroadcastSessionId {
        #[allow(clippy::expect_used)]
        *self
            .local_broadcast_session_id
            .read()
            .expect("RwLock for local_broadcast_session_id was poisoned")
    }

    pub(crate) fn preferences(&self) -> watch::Receiver<IdentityManagerPreferences> {
        self.preferences_reader.clone()
    }

    #[allow(dead_code)]
    pub(crate) fn broadcast_settings_change(&self, event: SettingsChangedEvent) {
        log::info!(target: IDENTITY_TAG, "Broadcasting settings change: {event:?}");
        #[allow(clippy::expect_used)]
        let mut listeners =
            self.settings_listeners.write().expect("RwLock for settings_listeners was poisoned");
        listeners.retain(|tx| {
            match tx.try_send(event.clone()) {
                Ok(_) => true,
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                    log::debug!(target: IDENTITY_TAG, "Pruning closed settings listener");
                    false
                }
                Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                    log::warn!(target: IDENTITY_TAG, "Failed to send settings event to listener (full)");
                    true
                }
            }
        });
    }

    pub(crate) async fn set_settings(
        &self,
        settings: Settings,
    ) -> Result<(), IdentityManagerError> {
        log::info!(target: IDENTITY_TAG, "set_settings called: {settings:?}");
        let mut prefs_lock = self.preferences.lock().await;
        prefs_lock.set_device_name(settings.device_name.clone())?;
        let uri_str =
            settings.device_profile_uri.as_ref().map(|u| u.to_string()).unwrap_or_default();
        prefs_lock.set_device_profile_uri(uri_str)?;
        prefs_lock.set_max_background_visibility(settings.max_background_visibility as u32)?;
        prefs_lock.set_is_saved_devices_enabled(settings.is_saved_devices_enabled)?;
        prefs_lock
            .set_is_background_visibility_enabled(settings.is_background_visibility_enabled)?;
        Ok(())
    }

    pub(crate) fn get_settings(&self) -> Result<Settings, IdentityManagerError> {
        log::info!(target: IDENTITY_TAG, "get_settings called");
        let prefs = self.preferences_reader.borrow();
        let max_background_visibility = match prefs.max_background_visibility {
            1 => VisibilityScope::Family,
            2 => VisibilityScope::Organization,
            3 => VisibilityScope::Contacts,
            4 => VisibilityScope::Everyone,
            _ => VisibilityScope::SelfScope,
        };
        let device_profile_uri = if prefs.device_profile_uri.is_empty() {
            None
        } else {
            url::Url::parse(&prefs.device_profile_uri).ok()
        };
        Ok(Settings {
            device_name: prefs.device_name.clone(),
            device_profile_uri,
            max_background_visibility,
            is_saved_devices_enabled: prefs.is_saved_devices_enabled,
            is_background_visibility_enabled: prefs.is_background_visibility_enabled,
        })
    }

    pub(crate) fn subscribe_to_settings_changes(&self) -> crate::api::SettingsChangesReceiver {
        log::info!(target: IDENTITY_TAG, "subscribe_to_settings_changes called");
        let (tx, rx) = tokio::sync::mpsc::channel(10);
        #[allow(clippy::expect_used)]
        self.settings_listeners
            .write()
            .expect("RwLock for settings_listeners was poisoned")
            .push(tx);
        crate::api::SettingsChangesReceiver::new(rx)
    }

    pub(crate) fn subscribe_to_background_visibility_changes(
        &self,
    ) -> BackgroundVisibilityChangedReceiver {
        log::info!(target: IDENTITY_TAG, "subscribe_to_background_visibility_changes called");
        BackgroundVisibilityChangedReceiver::new(self.background_visibility_sender.subscribe())
    }
    pub(crate) fn local_device_name(&self) -> String {
        self.preferences().borrow().device_name.clone()
    }

    pub(crate) fn local_device_type(&self) -> DeviceType {
        self.preferences().borrow().device_type.try_into().unwrap_or_default()
    }

    pub(crate) fn local_device_id(&self) -> StableDeviceId {
        StableDeviceId::new(self.preferences_reader.borrow().device_id)
    }
}

impl<C: CryptoProvider> Drop for DeviceSettingsManager<C> {
    fn drop(&mut self) {
        self._preferences_watcher_handle.abort();
    }
}
