#![allow(clippy::unwrap_used)]
// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

use crate::{
    api::IdentityManager,
    credentials::{
        credential_manager::CredentialManager,
        credential_manager_impl::CredentialManagerImpl,
        identity::provider::IdentityCredentialProviderImpl,
        providers::{CredentialProvider, IdentityHandleProvider},
        saved_devices::provider::SavedDevicesProviderImpl,
        temporary::provider::TemporaryCredentialProvider,
    },
    identity_storage::{
        credentials_database::CredentialsDatabase, IdentityManagerPreferences, PreferencesManager,
    },
    manager_impl::IdentityManagerImpl,
    tests::{fake_credentials::FakeCredentialsStorage, fake_preferences::FakePreferencesManager},
    types::{CredentialDomainKind, CredentialScope, IdentityProviderConfig, Settings},
};
use async_trait::async_trait;
use credential_proto::proto::{DiscoveryCredential, VisibilityScope as ProtoVisibilityScope};
use crypto_provider_default::CryptoProviderImpl;
use identity_provider::api::{IdentityProvider, IdentityProviderError, IdentityProviderEvent};
use keystore::DefaultKeyStoreImpl;
use mockall::mock;
use rstest::*;
use serial_test::serial;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex as StdMutex},
};
use tokio::sync::{mpsc, watch, Mutex};
use unified_protocol_common::{ProviderName, VisibilityScope};
use up_adv::credential::book::CredentialBook;
use url::Url;

mock! {
    pub IdentityProvider {}
    #[async_trait]
    impl IdentityProvider for IdentityProvider {
        async fn on_provider_registered(
            &mut self,
            event_sender: mpsc::Sender<IdentityProviderEvent>,
        );

        fn sign(
            &self,
            credential_id: i64,
            data: &[u8],
        ) -> Result<Vec<u8>, IdentityProviderError>;

        async fn update_local_discovery_credentials(
            &self,
            local_discovery_credentials: HashMap<VisibilityScope, Vec<DiscoveryCredential>>,
        ) -> Result<Vec<DiscoveryCredential>, IdentityProviderError>;
    }
}

pub struct DroppingIdentityProvider;

#[async_trait]
impl IdentityProvider for DroppingIdentityProvider {
    // This impl will drop the sender channel after 1 sec to simulate the process of an identity provider app unregistering in a prod environment.
    async fn on_provider_registered(&mut self, event_sender: mpsc::Sender<IdentityProviderEvent>) {
        // Logically, a real provider would store this.
        // Our test impl drops it 1 second after the call returns to induce the unregistration logic for testing.
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            tokio::time::sleep(tokio::time::Duration::from_millis(1000)).await;
            drop(event_sender);
        });
    }

    async fn update_local_discovery_credentials(
        &self,
        _local_discovery_credentials: HashMap<VisibilityScope, Vec<DiscoveryCredential>>,
    ) -> Result<Vec<DiscoveryCredential>, IdentityProviderError> {
        Ok(vec![])
    }

    fn sign(&self, _credential_id: i64, _data: &[u8]) -> Result<Vec<u8>, IdentityProviderError> {
        Ok(vec![])
    }
}

pub(crate) struct TestEnv {
    pub(crate) identity_manager: IdentityManagerImpl<CryptoProviderImpl>,
    pub(crate) credential_manager: Arc<CredentialManagerImpl<CryptoProviderImpl>>,
    pub(crate) preferences_reader: watch::Receiver<IdentityManagerPreferences>,
    pub(crate) temporary_credential_provider: Arc<TemporaryCredentialProvider<CryptoProviderImpl>>,
    pub(crate) credentials_storage: Arc<dyn CredentialsDatabase>,
}

