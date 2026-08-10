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

//! Integration tests for the encrypted identity manager.

#![cfg(feature = "test-utils")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crypto_provider_default::CryptoProviderImpl;
use identity_manager::{
    api::IdentityManager,
    get_identity_manager_for_test,
    types::{CredentialScope, IdentityProviderConfig, Settings},
};
use identity_provider::fake_provider::FakeIdentityProvider;
use rstest::*;
use serial_test::serial;
use std::sync::Arc;
use unified_protocol_common::{ProviderName, VisibilityScope};
use up_adv::credential::book::CredentialBook;

struct TestEnv {
    identity_manager: Arc<dyn IdentityManager>,
}

impl TestEnv {
    async fn new() -> Self {
        let identity_manager = Arc::new(
            get_identity_manager_for_test::<CryptoProviderImpl>()
                .expect("Failed to initialize test identity manager"),
        );
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

        identity_manager
            .set_settings(Settings {
                device_name: "test_device".to_string(),
                device_profile_uri: None,
                max_background_visibility: VisibilityScope::Everyone,
                is_saved_devices_enabled: false,
                is_background_visibility_enabled: false,
            })
            .await
            .expect("Failed to set settings");

        Self { identity_manager }
    }
}

async fn register_test_identity_provider(
    provider_name: ProviderName,
    test_env: &TestEnv,
) -> Arc<FakeIdentityProvider> {
    let fake_provider = Arc::new(FakeIdentityProvider::new());
    let config = IdentityProviderConfig {
        provider_name: provider_name.clone(),
        visibility_scopes: vec![VisibilityScope::SelfScope, VisibilityScope::Contacts],
    };
    test_env
        .identity_manager
        .register_identity_provider(Box::new((*fake_provider).clone()), config);

    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;
    fake_provider
}

#[fixture]
async fn test_env() -> TestEnv {
    TestEnv::new().await
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_encrypted_register_provider_and_credential_generation(#[future] test_env: TestEnv) {
    let test_env = test_env.await;
    let provider_name = ProviderName::default();

    let fake_provider = register_test_identity_provider(provider_name, &test_env).await;

    // Verify credentials were generated for the requested scopes
    let local_creds = fake_provider.get_local_credentials();
    assert!(!local_creds.is_empty());
    assert!(local_creds.contains_key(&VisibilityScope::SelfScope));
    assert!(local_creds.contains_key(&VisibilityScope::Contacts));

    // Verify credential manager can fetch them
    assert!(test_env
        .identity_manager
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(
            VisibilityScope::SelfScope
        ))
        .is_ok());
    assert!(test_env
        .identity_manager
        .get_broadcast_credentials(&CredentialScope::Identity(VisibilityScope::SelfScope))
        .is_ok());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_encrypted_remote_credential_injection(#[future] test_env: TestEnv) {
    let test_env = test_env.await;
    let provider_name = ProviderName::default();

    let fake_provider = register_test_identity_provider(provider_name, &test_env).await;

    // Fetch generated local credentials and inject them back as remote credentials
    let local_creds = fake_provider.get_local_credentials();
    let remote_creds_vec = local_creds.values().flat_map(|v| v.clone()).collect::<Vec<_>>();

    fake_provider.inject_remote_credentials(remote_creds_vec).await;
    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    // Verify remote credentials populate the discovery books
    let private_group_book = test_env
        .identity_manager
        .get_private_group_discovery_credential_book()
        .expect("Failed to get private group book");
    assert!(private_group_book.fixed_iter().count() > 0);
    assert!(private_group_book.standard_iter().count() > 0);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_encrypted_credential_rotation(#[future] test_env: TestEnv) {
    let test_env = test_env.await;
    let provider_name = ProviderName::default();

    let fake_provider = register_test_identity_provider(provider_name, &test_env).await;

    let initial_device_id = test_env.identity_manager.local_device_id();

    // Trigger self scope rotation (opt-out simulation)
    fake_provider.inject_rotate_credentials_event(VisibilityScope::SelfScope).await;
    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    let new_device_id = test_env.identity_manager.local_device_id();
    assert_ne!(initial_device_id, new_device_id, "Device ID should regenerate on self rotation");
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_encrypted_set_settings(#[future] test_env: TestEnv) {
    let test_env = test_env.await;
    let new_name = "encrypted_test_device";
    let settings = Settings {
        device_name: new_name.to_string(),
        device_profile_uri: None,
        max_background_visibility: VisibilityScope::Everyone,
        is_saved_devices_enabled: false,
        is_background_visibility_enabled: false,
    };
    assert!(test_env.identity_manager.set_settings(settings).await.is_ok());

    assert_eq!(test_env.identity_manager.local_device_name(), new_name);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_encrypted_rotate_broadcast_session_id(#[future] test_env: TestEnv) {
    let test_env = test_env.await;
    let initial_session_id = test_env.identity_manager.local_broadcast_session_id();

    test_env.identity_manager.rotate_broadcast_session_id();

    let new_session_id = test_env.identity_manager.local_broadcast_session_id();
    assert_ne!(initial_session_id, new_session_id);
}
