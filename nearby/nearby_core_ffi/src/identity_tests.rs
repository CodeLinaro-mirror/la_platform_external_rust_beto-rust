// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::identity_adapter::RustIdentityProviderAdapter;
use crate::identity_types::{
    IdentityProviderEventSenderFfi, IdentityProviderFfi, IdentityUpdateHandleFfi,
    LocalDiscoveryCredentialSetFfi,
};
use crate::types::DeviceToDeviceErrorFfi;
use identity_provider::api::IdentityProvider;
use std::sync::{Arc, Mutex};

struct MockIdentityProviderFfi {
    registered_called: Arc<Mutex<bool>>,
    sign_called: Arc<Mutex<bool>>,
    update_creds_called: Arc<Mutex<bool>>,
}

impl MockIdentityProviderFfi {
    fn new() -> Self {
        Self {
            registered_called: Arc::new(Mutex::new(false)),
            sign_called: Arc::new(Mutex::new(false)),
            update_creds_called: Arc::new(Mutex::new(false)),
        }
    }
}

impl IdentityProviderFfi for MockIdentityProviderFfi {
    fn on_provider_registered(
        &self,
        _event_sender: std::sync::Arc<IdentityProviderEventSenderFfi>,
    ) {
        if let Ok(mut lock) = self.registered_called.lock() {
            *lock = true;
        }
    }

    fn sign(&self, _credential_id: i64, data: Vec<u8>) -> Result<Vec<u8>, DeviceToDeviceErrorFfi> {
        if let Ok(mut lock) = self.sign_called.lock() {
            *lock = true;
        }
        Ok(data)
    }

    fn update_local_discovery_credentials(
        &self,
        _local_discovery_credentials: Vec<LocalDiscoveryCredentialSetFfi>,
        handle: std::sync::Arc<IdentityUpdateHandleFfi>,
    ) {
        if let Ok(mut lock) = self.update_creds_called.lock() {
            *lock = true;
        }
        handle.on_complete(vec![]);
    }
}

#[tokio::test]
async fn test_adapter_registration() {
    let mock = MockIdentityProviderFfi::new();
    let registered_flag = mock.registered_called.clone();
    let mut adapter = RustIdentityProviderAdapter::new(Box::new(mock));

    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    adapter.on_provider_registered(tx).await;

    assert!(registered_flag.lock().is_ok_and(|g| *g));
}

#[tokio::test]
async fn test_adapter_sign() {
    let mock = MockIdentityProviderFfi::new();
    let sign_flag = mock.sign_called.clone();
    let adapter = RustIdentityProviderAdapter::new(Box::new(mock));

    let data = vec![1, 2, 3];
    let result = adapter.sign(123, &data);

    assert!(sign_flag.lock().is_ok_and(|g| *g));
    assert!(result.is_ok_and(|r| r == data));
}

#[tokio::test]
async fn test_adapter_update_creds() {
    let mock = MockIdentityProviderFfi::new();
    let update_flag = mock.update_creds_called.clone();
    let adapter = RustIdentityProviderAdapter::new(Box::new(mock));

    let result = adapter.update_local_discovery_credentials(std::collections::HashMap::new()).await;

    assert!(update_flag.lock().is_ok_and(|g| *g));
    assert!(result.is_ok());
}

struct MockIdentityManagerClient {
    register_called: Arc<Mutex<Option<identity_manager::types::IdentityProviderConfig>>>,
}

impl MockIdentityManagerClient {
    fn new() -> Self {
        Self { register_called: Arc::new(Mutex::new(None)) }
    }
}

#[async_trait::async_trait]
impl nearby_core::api::IdentityManagerClient for MockIdentityManagerClient {
    fn register_identity_provider(
        &self,
        _provider: Box<dyn identity_provider::api::IdentityProvider>,
        config: identity_manager::types::IdentityProviderConfig,
    ) {
        if let Ok(mut lock) = self.register_called.lock() {
            *lock = Some(config);
        }
    }

    async fn unregister_identity_provider(
        &self,
        _provider_name: unified_protocol_common::ProviderName,
    ) {
    }

    async fn set_settings(
        &self,
        _settings: identity_manager::types::Settings,
    ) -> Result<(), nearby_core::BetoCoreError> {
        Ok(())
    }

    fn get_settings(
        &self,
    ) -> Result<identity_manager::types::Settings, nearby_core::BetoCoreError> {
        Ok(identity_manager::types::Settings::default())
    }

    fn subscribe_to_settings_changes(&self) -> identity_manager::api::SettingsChangesReceiver {
        let (_tx, rx) = tokio::sync::mpsc::channel(10);
        identity_manager::api::SettingsChangesReceiver::new_for_test(rx)
    }

    async fn forget_saved_device(&self, _record_id: u64) -> Result<(), nearby_core::BetoCoreError> {
        Ok(())
    }
}

#[tokio::test]
#[allow(clippy::unwrap_used)]
async fn test_ffi_identity_manager_client_register_identity_provider() {
    let core_client = Arc::new(MockIdentityManagerClient::new());
    let register_flag = core_client.register_called.clone();
    let ffi_client = crate::api::IdentityManagerClientFfi::new(core_client);

    let mock_provider = MockIdentityProviderFfi::new();
    let config_ffi = crate::identity_types::IdentityProviderConfigFfi {
        provider_name: "test_provider".to_string(),
        visibility_scopes: vec![crate::types::VisibilityScopeFfi::Everyone],
    };

    ffi_client.register_identity_provider(Box::new(mock_provider), config_ffi);

    let lock = register_flag.lock().unwrap();
    let config = lock.as_ref().unwrap();
    assert_eq!(config.provider_name.0, "test_provider");
    assert_eq!(config.visibility_scopes.len(), 1);
    assert_eq!(
        config.visibility_scopes.first(),
        Some(&unified_protocol_common::VisibilityScope::Everyone)
    );
}

#[tokio::test]
#[allow(clippy::unwrap_used)]
async fn test_ffi_identity_manager_client_settings() {
    let core_client = Arc::new(MockIdentityManagerClient::new());
    let ffi_client = crate::api::IdentityManagerClientFfi::new(core_client);

    let settings_ffi = crate::types::SettingsFfi {
        device_name: "ffi_device".to_string(),
        device_profile_uri: Some("profile_uri".to_string()),
        max_background_visibility: crate::types::VisibilityScopeFfi::Contacts,
        is_saved_devices_enabled: true,
        is_background_visibility_enabled: false,
    };

    assert!(ffi_client.set_settings(settings_ffi).await.is_ok());
    assert!(ffi_client.get_settings().is_ok());
}