impl TestEnv {
    async fn new() -> Self {
        let preferences_manager = FakePreferencesManager::default();
        let preferences_reader = preferences_manager.subscribe();
        let credentials_database = Arc::new(FakeCredentialsStorage::new());
        let identity_credential_provider = Arc::new(
            IdentityCredentialProviderImpl::<CryptoProviderImpl>::new(
                preferences_reader.clone(),
                credentials_database.clone(),
            )
            .unwrap(),
        );
        let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();
        let saved_devices_provider =
            Arc::new(SavedDevicesProviderImpl::<CryptoProviderImpl, _>::new(
                credentials_database.clone(),
                keystore,
            ));
        let temporary_credential_provider =
            Arc::new(TemporaryCredentialProvider::<CryptoProviderImpl>::new());

        let mut tls_auth_providers: HashMap<
            CredentialDomainKind,
            Arc<dyn crate::credentials::providers::TlsAuthProvider>,
        > = HashMap::new();
        let _ = tls_auth_providers
            .insert(CredentialDomainKind::Identity, identity_credential_provider.clone());
        let _ = tls_auth_providers
            .insert(CredentialDomainKind::SavedDevice, saved_devices_provider.clone());

        let mut credential_providers: HashMap<CredentialDomainKind, Arc<dyn CredentialProvider>> =
            HashMap::new();
        let _ = credential_providers
            .insert(CredentialDomainKind::Identity, identity_credential_provider.clone());
        let _ = credential_providers
            .insert(CredentialDomainKind::Temporary, temporary_credential_provider.clone());

        let identity_handle_providers: Vec<Arc<dyn IdentityHandleProvider>> = vec![
            identity_credential_provider.clone(),
            saved_devices_provider.clone(),
            temporary_credential_provider.clone(),
        ];

        let credential_manager = Arc::new(CredentialManagerImpl::new(
            credential_providers,
            identity_handle_providers,
            identity_credential_provider.clone(),
            tls_auth_providers,
        ));

        let identity_manager = IdentityManagerImpl::new_for_test(
            Arc::new(Mutex::new(preferences_manager)),
            preferences_reader.clone(),
            credential_manager.clone(),
            identity_credential_provider.clone(),
            temporary_credential_provider.clone(),
            saved_devices_provider.clone(),
        );
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

        assert!(identity_manager
            .set_settings(Settings {
                device_name: "test_device".to_string(),
                device_profile_uri: None,
                max_background_visibility: VisibilityScope::Everyone,
                is_saved_devices_enabled: false,
                is_background_visibility_enabled: false,
            })
            .await
            .is_ok());

        Self {
            identity_manager,
            credential_manager,
            preferences_reader,
            temporary_credential_provider,
            credentials_storage: credentials_database,
        }
    }
}

#[fixture]
pub(crate) async fn test_env() -> TestEnv {
    TestEnv::new().await
}

