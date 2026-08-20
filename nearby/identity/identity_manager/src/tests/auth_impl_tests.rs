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

#![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

use super::manager_impl_tests::MockIdentityProvider;
use crate::types::IdentityProviderConfig;
use crate::{
    api::{Authentication, IdentityManager as _},
    credentials::identity::provider::IdentityCredentialProviderImpl,
    errors::AuthenticationError,
    manager_impl::IdentityManagerImpl,
    types::IdentityHandle,
};
use chrono::Utc;
use credential_proto::proto::{
    BroadcastCredential, BroadcastCredentials, DiscoveryCredential, LocalCredentialBook,
    RemoteCredentialBook, VisibilityScope as ProtoVisibilityScope,
};
use crypto_provider_default::CryptoProviderImpl;
use identity_provider::api::IdentityProviderEvent;
use rstest::*;
use serial_test::serial;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;
use unified_protocol_common::{ProviderName, VisibilityScope};

const TEST_CREDENTIAL_ID: i64 = 123;
const KEY_SEED_LEN: usize = 32;
const CREDENTIAL_VALIDITY_MS: i64 = 2 * 60 * 60 * 1000; // 2 hours

pub(crate) struct TestEnv {
    pub(crate) identity_manager: IdentityManagerImpl<CryptoProviderImpl>,
}