pub(crate) async fn register_test_identity_provider(
    provider_name: ProviderName,
    test_env: &mut TestEnv,
) -> (
    Option<mpsc::Sender<IdentityProviderEvent>>,
    Vec<HashMap<VisibilityScope, Vec<DiscoveryCredential>>>,
) {
    let identity_manager = &mut test_env.identity_manager;
    let captured_event_sender = Arc::new(std::sync::Mutex::new(None));
    let mut mock_provider = MockIdentityProvider::new();
    let captured_event_sender_clone = captured_event_sender.clone();
    let _ = mock_provider
        .expect_on_provider_registered()
        .withf(move |_event_sender| {
            *captured_event_sender_clone.lock().unwrap() = Some(_event_sender.clone());
            true
        })
        .times(1)
        .return_const(());
    // NOTE: we expect `on_discovery_credentials_updated` to be triggered twice:
    // 1. triggered when the provider is registered.
    // 2. triggered when the IdentityPreferences are created for the first time,
    // as this generates a default device name which changes metadata and leads to local creds update.
    let captured_creds = Arc::new(StdMutex::new(Vec::new()));
    let captured_creds_clone = captured_creds.clone();
    let _ = mock_provider.expect_update_local_discovery_credentials().times(1..).returning(
        move |creds| {
            let flat: Vec<_> = creds.values().flatten().cloned().collect();
            captured_creds_clone.lock().unwrap().push(creds);
            Ok(flat)
        },
    );
    let _ = mock_provider.expect_sign().returning(|_, _| Ok(vec![1, 2, 3]));

    let config = IdentityProviderConfig {
        provider_name: provider_name.clone(),
        visibility_scopes: vec![VisibilityScope::SelfScope, VisibilityScope::Contacts],
    };
    identity_manager.register_identity_provider(Box::new(mock_provider), config);

    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    let mut sender_guard = captured_event_sender.lock().unwrap();
    let creds_guard = captured_creds.lock().unwrap();
    (sender_guard.take(), creds_guard.clone())
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_register_default_identity_provider(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let (sender, local_discovery_creds) =
        register_test_identity_provider(provider_name.clone(), test_env).await;

    assert!(sender.is_some());
    assert_eq!(local_discovery_creds.len(), 1);

    // Check that credentials were generated on demand
    let visibility_scope = VisibilityScope::SelfScope;
    let credential_manager = test_env.credential_manager.clone();
    assert!(credential_manager
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(visibility_scope))
        .is_ok());
    assert!(credential_manager
        .get_broadcast_credentials(&CredentialScope::Identity(visibility_scope))
        .is_ok());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_update_credentials_propagates_signature_keys(#[future] mut test_env: TestEnv) {
    let test_env = test_env.await;
    let provider_name = ProviderName::default();

    let mut mock_provider = MockIdentityProvider::new();
    let captured_event_sender = Arc::new(std::sync::Mutex::new(None));
    let captured_event_sender_clone = captured_event_sender.clone();
    let _ = mock_provider
        .expect_on_provider_registered()
        .withf(move |_event_sender| {
            *captured_event_sender_clone.lock().unwrap() = Some(_event_sender.clone());
            true
        })
        .times(1)
        .return_const(());

    let expected_signature_key = vec![42; 32];
    let expected_signature_key_clone = expected_signature_key.clone();

    let _ = mock_provider.expect_update_local_discovery_credentials().times(1..).returning(
        move |creds| {
            let mut flat: Vec<_> = creds.values().flatten().cloned().collect();
            let target_id = flat.first().map(|c| c.id());
            if let Some(id) = target_id {
                for c in &mut flat {
                    if c.id() == id {
                        c.set_connection_signature_verification_key(
                            expected_signature_key_clone.clone(),
                        );
                    }
                }
            }
            Ok(flat)
        },
    );
    let _ = mock_provider.expect_sign().returning(|_, _| Ok(vec![1, 2, 3]));

    let config = IdentityProviderConfig {
        provider_name: provider_name.clone(),
        visibility_scopes: vec![VisibilityScope::SelfScope, VisibilityScope::Contacts],
    };

    test_env.identity_manager.register_identity_provider(Box::new(mock_provider), config);

    // Poll storage until key is updated or timeout
    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(2);
    let mut found = false;
    while start.elapsed() < timeout {
        if let Ok(stored_book) = test_env.credentials_storage.get_local_credentials(&provider_name)
        {
            for (_key, broadcast_creds) in stored_book.local_credentials() {
                for discovery_cred in broadcast_creds.converted_discovery_credentials() {
                    if discovery_cred.connection_signature_verification_key()
                        == expected_signature_key.as_slice()
                    {
                        found = true;
                        break;
                    }
                }
                if found {
                    break;
                }
            }
        }
        if found {
            break;
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
    }
    assert!(found, "Modified signature key not found in stored credentials after timeout");
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_unregister_default_identity_provider(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let config = IdentityProviderConfig {
        provider_name: provider_name.clone(),
        visibility_scopes: vec![VisibilityScope::SelfScope, VisibilityScope::Contacts],
    };

    let identity_manager = &mut test_env.identity_manager;
    let dropping_provider = DroppingIdentityProvider {};
    identity_manager.register_identity_provider(Box::new(dropping_provider), config);

    // Check that credentials exist before sender is dropped.
    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
    let visibility_scope = VisibilityScope::SelfScope;
    {
        let credential_manager = test_env.credential_manager.clone();
        assert!(credential_manager
            .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(visibility_scope))
            .is_ok());
    }

    // Check that credentials still exist after sender is dropped.
    tokio::time::sleep(tokio::time::Duration::from_millis(1000)).await;

    {
        let credential_manager = test_env.credential_manager.clone();
        assert!(credential_manager
            .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(visibility_scope))
            .is_ok());
    }

    // Explicitly unregister
    identity_manager.unregister_identity_provider(provider_name).await;

    // Check that credentials were wiped out.
    {
        let credential_manager = test_env.credential_manager.clone();
        assert!(credential_manager
            .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(visibility_scope))
            .is_err());
    }
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_set_and_get_settings_with_profile_uri(#[future] test_env: TestEnv) {
    let test_env = test_env.await;
    let manager = &test_env.identity_manager;

    let settings = Settings {
        device_name: "new_name".to_string(),
        device_profile_uri: Some(Url::parse("https://example.com/image.png").unwrap()),
        max_background_visibility: VisibilityScope::Contacts,
        is_saved_devices_enabled: true,
        is_background_visibility_enabled: false,
    };

    assert!(manager.set_settings(settings.clone()).await.is_ok());

    let retrieved_settings = manager.get_settings().unwrap();
    assert_eq!(retrieved_settings, settings);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_set_and_get_settings_without_profile_uri(#[future] test_env: TestEnv) {
    let test_env = test_env.await;
    let manager = &test_env.identity_manager;

    let settings = Settings {
        device_name: "new_name".to_string(),
        device_profile_uri: None,
        max_background_visibility: VisibilityScope::Contacts,
        is_saved_devices_enabled: true,
        is_background_visibility_enabled: true,
    };

    assert!(manager.set_settings(settings.clone()).await.is_ok());

    let retrieved_settings = manager.get_settings().unwrap();
    assert_eq!(retrieved_settings, settings);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_remote_credentials_synced_event_triggers_update(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let (sender, _) = register_test_identity_provider(provider_name, test_env).await;
    #[allow(clippy::expect_used)]
    let identity_provider_event_sender = sender.expect("provider should successfully register");
    let mut cred = DiscoveryCredential::new();
    cred.set_key_seed([14; 32].to_vec());
    cred.set_identity_token_hmac_key_v0([15; 32].to_vec());
    cred.set_encrypted_metadata_bytes_v0(b"v0_contact_meta2".to_vec());
    cred.set_identity_token_short_salt_adv_hmac_key_v1([16; 32].to_vec());
    cred.set_identity_token_extended_salt_adv_hmac_key_v1([17; 32].to_vec());
    cred.set_encrypted_metadata_bytes_v1(b"v1_contact_meta2".to_vec());
    cred.set_visibility_scope(ProtoVisibilityScope::SelfGroup);

    let event = IdentityProviderEvent::RemoteCredentialsSynced { remote_credentials: vec![cred] };
    identity_provider_event_sender.send(event).await.unwrap();

    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    let remote_creds_book =
        test_env.credential_manager.get_primary_discovery_credential_book().unwrap();
    assert_eq!(remote_creds_book.fixed_iter().count(), 1);
    assert_eq!(remote_creds_book.standard_iter().count(), 1);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_local_discovery_credentials_changed_event_triggers_update(
    #[future] mut test_env: TestEnv,
) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let device_name = "test-device".to_string();
    let captured_event_sender = Arc::new(std::sync::Mutex::new(None));
    let mut mock_provider = MockIdentityProvider::new();
    let captured_event_sender_clone = captured_event_sender.clone();
    let _ = mock_provider
        .expect_on_provider_registered()
        .withf(move |_event_sender| {
            *captured_event_sender_clone.lock().unwrap() = Some(_event_sender.clone());
            true
        })
        .times(1)
        .return_const(());
    // NOTE: we expect `on_discovery_credentials_updated` to be triggered twice:
    // 1. triggered when the provider is registered.
    // 2. triggered when the IdentityPreferences are created for the first time,
    // as this generates a default device name which changes metadata and leads to local creds update.
    let captured_creds = Arc::new(StdMutex::new(Vec::new()));
    let captured_creds_clone = captured_creds.clone();
    let _ = mock_provider.expect_update_local_discovery_credentials().times(2).returning(
        move |creds| {
            let flat: Vec<_> = creds.values().flatten().cloned().collect();
            captured_creds_clone.lock().unwrap().push(creds);
            Ok(flat)
        },
    );

    let config = IdentityProviderConfig {
        provider_name: provider_name.clone(),
        visibility_scopes: vec![VisibilityScope::SelfScope, VisibilityScope::Contacts],
    };

    let mut rx = test_env.credential_manager.subscribe_broadcast_credential_changes();
    let identity_manager = &mut test_env.identity_manager;
    identity_manager.register_identity_provider(Box::new(mock_provider), config);
    let _ = rx.recv().await;

    let settings = Settings {
        device_name: device_name.clone(),
        device_profile_uri: None,
        max_background_visibility: VisibilityScope::Everyone,
        is_saved_devices_enabled: false,
        is_background_visibility_enabled: false,
    };
    assert!(test_env.identity_manager.set_settings(settings).await.is_ok());

    let _ = rx.recv().await;

    let creds_guard = captured_creds.lock().unwrap();
    assert_eq!(creds_guard.len(), 2);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_rotate_credentials_self_regenerates_device_id(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let (sender_opt, _) = register_test_identity_provider(provider_name.clone(), test_env).await;
    let sender = sender_opt.unwrap();

    let initial_device_id = test_env.preferences_reader.borrow().device_id;

    // Rotate self credentials
    sender
        .send(IdentityProviderEvent::RotateCredentials(VisibilityScope::SelfScope))
        .await
        .unwrap();

    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    let new_device_id = test_env.preferences_reader.borrow().device_id;
    assert_ne!(
        initial_device_id, new_device_id,
        "Device ID should change after self scope rotation"
    );

    // Verify credentials are valid (replenished)
    let credential_manager = test_env.credential_manager.clone();
    assert!(credential_manager
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(
            VisibilityScope::SelfScope
        ))
        .is_ok());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_rotate_credentials_non_self_preserves_device_id(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let (sender_opt, _) = register_test_identity_provider(provider_name.clone(), test_env).await;
    let sender = sender_opt.unwrap();

    let initial_device_id = test_env.preferences_reader.borrow().device_id;

    // Rotate contacts credentials
    sender.send(IdentityProviderEvent::RotateCredentials(VisibilityScope::Contacts)).await.unwrap();

    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    let new_device_id = test_env.preferences_reader.borrow().device_id;
    assert_eq!(
        initial_device_id, new_device_id,
        "Device ID should NOT change after non-self scope rotation"
    );

    // Verify credentials are valid (replenished)
    let credential_manager = test_env.credential_manager.clone();
    assert!(credential_manager
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(
            VisibilityScope::Contacts
        ))
        .is_ok());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_hierarchical_credential_distribution(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();

    let captured_event_sender = Arc::new(std::sync::Mutex::new(None));
    let mut mock_provider = MockIdentityProvider::new();
    let captured_event_sender_clone = captured_event_sender.clone();
    let _ = mock_provider
        .expect_on_provider_registered()
        .withf(move |_event_sender| {
            *captured_event_sender_clone.lock().unwrap() = Some(_event_sender.clone());
            true
        })
        .times(1)
        .return_const(());

    let captured_creds = Arc::new(StdMutex::new(Vec::new()));
    let captured_creds_clone = captured_creds.clone();
    let _ = mock_provider.expect_update_local_discovery_credentials().times(1..).returning(
        move |creds| {
            let flat: Vec<_> = creds.values().flatten().cloned().collect();
            captured_creds_clone.lock().unwrap().push(creds);
            Ok(flat)
        },
    );
    let _ = mock_provider.expect_sign().returning(|_, _| Ok(vec![1, 2, 3]));

    let config = IdentityProviderConfig {
        provider_name: provider_name.clone(),
        visibility_scopes: vec![VisibilityScope::SelfScope, VisibilityScope::Contacts],
    };
    test_env.identity_manager.register_identity_provider(Box::new(mock_provider), config);

    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    let creds_list = captured_creds.lock().unwrap().clone();
    assert!(!creds_list.is_empty());

    let latest_creds = creds_list.last().unwrap();

    assert!(latest_creds.contains_key(&VisibilityScope::SelfScope));
    assert!(latest_creds.contains_key(&VisibilityScope::Contacts));

    let self_creds = latest_creds.get(&VisibilityScope::SelfScope).unwrap();
    let contacts_creds = latest_creds.get(&VisibilityScope::Contacts).unwrap();

    assert_eq!(contacts_creds.len(), 6);
    assert_eq!(self_creds.len(), 12);

    for cred in self_creds {
        assert_eq!(cred.visibility_scope(), ProtoVisibilityScope::SelfGroup);
    }

    for cred in contacts_creds {
        assert_eq!(cred.visibility_scope(), ProtoVisibilityScope::ContactsGroup);
    }

    let contact_ids: std::collections::HashSet<i64> =
        contacts_creds.iter().map(|c| c.id()).collect();
    let self_ids: std::collections::HashSet<i64> = self_creds.iter().map(|c| c.id()).collect();

    let common_ids: std::collections::HashSet<_> =
        self_ids.intersection(&contact_ids).cloned().collect();
    assert_eq!(common_ids.len(), 6);
    assert_eq!(common_ids, contact_ids);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_v2_ephemeral_identity_delegation_to_provider(#[future] test_env: TestEnv) {
    let test_env = test_env.await;

    // 1. Verify underlying temporary_credential_provider is initially empty
    assert_eq!(test_env.temporary_credential_provider.active_entries_count(), 0);

    // 2. Call generate_temp_signing_key_pair on identity_manager
    let (handle, raw_pub_key) = test_env.identity_manager.generate_temp_signing_key_pair().unwrap();

    // Verify the active entries count on the underlying provider increased to 1
    assert_eq!(test_env.temporary_credential_provider.active_entries_count(), 1);

    // Verify the handle belongs to the Temporary domain
    assert!(matches!(handle.domain, crate::types::CredentialDomain::Temporary));

    // 3. Call generate_temp_credentials on identity_manager with a seed
    let seed = b"test_derivation_seed";
    let derived_handle =
        test_env.identity_manager.generate_temp_credentials(Some(handle.clone()), seed).unwrap();
    assert_eq!(handle, derived_handle);

    let temp_creds = test_env
        .identity_manager
        .get_broadcast_credentials(&CredentialScope::Temporary(handle.clone()))
        .unwrap();
    let temp_cred = temp_creds.first().unwrap();
    assert!(!temp_cred.key_seed.iter().all(|&b| b == 0));

    let fake_temp_handle = crate::types::IdentityHandle {
        credential_id: 999,
        domain: crate::types::CredentialDomain::Temporary,
        visibility_scope: VisibilityScope::Contacts,
        is_eligible_for_sdr_upgrade: false,
    };
    assert!(test_env
        .identity_manager
        .get_broadcast_credentials(&CredentialScope::Temporary(fake_temp_handle))
        .is_err());

    // Verify that the underlying temporary_credential_provider successfully tracks the derived entry
    assert_eq!(
        test_env.temporary_credential_provider.get_identity_handle_from_id(handle.credential_id),
        Some(handle.clone())
    );

    // 4. Call generate_temp_credentials on identity_manager for Responder (None)
    let responder_handle = test_env.identity_manager.generate_temp_credentials(None, seed).unwrap();

    assert_eq!(test_env.temporary_credential_provider.active_entries_count(), 2);

    // 5. Call attach_public_key on identity_manager for Responder
    test_env
        .identity_manager
        .attach_public_key_with_metadata(&responder_handle, &raw_pub_key, None)
        .unwrap();
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_v2_ephemeral_identity_signing_routing(#[future] test_env: TestEnv) {
    use crate::api::Authentication;

    let test_env = test_env.await;

    // 1. Generate valid temporary credentials on identity_manager
    let (handle, _) = test_env.identity_manager.generate_temp_signing_key_pair().unwrap();

    // 2. Sign data via Authentication trait method and verify success
    let payload = b"ephemeral connection handshake payload";
    let signature = test_env.identity_manager.sign(&handle, payload).unwrap();
    assert!(!signature.is_empty());

    // 3. Attempt to sign with a fake non-existent handle
    let fake_handle = crate::types::IdentityHandle {
        credential_id: 99999,
        domain: crate::types::CredentialDomain::Temporary,
        visibility_scope: VisibilityScope::SelfScope,
        is_eligible_for_sdr_upgrade: false,
    };

    let error_res = test_env.identity_manager.sign(&fake_handle, payload);
    assert!(
        matches!(
            error_res,
            Err(crate::errors::AuthenticationError::CredentialsError(
                crate::errors::CredentialsError::CredentialNotFound
            ))
        ),
        "expected CredentialNotFound, got {error_res:?}"
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_background_visibility_setting_default(#[future] test_env: TestEnv) {
    let test_env = test_env.await;
    let manager = &test_env.identity_manager;
    let retrieved_settings = manager.get_settings().unwrap();
    assert!(!retrieved_settings.is_background_visibility_enabled);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_saved_device_apis(#[future] test_env: TestEnv) {
    let test_env = test_env.await;
    let (handle, public_key) = test_env
        .identity_manager
        .saved_devices_provider
        .generate_saved_device_record(VisibilityScope::Contacts)
        .unwrap();

    // Before attaching peer key, it should be in active local public keys (gated by start/end time)
    let local_keys = test_env
        .identity_manager
        .get_local_saved_device_public_keys(&VisibilityScope::Contacts)
        .unwrap();
    assert_eq!(local_keys.first(), Some(&public_key));

    // But get_saved_device_records should not return it yet because it's not complete (missing peer key)
    let records =
        test_env.identity_manager.get_saved_device_records(&VisibilityScope::Contacts).unwrap();
    assert_eq!(records.len(), 0);

    // Attach peer key
    let peer_pk = vec![5u8; 32];
    test_env.identity_manager.saved_devices_provider.attach_public_key(&handle, &peer_pk).unwrap();

    // Now it should be complete and returned by get_saved_device_records
    let records =
        test_env.identity_manager.get_saved_device_records(&VisibilityScope::Contacts).unwrap();
    assert_eq!(records.first().map(|r| r.record_id), Some(handle.credential_id));
    assert_eq!(records.first().map(|r| &r.peer_public_key), Some(&peer_pk));
    assert!(records.first().map(|r| r.peer_metadata.is_none()).unwrap_or(false));
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_double_registration_does_not_disconnect(#[future] test_env: TestEnv) {
    let mut test_env = test_env.await;
    let provider_name = ProviderName("com.google.android.gms".to_string());

    // 1. Register first provider
    let (sender1, _) = register_test_identity_provider(provider_name.clone(), &mut test_env).await;
    assert!(sender1.is_some());

    // Verify it is in the map
    {
        let providers = test_env.identity_manager.registered_idps.providers.read().unwrap();
        assert!(providers.contains_key(&provider_name));
    }

    // 2. Register second provider (should overwrite first in map)
    let (sender2, _) = register_test_identity_provider(provider_name.clone(), &mut test_env).await;
    assert!(sender2.is_some());

    // Verify it is still in the map (now it should be the second one)
    {
        let providers = test_env.identity_manager.registered_idps.providers.read().unwrap();
        assert!(providers.contains_key(&provider_name));
    }

    // 3. Drop sender1 (simulates GC of the first registration's Java proxy)
    drop(sender1);

    // Wait for the first task to exit and run cleanup
    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    // Verify it is STILL in the map (because of fix, loop 1 shouldn't have removed it)
    {
        let providers = test_env.identity_manager.registered_idps.providers.read().unwrap();
        assert!(
            providers.contains_key(&provider_name),
            "Provider was incorrectly removed after dropping sender1"
        );
    }

    // 4. Drop sender2 (simulates GC of the second registration's Java proxy)
    drop(sender2);

    // Wait for the second task to exit
    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    // Verify it is now REMOVED from the map
    {
        let providers = test_env.identity_manager.registered_idps.providers.read().unwrap();
        assert!(
            !providers.contains_key(&provider_name),
            "Provider was not removed after dropping sender2"
        );
    }
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_set_settings_unchanged_no_refresh(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();

    let mut rx = test_env.credential_manager.subscribe_broadcast_credential_changes();

    // Register a provider to ensure there are credentials to refresh.
    // This will trigger an initial `Replenish` and generate a broadcast.
    let (_sender, _) = register_test_identity_provider(provider_name.clone(), test_env).await;

    // Consume the initial credentials broadcast to prove save_primed_credentials finished
    // and the `inner` state (including `provider_names`) has fully reloaded.
    assert!(rx.recv().await.is_ok());

    // First settings change (different from default)
    let settings_1 = Settings {
        device_name: "new_name".to_string(),
        device_profile_uri: Some(Url::parse("https://example.com/image.png").unwrap()),
        max_background_visibility: VisibilityScope::Contacts,
        is_saved_devices_enabled: true,
        is_background_visibility_enabled: false,
    };

    assert!(test_env.identity_manager.set_settings(settings_1.clone()).await.is_ok());

    // We should receive a notification because settings changed.
    assert!(rx.recv().await.is_ok());

    // Second settings change with identical parameters
    assert!(test_env.identity_manager.set_settings(settings_1).await.is_ok());

    // We should NOT receive any notification because settings are unchanged.
    // We use a timeout to verify no message is received.
    let result = tokio::time::timeout(tokio::time::Duration::from_millis(100), rx.recv()).await;
    assert!(
        result.is_err(),
        "Received unexpected credential change notification for unchanged settings"
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_concurrent_rotation(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let (sender_opt, _) = register_test_identity_provider(provider_name.clone(), test_env).await;
    let sender = sender_opt.unwrap();

    let credential_manager = test_env.credential_manager.clone();
    assert!(credential_manager
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(
            VisibilityScope::SelfScope
        ))
        .is_ok());
    assert!(credential_manager
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(
            VisibilityScope::Contacts
        ))
        .is_ok());

    sender
        .send(IdentityProviderEvent::RotateCredentials(VisibilityScope::SelfScope))
        .await
        .unwrap();
    sender.send(IdentityProviderEvent::RotateCredentials(VisibilityScope::Contacts)).await.unwrap();

    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    assert!(
        credential_manager
            .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(
                VisibilityScope::SelfScope
            ))
            .is_ok(),
        "SELF credentials lost after concurrent rotation"
    );
    assert!(
        credential_manager
            .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(
                VisibilityScope::Contacts
            ))
            .is_ok(),
        "CONTACTS credentials lost after concurrent rotation"
    );
}