impl TestEnv {
    async fn new() -> Self {
        let identity_manager = IdentityManagerImpl::<CryptoProviderImpl>::new().unwrap();
        Self { identity_manager }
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

    let captured_local_discovery_credentials = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured_local_discovery_credentials_clone = captured_local_discovery_credentials.clone();
    let _ = mock_provider
        .expect_update_local_discovery_credentials()
        .withf(move |_local_discovery_credentials| {
            captured_local_discovery_credentials_clone
                .lock()
                .unwrap()
                .push(_local_discovery_credentials.clone());
            true
        })
        .times(1..)
        .returning(|creds| {
            let flat: Vec<_> = creds.values().flatten().cloned().collect();
            Ok(flat)
        });
    let _ = mock_provider.expect_sign().returning(|_, _| Ok(vec![1, 2, 3]));

    identity_manager.register_identity_provider(
        Box::new(mock_provider),
        IdentityProviderConfig {
            provider_name: provider_name.clone(),
            visibility_scopes: vec![
                VisibilityScope::SelfScope,
                VisibilityScope::Family,
                VisibilityScope::Organization,
                VisibilityScope::Contacts,
            ],
        },
    );
    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    let captured_event_sender = captured_event_sender.lock().unwrap().clone();
    let captured_local_discovery_credentials =
        captured_local_discovery_credentials.lock().unwrap().clone();
    (captured_event_sender, captured_local_discovery_credentials)
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_authenticator_sign_pipes_active_credential(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();

    let (_, _) = register_test_identity_provider(provider_name.clone(), test_env).await;

    let handle = IdentityHandle::new(12345, provider_name.clone(), VisibilityScope::SelfScope);
    let data = b"test_data";

    let signature = test_env.identity_manager.sign(&handle, data);
    assert_eq!(signature.unwrap(), vec![1, 2, 3]);
}

fn compute_expected_hash(public_key: &[u8], salt: &[u8; 4]) -> u64 {
    use crypto_provider::hkdf::Hkdf;
    let hkdf = <CryptoProviderImpl as crypto_provider::CryptoProvider>::HkdfSha256::new(
        Some(salt),
        public_key,
    );
    let mut okm = [0u8; 8];
    hkdf.expand(b"UP_CertificateAuthoritiesHash", &mut okm).unwrap();
    u64::from_le_bytes(okm)
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_identity_proof(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let _ = register_test_identity_provider(provider_name.clone(), test_env).await;

    let now = Utc::now().timestamp_millis();
    let mut broadcast_credential = BroadcastCredential::new();
    broadcast_credential.set_id(TEST_CREDENTIAL_ID);
    broadcast_credential.set_key_seed(vec![0; KEY_SEED_LEN]);
    broadcast_credential.set_start_time_millis(now);
    broadcast_credential.set_end_time_millis(now + CREDENTIAL_VALIDITY_MS);

    let mut discovery_credential = DiscoveryCredential::new();
    discovery_credential.set_id(TEST_CREDENTIAL_ID);
    discovery_credential.set_key_seed(vec![0; KEY_SEED_LEN]);
    discovery_credential.set_visibility_scope(ProtoVisibilityScope::SelfGroup);
    discovery_credential.set_connection_signature_verification_key(vec![0; 32]);

    let mut local_book = LocalCredentialBook::new();
    let mut self_creds = BroadcastCredentials::new();
    self_creds.broadcast_credentials_mut().push(broadcast_credential);
    self_creds.converted_discovery_credentials_mut().push(discovery_credential.clone());
    let _ = local_book
        .local_credentials_mut()
        .insert(i32::from(ProtoVisibilityScope::SelfGroup), self_creds);

    test_env
        .identity_manager
        .identity_credential_provider
        .save_primed_credentials(&provider_name, local_book)
        .unwrap();
    test_env
        .identity_manager
        .identity_credential_provider
        .update_remote_credentials(&provider_name, vec![discovery_credential.clone()])
        .unwrap();

    let peer_identity_handle =
        IdentityHandle::new(TEST_CREDENTIAL_ID, provider_name.clone(), VisibilityScope::SelfScope);

    let proof = test_env.identity_manager.get_identity_proof(&peer_identity_handle);
    assert!(proof.is_ok(), "expected OK, got {proof:?}");
    let proof = proof.unwrap();

    let expected_hash = compute_expected_hash(
        discovery_credential.connection_signature_verification_key(),
        &proof.salt,
    );
    assert_eq!(proof.chosen_peer_identity, expected_hash);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_identity_proof_unsupported_domain(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;

    // Use a domain other than Identity (e.g. Temporary)
    let peer_identity_handle = IdentityHandle {
        credential_id: TEST_CREDENTIAL_ID,
        domain: crate::types::CredentialDomain::Temporary,
        visibility_scope: VisibilityScope::SelfScope,
        is_eligible_for_sdr_upgrade: false,
    };

    let proof = test_env.identity_manager.get_identity_proof(&peer_identity_handle);
    assert!(
        matches!(proof, Err(AuthenticationError::UnsupportedCredentialDomain)),
        "expected UnsupportedCredentialDomain, got {proof:?}"
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_sign_unsupported_domain(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;

    let handle = IdentityHandle {
        credential_id: TEST_CREDENTIAL_ID,
        domain: crate::types::CredentialDomain::SavedDevice,
        visibility_scope: VisibilityScope::SelfScope,
        is_eligible_for_sdr_upgrade: false,
    };
    let data = b"test_data";

    let signature = test_env.identity_manager.sign(&handle, data);
    assert!(
        matches!(signature, Err(AuthenticationError::AuthenticationSystemInternalError)),
        "expected AuthenticationSystemInternalError, got {signature:?}"
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_sign_temporary_credential_not_found(#[future] test_env: TestEnv) {
    let test_env = test_env.await;

    let handle = IdentityHandle {
        credential_id: TEST_CREDENTIAL_ID,
        domain: crate::types::CredentialDomain::Temporary,
        visibility_scope: VisibilityScope::SelfScope,
        is_eligible_for_sdr_upgrade: false,
    };
    let data = b"test_data";

    let signature = test_env.identity_manager.sign(&handle, data);
    assert!(
        matches!(
            signature,
            Err(AuthenticationError::CredentialsError(
                crate::errors::CredentialsError::CredentialNotFound
            ))
        ),
        "expected CredentialNotFound, got {signature:?}"
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_auth_flow_integrate(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let _ = register_test_identity_provider(provider_name.clone(), test_env).await;

    let now = Utc::now().timestamp_millis();

    let mut broadcast_credential = BroadcastCredential::new();
    broadcast_credential.set_id(TEST_CREDENTIAL_ID);
    broadcast_credential.set_key_seed(vec![0; KEY_SEED_LEN]);
    broadcast_credential.set_start_time_millis(now);
    broadcast_credential.set_end_time_millis(now + CREDENTIAL_VALIDITY_MS);

    let mut discovery_credential = DiscoveryCredential::new();
    discovery_credential.set_id(TEST_CREDENTIAL_ID);
    discovery_credential.set_key_seed(vec![0; KEY_SEED_LEN]);
    discovery_credential.set_visibility_scope(ProtoVisibilityScope::SelfGroup);
    discovery_credential.set_connection_signature_verification_key(vec![0; 32]);

    let mut local_book = LocalCredentialBook::new();
    let mut self_creds = BroadcastCredentials::new();
    self_creds.broadcast_credentials_mut().push(broadcast_credential);
    self_creds.converted_discovery_credentials_mut().push(discovery_credential.clone());
    let _ = local_book
        .local_credentials_mut()
        .insert(i32::from(ProtoVisibilityScope::SelfGroup), self_creds);

    test_env
        .identity_manager
        .identity_credential_provider
        .save_primed_credentials(&provider_name, local_book)
        .unwrap();
    test_env
        .identity_manager
        .identity_credential_provider
        .update_remote_credentials(&provider_name, vec![discovery_credential.clone()])
        .unwrap();

    let peer_identity_handle =
        IdentityHandle::new(TEST_CREDENTIAL_ID, provider_name.clone(), VisibilityScope::SelfScope);

    let proof = test_env.identity_manager.get_identity_proof(&peer_identity_handle).unwrap();

    let matched_local_identity = test_env
        .identity_manager
        .resolve_chosen_peer_identity(proof.salt, proof.chosen_peer_identity)
        .unwrap()
        .map(|matched| matched.handle);

    let match_result = test_env.identity_manager.match_identities_against_filter(
        proof.salt,
        matched_local_identity,
        &proof.filter,
    );
    assert!(match_result.is_ok(), "expected OK, got {match_result:?}");
    let match_result = match_result.unwrap();
    assert_eq!(match_result.raw_public_key.len(), 32);
    assert_eq!(
        match_result.raw_public_key.as_slice(),
        discovery_credential.connection_signature_verification_key()
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_match_identities_against_filter_sorting(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let _ = register_test_identity_provider(provider_name.clone(), test_env).await;

    let now = Utc::now().timestamp_millis();

    let mut cred_a = DiscoveryCredential::new();
    cred_a.set_id(101);
    cred_a.set_key_seed(vec![0; KEY_SEED_LEN]);
    cred_a.set_connection_signature_verification_key(vec![1; 32]);
    cred_a.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);
    cred_a.set_start_time_millis(now);
    cred_a.set_end_time_millis(now + CREDENTIAL_VALIDITY_MS);

    let mut cred_b = DiscoveryCredential::new();
    cred_b.set_id(102);
    cred_b.set_key_seed(vec![0; KEY_SEED_LEN]);
    cred_b.set_connection_signature_verification_key(vec![2; 32]);
    cred_b.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);
    cred_b.set_start_time_millis(now + 1000);
    cred_b.set_end_time_millis(now + 1000 + CREDENTIAL_VALIDITY_MS);

    let mut cred_c = DiscoveryCredential::new();
    cred_c.set_id(103);
    cred_c.set_key_seed(vec![0; KEY_SEED_LEN]);
    cred_c.set_connection_signature_verification_key(vec![3; 32]);
    cred_c.set_visibility_scope(ProtoVisibilityScope::SelfGroup);
    cred_c.set_start_time_millis(now);
    cred_c.set_end_time_millis(now + CREDENTIAL_VALIDITY_MS);

    let mut remote_book = RemoteCredentialBook::new();
    remote_book.self_remote_credentials_mut().push(cred_c.clone());
    remote_book.contacts_remote_credentials_mut().push(cred_a.clone());
    remote_book.contacts_remote_credentials_mut().push(cred_b.clone());

    let provider = test_env
        .identity_manager
        .identity_credential_provider
        .as_any()
        .downcast_ref::<IdentityCredentialProviderImpl<CryptoProviderImpl>>()
        .expect("should be IdentityCredentialProviderImpl");
    provider.credentials_storage.insert_remote_credentials(&provider_name, remote_book).unwrap();

    let salt = [1, 2, 3, 4];
    let chosen_peer_identity =
        compute_expected_hash(cred_c.connection_signature_verification_key(), &salt);

    let public_keys = vec![
        cred_a.connection_signature_verification_key().to_vec(),
        cred_b.connection_signature_verification_key().to_vec(),
        cred_c.connection_signature_verification_key().to_vec(),
    ];
    let filter =
        ssh_filter::Sshf32FilterWrapper::build_from_public_keys(&public_keys, &salt).unwrap();
    let filter_bytes = filter.to_bytes();

    let matched_local_identity = test_env
        .identity_manager
        .resolve_chosen_peer_identity(salt, chosen_peer_identity)
        .unwrap()
        .map(|matched| matched.handle);

    let match_result = test_env.identity_manager.match_identities_against_filter(
        salt,
        matched_local_identity,
        &filter_bytes,
    );
    assert!(match_result.is_ok(), "expected OK, got {match_result:?}");
    let match_result = match_result.unwrap();
    assert_eq!(match_result.handle.credential_id, 103);
    assert_eq!(match_result.raw_public_key.len(), 32);
    assert_eq!(
        match_result.raw_public_key.as_slice(),
        cred_c.connection_signature_verification_key()
    );

    let public_keys = vec![
        cred_a.connection_signature_verification_key().to_vec(),
        cred_b.connection_signature_verification_key().to_vec(),
    ];
    let filter =
        ssh_filter::Sshf32FilterWrapper::build_from_public_keys(&public_keys, &salt).unwrap();
    let filter_bytes = filter.to_bytes();

    let matched_local_identity = test_env
        .identity_manager
        .resolve_chosen_peer_identity(salt, chosen_peer_identity)
        .unwrap()
        .map(|matched| matched.handle);

    let match_result = test_env.identity_manager.match_identities_against_filter(
        salt,
        matched_local_identity,
        &filter_bytes,
    );
    assert!(match_result.is_ok(), "expected OK, got {match_result:?}");
    let match_result = match_result.unwrap();
    assert_eq!(match_result.handle.credential_id, 102);
    assert_eq!(match_result.raw_public_key.len(), 32);
    assert_eq!(
        match_result.raw_public_key.as_slice(),
        cred_b.connection_signature_verification_key()
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_match_identities_against_filter_empty_chosen_identity(
    #[future] mut test_env: TestEnv,
) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let _ = register_test_identity_provider(provider_name.clone(), test_env).await;

    let now = Utc::now().timestamp_millis();

    let mut cred_a = DiscoveryCredential::new();
    cred_a.set_id(101);
    cred_a.set_key_seed(vec![0; KEY_SEED_LEN]);
    cred_a.set_connection_signature_verification_key(vec![1; 32]);
    cred_a.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);
    cred_a.set_start_time_millis(now);
    cred_a.set_end_time_millis(now + CREDENTIAL_VALIDITY_MS);

    let mut cred_b = DiscoveryCredential::new();
    cred_b.set_id(102);
    cred_b.set_key_seed(vec![0; KEY_SEED_LEN]);
    cred_b.set_connection_signature_verification_key(vec![2; 32]);
    cred_b.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);
    cred_b.set_start_time_millis(now + 1000);
    cred_b.set_end_time_millis(now + 1000 + CREDENTIAL_VALIDITY_MS);

    let mut remote_book = RemoteCredentialBook::new();
    remote_book.contacts_remote_credentials_mut().push(cred_a.clone());
    remote_book.contacts_remote_credentials_mut().push(cred_b.clone());

    let provider = test_env
        .identity_manager
        .identity_credential_provider
        .as_any()
        .downcast_ref::<IdentityCredentialProviderImpl<CryptoProviderImpl>>()
        .expect("should be IdentityCredentialProviderImpl");
    provider.credentials_storage.insert_remote_credentials(&provider_name, remote_book).unwrap();

    let salt = [1, 2, 3, 4];

    let public_keys = vec![
        cred_a.connection_signature_verification_key().to_vec(),
        cred_b.connection_signature_verification_key().to_vec(),
    ];
    let filter =
        ssh_filter::Sshf32FilterWrapper::build_from_public_keys(&public_keys, &salt).unwrap();
    let filter_bytes = filter.to_bytes();

    let match_result =
        test_env.identity_manager.match_identities_against_filter(salt, None, &filter_bytes);

    assert!(match_result.is_ok(), "expected OK, got {match_result:?}");
    let match_result = match_result.unwrap();
    assert_eq!(match_result.handle.credential_id, 102);
    assert_eq!(match_result.raw_public_key.len(), 32);
    assert_eq!(
        match_result.raw_public_key.as_slice(),
        cred_b.connection_signature_verification_key()
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_resolve_chosen_peer_identity(#[future] mut test_env: TestEnv) {
    let test_env = &mut test_env.await;
    let provider_name = ProviderName::default();
    let _ = register_test_identity_provider(provider_name.clone(), test_env).await;

    let now = Utc::now().timestamp_millis();

    let mut broadcast_credential = BroadcastCredential::new();
    broadcast_credential.set_id(TEST_CREDENTIAL_ID);
    broadcast_credential.set_key_seed(vec![0; KEY_SEED_LEN]);
    broadcast_credential.set_start_time_millis(now);
    broadcast_credential.set_end_time_millis(now + CREDENTIAL_VALIDITY_MS);

    let mut discovery_credential = DiscoveryCredential::new();
    discovery_credential.set_id(TEST_CREDENTIAL_ID);
    discovery_credential.set_key_seed(vec![0; KEY_SEED_LEN]);
    discovery_credential.set_visibility_scope(ProtoVisibilityScope::SelfGroup);
    discovery_credential.set_connection_signature_verification_key(vec![0; 32]);

    let mut local_book = LocalCredentialBook::new();
    let mut self_creds = BroadcastCredentials::new();
    self_creds.broadcast_credentials_mut().push(broadcast_credential);
    self_creds.converted_discovery_credentials_mut().push(discovery_credential.clone());
    let _ = local_book
        .local_credentials_mut()
        .insert(i32::from(ProtoVisibilityScope::SelfGroup), self_creds);

    test_env
        .identity_manager
        .identity_credential_provider
        .save_primed_credentials(&provider_name, local_book)
        .unwrap();

    let salt = [1, 2, 3, 4];
    let expected_hash =
        compute_expected_hash(discovery_credential.connection_signature_verification_key(), &salt);

    // Test successful resolution
    let resolved =
        test_env.identity_manager.resolve_chosen_peer_identity(salt, expected_hash).unwrap();
    assert!(resolved.is_some());
    let resolved = resolved.unwrap();
    assert_eq!(resolved.handle.credential_id, TEST_CREDENTIAL_ID);
    assert_eq!(resolved.raw_public_key.len(), 32);
    assert_eq!(
        resolved.raw_public_key.as_slice(),
        discovery_credential.connection_signature_verification_key()
    );

    // Test resolution failure with wrong hash
    let resolved_wrong_hash =
        test_env.identity_manager.resolve_chosen_peer_identity(salt, expected_hash + 1).unwrap();
    assert!(resolved_wrong_hash.is_none());
}
