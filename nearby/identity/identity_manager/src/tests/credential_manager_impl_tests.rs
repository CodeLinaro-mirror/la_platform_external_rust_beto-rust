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

#![allow(clippy::unwrap_used, clippy::panic, irrefutable_let_patterns)]

use super::{fake_credentials::FakeCredentialsStorage, fake_preferences::FakePreferencesManager};
use crate::credentials::{
    credential_manager::CredentialManager as _,
    credential_manager_impl::CredentialManagerImpl,
    identity::provider::IdentityCredentialProviderImpl,
    identity::{CredentialUpdateTrigger, IdentityCredential},
    providers::{CredentialProvider, IdentityCredentialProvider as _, IdentityHandleProvider},
    KEY_SEED_LEN,
};
use crate::identity_storage::{credentials_database::CredentialsDatabase, PreferencesManager};
use crate::types::{CredentialDomain, CredentialDomainKind, CredentialScope, IdentityHandle};
use credential_proto::proto::{
    BroadcastCredential, BroadcastCredentials, DiscoveryCredential, LocalCredentialBook,
    RemoteCredentialBook, VisibilityScope as ProtoVisibilityScope,
};
use crypto_provider_default::CryptoProviderImpl;
use ldt_np_adv::{V0_IDENTITY_TOKEN_LEN, V0_SALT_LEN};
use rstest::*;
use serial_test::serial;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{broadcast, watch};
use unified_protocol_common::{ProviderName, VisibilityScope};
use up_adv::{credential::book::CredentialBook as _, v0::IDENTITY_TOKEN_LEN};

const FAKE_CREDENTIAL_ID: i64 = 1;
const FILLER_BYTE_V0: u8 = 101;
const CREDENTIAL_VERSION: i64 = 3;
const EXPECTED_NUM_LOCAL_CREDENTIALS: usize = 6;

fn mock_provider2() -> ProviderName {
    ProviderName("test_provider2".to_string())
}

fn mock_default_provider() -> ProviderName {
    ProviderName::default()
}

fn self_key_seed() -> [u8; 32] {
    [1; 32]
}

fn contacts_key_seed() -> [u8; 32] {
    [2; 32]
}

fn self_remote_key_seed1() -> [u8; 32] {
    [0; 32]
}

fn self_remote_key_seed2() -> [u8; 32] {
    [4; 32]
}

fn contacts_remote_key_seed1() -> [u8; 32] {
    [10; 32]
}

fn contacts_remote_key_seed2() -> [u8; 32] {
    [14; 32]
}

/// Creates a dummy credential pair with only the time fields populated.
fn create_fake_credential_pair(
    start_time_millis: i64,
    end_time_millis: i64,
) -> (BroadcastCredential, DiscoveryCredential) {
    let mut broadcast_credential = BroadcastCredential::new();
    broadcast_credential.set_id(FAKE_CREDENTIAL_ID);
    broadcast_credential.set_key_seed(vec![0; KEY_SEED_LEN]);
    broadcast_credential.set_identity_token_v0(vec![FILLER_BYTE_V0; V0_IDENTITY_TOKEN_LEN]);
    broadcast_credential.set_identity_token_v1(vec![2; IDENTITY_TOKEN_LEN]);
    broadcast_credential.set_start_time_millis(start_time_millis);
    broadcast_credential.set_end_time_millis(end_time_millis);
    broadcast_credential.set_credential_version(CREDENTIAL_VERSION);

    let mut discovery_credential = DiscoveryCredential::new();
    discovery_credential.set_id(1);
    discovery_credential.set_identity_token_hmac_key_v0([1; KEY_SEED_LEN].to_vec());
    discovery_credential.set_encrypted_metadata_bytes_v0(b"v0_meta".to_vec());
    discovery_credential.set_identity_token_short_salt_adv_hmac_key_v1([2; 32].to_vec());
    discovery_credential.set_identity_token_extended_salt_adv_hmac_key_v1([3; 32].to_vec());
    discovery_credential.set_encrypted_metadata_bytes_v1(b"v1_meta".to_vec());
    discovery_credential.set_connection_signature_verification_key(vec![4; KEY_SEED_LEN]);
    discovery_credential.set_start_time_millis(start_time_millis);
    discovery_credential.set_end_time_millis(end_time_millis);
    (broadcast_credential, discovery_credential)
}

fn assert_creds_eq<T: std::fmt::Debug>(left: &[T], right: &[T]) {
    assert_eq!(format!("{left:?}"), format!("{right:?}"));
}

fn mock_remote_credentials(
    provider_name: &ProviderName,
    key_seed: [u8; 32],
    scope: ProtoVisibilityScope,
    id: i64,
) -> [DiscoveryCredential; 1] {
    let (
        identity_token_hmac_key_v0,
        encrypted_metadata_bytes_v0,
        identity_token_short_salt_adv_hmac_key_v1,
        identity_token_extended_salt_adv_hmac_key_v1,
        encrypted_metadata_bytes_v1,
    ) = match scope {
        ProtoVisibilityScope::SelfGroup => (
            [1; 32].to_vec(),
            b"v0_meta".to_vec(),
            [2; 32].to_vec(),
            [3; 32].to_vec(),
            b"v1_meta".to_vec(),
        ),
        ProtoVisibilityScope::ContactsGroup => (
            [11; 32].to_vec(),
            b"v0_contact_meta".to_vec(),
            [12; 32].to_vec(),
            [13; 32].to_vec(),
            b"v1_contact_meta".to_vec(),
        ),
        _ => panic!("unsupported visibility scope for mock"),
    };
    let mut cred = DiscoveryCredential::new();
    cred.set_id(id);
    cred.set_key_seed(key_seed.to_vec());
    cred.set_identity_token_hmac_key_v0(identity_token_hmac_key_v0);
    cred.set_encrypted_metadata_bytes_v0(encrypted_metadata_bytes_v0);
    cred.set_identity_token_short_salt_adv_hmac_key_v1(identity_token_short_salt_adv_hmac_key_v1);
    cred.set_identity_token_extended_salt_adv_hmac_key_v1(
        identity_token_extended_salt_adv_hmac_key_v1,
    );
    cred.set_encrypted_metadata_bytes_v1(encrypted_metadata_bytes_v1);
    cred.set_connection_signature_verification_key(vec![4; KEY_SEED_LEN]);
    cred.set_visibility_scope(scope);
    cred.set_provider_name(provider_name.0.clone());
    [cred]
}

struct TestEnv {
    provider: Arc<IdentityCredentialProviderImpl<CryptoProviderImpl>>,
    registry: CredentialManagerImpl<CryptoProviderImpl>,
    credentials_storage: Arc<FakeCredentialsStorage>,
    local_discovery_credentials_changed: broadcast::Receiver<CredentialUpdateTrigger>,
    remote_discovery_credential_changes: watch::Receiver<()>,
}

impl TestEnv {
    fn new() -> Self {
        let credentials_storage = Arc::new(FakeCredentialsStorage::new());
        let now = chrono::Utc::now().timestamp_millis();
        let (mut self_broadcast_cred, mut self_discovery_cred) =
            create_fake_credential_pair(now, now + 1000 * 60 * 60 * 24);
        self_broadcast_cred.set_key_seed(self_key_seed().to_vec());
        self_discovery_cred.set_key_seed(self_key_seed().to_vec());
        self_discovery_cred.set_visibility_scope(ProtoVisibilityScope::SelfGroup);
        let mut contacts_broadcast_cred = self_broadcast_cred.clone();
        let mut contacts_discovery_cred = self_discovery_cred.clone();
        contacts_broadcast_cred.set_key_seed(contacts_key_seed().to_vec());
        contacts_discovery_cred.set_key_seed(contacts_key_seed().to_vec());
        contacts_discovery_cred.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);

        // Add local creds to default provider.
        let mut default_local_book = LocalCredentialBook::new();

        let mut self_creds = BroadcastCredentials::new();
        self_creds.broadcast_credentials_mut().push(self_broadcast_cred.clone());
        self_creds.converted_discovery_credentials_mut().push(self_discovery_cred.clone());
        let _ = default_local_book
            .local_credentials_mut()
            .insert(i32::from(ProtoVisibilityScope::SelfGroup), self_creds);

        let mut contact_creds = BroadcastCredentials::new();
        contact_creds.broadcast_credentials_mut().push(contacts_broadcast_cred);
        contact_creds.converted_discovery_credentials_mut().push(contacts_discovery_cred);
        let _ = default_local_book
            .local_credentials_mut()
            .insert(i32::from(ProtoVisibilityScope::ContactsGroup), contact_creds);
        credentials_storage
            .insert_local_credentials(&mock_default_provider(), default_local_book)
            .unwrap();

        let mut provider2_local_book = LocalCredentialBook::new();
        let mut p2_self_bc = self_broadcast_cred.clone();
        p2_self_bc.set_id(FAKE_CREDENTIAL_ID + 100);
        let mut p2_self_dc = self_discovery_cred.clone();
        p2_self_dc.set_id(FAKE_CREDENTIAL_ID + 100);

        let mut p2_self_creds = BroadcastCredentials::new();
        p2_self_creds.broadcast_credentials_mut().push(p2_self_bc);
        p2_self_creds.converted_discovery_credentials_mut().push(p2_self_dc);
        let _ = provider2_local_book
            .local_credentials_mut()
            .insert(i32::from(ProtoVisibilityScope::SelfGroup), p2_self_creds);

        credentials_storage
            .insert_local_credentials(&mock_provider2(), provider2_local_book)
            .unwrap();

        // Add remote credentials for both providers.
        let mut default_remote_book = RemoteCredentialBook::new();
        default_remote_book.self_remote_credentials_mut().extend(mock_remote_credentials(
            &mock_default_provider(),
            self_remote_key_seed1(),
            ProtoVisibilityScope::SelfGroup,
            1,
        ));
        default_remote_book.contacts_remote_credentials_mut().extend(mock_remote_credentials(
            &mock_default_provider(),
            contacts_remote_key_seed1(),
            ProtoVisibilityScope::ContactsGroup,
            2,
        ));
        credentials_storage
            .insert_remote_credentials(&mock_default_provider(), default_remote_book)
            .unwrap();

        let mut provider2_remote_book = RemoteCredentialBook::new();
        provider2_remote_book.self_remote_credentials_mut().extend(mock_remote_credentials(
            &mock_provider2(),
            self_remote_key_seed2(),
            ProtoVisibilityScope::SelfGroup,
            3,
        ));
        provider2_remote_book.contacts_remote_credentials_mut().extend(mock_remote_credentials(
            &mock_provider2(),
            contacts_remote_key_seed2(),
            ProtoVisibilityScope::ContactsGroup,
            4,
        ));
        credentials_storage
            .insert_remote_credentials(&mock_provider2(), provider2_remote_book)
            .unwrap();

        let mut provider_visibilities = HashMap::new();
        let _ = provider_visibilities.insert(
            mock_default_provider().0,
            vec![
                i32::from(ProtoVisibilityScope::SelfGroup),
                i32::from(ProtoVisibilityScope::ContactsGroup),
            ],
        );
        let _ = provider_visibilities.insert(
            mock_provider2().0,
            vec![
                i32::from(ProtoVisibilityScope::SelfGroup),
                i32::from(ProtoVisibilityScope::ContactsGroup),
            ],
        );
        let mut preferences = FakePreferencesManager::default();
        let _ = preferences.set_provider_visibilities(provider_visibilities);

        let provider = Arc::new(
            IdentityCredentialProviderImpl::<CryptoProviderImpl>::new(
                preferences.subscribe(),
                credentials_storage.clone(),
            )
            .unwrap(),
        );
        provider.reload_inner().unwrap();

        let local_discovery_credentials_changed =
            provider.subscribe_local_discovery_credential_changes();

        let mut tls_auth_providers: HashMap<
            CredentialDomainKind,
            Arc<dyn crate::credentials::providers::TlsAuthProvider>,
        > = HashMap::new();
        let _ = tls_auth_providers.insert(CredentialDomainKind::Identity, provider.clone());

        let mut credential_providers: HashMap<CredentialDomainKind, Arc<dyn CredentialProvider>> =
            HashMap::new();
        let _ = credential_providers.insert(CredentialDomainKind::Identity, provider.clone());

        let identity_handle_providers: Vec<Arc<dyn IdentityHandleProvider>> =
            vec![provider.clone()];
        let registry = CredentialManagerImpl::<CryptoProviderImpl>::new(
            credential_providers,
            identity_handle_providers,
            provider.clone(),
            tls_auth_providers,
        );

        let remote_discovery_credential_changes =
            registry.subscribe_remote_discovery_credential_changes();

        Self {
            provider,
            registry,
            credentials_storage,
            local_discovery_credentials_changed,
            remote_discovery_credential_changes,
        }
    }
}

#[fixture]
fn test_env() -> TestEnv {
    TestEnv::new()
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_fixed_broadcast_credential(test_env: TestEnv) {
    let visibility_scope = VisibilityScope::SelfScope;
    let result = test_env
        .registry
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(visibility_scope));
    assert!(result.is_ok(), "expected OK, got {result:?}");
    assert_eq!(result.as_ref().unwrap().0.key_seed, self_key_seed());
    assert_eq!(result.as_ref().unwrap().0.identity_token.as_slice(), &[101; V0_IDENTITY_TOKEN_LEN]);
    assert_eq!(result.as_ref().unwrap().1.bytes().len(), V0_SALT_LEN)
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_broadcast_credentials(test_env: TestEnv) {
    let cred = test_env
        .registry
        .get_broadcast_credentials(&CredentialScope::Identity(VisibilityScope::SelfScope));
    assert_eq!(cred.as_ref().unwrap().first().unwrap().key_seed, self_key_seed());
    assert_eq!(
        cred.as_ref().unwrap().first().unwrap().identity_token.as_slice(),
        &[2; IDENTITY_TOKEN_LEN]
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_active_local_public_key(test_env: TestEnv) {
    let provider_name = mock_default_provider();
    let visibility_scope = VisibilityScope::SelfScope;
    let result = test_env.registry.get_active_local_public_key(&provider_name, visibility_scope);
    assert!(result.is_ok(), "expected OK, got {result:?}");
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_primary_discovery_credential_book_merges_all(test_env: TestEnv) {
    let book = test_env.registry.get_primary_discovery_credential_book().unwrap();
    assert_eq!(book.fixed_iter().count(), 2);
    assert_eq!(book.standard_iter().count(), 2);
}

#[tokio::test]
#[serial]
async fn test_get_private_discovery_credential_book_empty_if_no_remote_creds() {
    let preferences = FakePreferencesManager::default();
    let credentials_storage = Arc::new(FakeCredentialsStorage::new());
    let provider = Arc::new(
        IdentityCredentialProviderImpl::<CryptoProviderImpl>::new(
            preferences.subscribe(),
            credentials_storage.clone(),
        )
        .unwrap(),
    );
    let mut tls_auth_providers: HashMap<
        CredentialDomainKind,
        Arc<dyn crate::credentials::providers::TlsAuthProvider>,
    > = HashMap::new();
    let _ = tls_auth_providers.insert(CredentialDomainKind::Identity, provider.clone());

    let mut credential_providers: HashMap<CredentialDomainKind, Arc<dyn CredentialProvider>> =
        HashMap::new();
    let _ = credential_providers.insert(CredentialDomainKind::Identity, provider.clone());

    let identity_handle_providers: Vec<Arc<dyn IdentityHandleProvider>> = vec![provider.clone()];
    let registry = CredentialManagerImpl::<CryptoProviderImpl>::new(
        credential_providers,
        identity_handle_providers,
        provider.clone(),
        tls_auth_providers,
    );
    let book = registry.get_primary_discovery_credential_book().unwrap();
    assert_eq!(book.fixed_iter().count(), 0);
    assert_eq!(book.standard_iter().count(), 0);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_private_discovery_credential_book_caching(test_env: TestEnv) {
    let book1 = test_env.registry.get_primary_discovery_credential_book().unwrap();
    let book2 = test_env.registry.get_primary_discovery_credential_book().unwrap();
    assert!(Arc::ptr_eq(&book1, &book2));
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_update_remote_credentials_invalidates_cache(test_env: TestEnv) {
    let book1 = test_env.registry.get_primary_discovery_credential_book().unwrap();
    let frequent_book1 =
        test_env.registry.get_frequent_contact_discovery_credential_book().unwrap();

    let mut new_creds = mock_remote_credentials(
        &mock_default_provider(),
        self_remote_key_seed1(),
        ProtoVisibilityScope::SelfGroup,
        5,
    )
    .to_vec();
    new_creds.extend_from_slice(&mock_remote_credentials(
        &mock_default_provider(),
        contacts_remote_key_seed1(),
        ProtoVisibilityScope::ContactsGroup,
        6,
    ));

    let mut remote_creds_changed = test_env.remote_discovery_credential_changes;
    let _ = remote_creds_changed.borrow_and_update();

    assert!(test_env
        .provider
        .update_remote_credentials(&mock_default_provider(), new_creds)
        .is_ok());
    assert!(remote_creds_changed.changed().await.is_ok());
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    let book2 = test_env.registry.get_primary_discovery_credential_book().unwrap();
    assert!(!Arc::ptr_eq(&book1, &book2));
    let frequent_book2 =
        test_env.registry.get_frequent_contact_discovery_credential_book().unwrap();
    assert!(!Arc::ptr_eq(&frequent_book1, &frequent_book2));

    let remote_creds = test_env
        .credentials_storage
        .get_remote_credentials(&mock_default_provider())
        .unwrap()
        .unwrap();
    assert_creds_eq(
        &remote_creds.self_remote_credentials().iter().map(|c| c.to_owned()).collect::<Vec<_>>(),
        &mock_remote_credentials(
            &mock_default_provider(),
            self_remote_key_seed1(),
            ProtoVisibilityScope::SelfGroup,
            5,
        )[..],
    );
    assert_creds_eq(
        &remote_creds
            .contacts_remote_credentials()
            .iter()
            .map(|c| c.to_owned())
            .collect::<Vec<_>>(),
        &mock_remote_credentials(
            &mock_default_provider(),
            contacts_remote_key_seed1(),
            ProtoVisibilityScope::ContactsGroup,
            6,
        )[..],
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_wipeout_credentials_invalidates_cache(test_env: TestEnv) {
    let mut rx = test_env.remote_discovery_credential_changes;
    let _ = rx.borrow_and_update();

    let book1 = test_env.registry.get_primary_discovery_credential_book().unwrap();
    assert!(test_env.provider.wipeout_credentials(&mock_default_provider(), None).is_ok());
    assert!(rx.changed().await.is_ok());
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    let book2 = test_env.registry.get_primary_discovery_credential_book().unwrap();
    assert!(!Arc::ptr_eq(&book1, &book2));

    assert!(test_env.credentials_storage.get_local_credentials(&mock_default_provider()).is_err());
    assert!(test_env
        .credentials_storage
        .get_remote_credentials(&mock_default_provider())
        .unwrap()
        .is_none());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_broadcast_credentials_contacts_scope(test_env: TestEnv) {
    let creds = test_env
        .registry
        .get_broadcast_credentials(&CredentialScope::Identity(VisibilityScope::Contacts));
    assert!(creds.is_ok());
    let key_seeds: Vec<_> = creds.unwrap().iter().map(|c| c.key_seed).collect();
    assert!(key_seeds.contains(&contacts_key_seed()));
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_active_remote_identities(test_env: TestEnv) {
    let provider_name = mock_default_provider();
    let results = test_env.registry.get_active_remote_identities(&provider_name).unwrap();

    assert_eq!(results.len(), 2);

    let (handle1, pub_key1, _) = results.first().unwrap();
    assert_eq!(handle1.credential_id, 1);
    assert_eq!(handle1.provider_name(), Some(&provider_name));
    assert_eq!(handle1.visibility_scope, VisibilityScope::SelfScope);
    assert_eq!(pub_key1, &[4; 32]);

    let (handle2, pub_key2, _) = results.get(1).unwrap();
    assert_eq!(handle2.credential_id, 2);
    assert_eq!(handle2.provider_name(), Some(&provider_name));
    assert_eq!(handle2.visibility_scope, VisibilityScope::Contacts);
    assert_eq!(pub_key2, &[4; 32]);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_active_local_identities_empty_when_no_creds(test_env: TestEnv) {
    assert!(test_env.provider.wipeout_credentials(&mock_default_provider(), None).is_ok());
    assert!(test_env.provider.wipeout_credentials(&mock_provider2(), None).is_ok());

    let results = test_env.registry.get_active_local_identities();
    assert!(results.is_ok(), "expected OK, got {results:?}");
    assert!(results.unwrap().is_empty(), "expected empty vector");
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_v0_broadcast_credential_with_invalid_creds_triggers_replenishment(
    test_env: TestEnv,
) {
    assert!(test_env.provider.wipeout_credentials(&mock_default_provider(), None).is_ok());

    let now = chrono::Utc::now().timestamp_millis();
    let mut local_creds = HashMap::new();
    let (mut expired_local, _) = create_fake_credential_pair(now, now - 1000);
    expired_local.set_key_seed(Vec::new());
    let mut bc = BroadcastCredentials::new();
    bc.broadcast_credentials_mut().push(expired_local);
    let _ = local_creds.insert(i32::from(ProtoVisibilityScope::SelfGroup), bc);
    let mut local_book = LocalCredentialBook::new();
    local_book.local_credentials_mut().extend(local_creds);

    test_env
        .credentials_storage
        .insert_local_credentials(&mock_default_provider(), local_book)
        .unwrap();
    let visibility_scope = VisibilityScope::SelfScope;
    let cred = test_env
        .registry
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(visibility_scope));

    assert!(cred.is_err());
    let mut local_creds_changed = test_env.local_discovery_credentials_changed;
    let trigger = local_creds_changed.recv().await.unwrap();
    let crate::credentials::identity::CredentialUpdateTrigger::Replenish(provider_name, scope) =
        trigger
    else {
        panic!("Expected Replenish trigger")
    };
    let book = test_env.provider.prepare_credentials_for_provider(&provider_name, scope).unwrap();
    test_env.provider.save_primed_credentials(&mock_default_provider(), book).unwrap();

    let cred = test_env
        .registry
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(visibility_scope));
    assert!(cred.is_ok());

    let final_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();
    let self_creds =
        final_creds.local_credentials().get(i32::from(ProtoVisibilityScope::SelfGroup)).unwrap();
    assert_eq!(self_creds.broadcast_credentials().len(), EXPECTED_NUM_LOCAL_CREDENTIALS);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_notify_contact_credential_used_moves_to_front(test_env: TestEnv) {
    let mut rx = test_env.provider.subscribe_frequent_contacts_changes();
    let _ = rx.borrow_and_update();

    let remote_creds = test_env
        .credentials_storage
        .get_remote_credentials(&mock_default_provider())
        .unwrap()
        .unwrap();
    let contact_cred = remote_creds.contacts_remote_credentials().get(0).unwrap();
    let contact_cred_id = contact_cred.id();

    let handle1 =
        IdentityHandle::new(contact_cred_id, mock_default_provider(), VisibilityScope::Contacts);
    test_env.provider.notify_contact_credential_used(&handle1);
    assert!(rx.changed().await.is_ok());
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    let book = test_env.registry.get_frequent_contact_discovery_credential_book().unwrap();
    let mut iter = book.standard_iter();
    assert_eq!(iter.next().unwrap().1.id(), contact_cred_id);

    let remote_creds_2 =
        test_env.credentials_storage.get_remote_credentials(&mock_provider2()).unwrap().unwrap();
    let contact_cred_2 = remote_creds_2.contacts_remote_credentials().get(0).unwrap();
    let contact_cred_2_id = contact_cred_2.id();

    assert_ne!(contact_cred_id, contact_cred_2_id);

    let handle2 =
        IdentityHandle::new(contact_cred_2_id, mock_provider2(), VisibilityScope::Contacts);
    let _ = rx.borrow_and_update();
    test_env.provider.notify_contact_credential_used(&handle2);
    assert!(rx.changed().await.is_ok());
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    let book = test_env.registry.get_frequent_contact_discovery_credential_book().unwrap();
    let mut iter = book.standard_iter();
    assert_eq!(iter.next().unwrap().1.id(), contact_cred_2_id);
    assert_eq!(iter.next().unwrap().1.id(), contact_cred_id);

    let _ = rx.borrow_and_update();
    test_env.provider.notify_contact_credential_used(&handle1);
    assert!(rx.changed().await.is_ok());
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    let book = test_env.registry.get_frequent_contact_discovery_credential_book().unwrap();
    let mut iter = book.standard_iter();
    assert_eq!(iter.next().unwrap().1.id(), contact_cred_id);
    assert_eq!(iter.next().unwrap().1.id(), contact_cred_2_id);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_notify_contact_credential_used_does_not_trigger_remote_discovery_changes(
    test_env: TestEnv,
) {
    let mut remote_creds_changed = test_env.remote_discovery_credential_changes;
    let _ = remote_creds_changed.borrow_and_update();

    let book1 = test_env.registry.get_primary_discovery_credential_book().unwrap();
    let frequent_book1 =
        test_env.registry.get_frequent_contact_discovery_credential_book().unwrap();

    let remote_creds = test_env
        .credentials_storage
        .get_remote_credentials(&mock_default_provider())
        .unwrap()
        .unwrap();
    let contact_cred = remote_creds.contacts_remote_credentials().get(0).unwrap();
    let contact_cred_id = contact_cred.id();

    let handle1 =
        IdentityHandle::new(contact_cred_id, mock_default_provider(), VisibilityScope::Contacts);
    test_env.provider.notify_contact_credential_used(&handle1);

    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    assert!(!remote_creds_changed.has_changed().unwrap_or(false));

    let book2 = test_env.registry.get_primary_discovery_credential_book().unwrap();
    assert!(Arc::ptr_eq(&book1, &book2));

    let frequent_book2 =
        test_env.registry.get_frequent_contact_discovery_credential_book().unwrap();
    assert!(!Arc::ptr_eq(&frequent_book1, &frequent_book2));
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_v0_broadcast_credential_no_active_credential(test_env: TestEnv) {
    assert!(test_env.provider.wipeout_credentials(&mock_default_provider(), None).is_ok());

    let now = chrono::Utc::now().timestamp_millis();
    let mut local_creds = HashMap::new();
    let (expired_local, _) =
        create_fake_credential_pair(now - 40 * 60 * 1000, now - 35 * 60 * 1000);
    let future_start_time = now + (31 * 60 * 1000);
    let (future_local, _) =
        create_fake_credential_pair(future_start_time, future_start_time + 1000);
    let mut bc = BroadcastCredentials::new();
    bc.broadcast_credentials_mut().push(expired_local);
    bc.broadcast_credentials_mut().push(future_local);
    let _ = local_creds.insert(i32::from(ProtoVisibilityScope::SelfGroup), bc);
    let mut local_book = LocalCredentialBook::new();
    for (k, v) in local_creds {
        let _ = local_book.local_credentials_mut().insert(k, v);
    }

    test_env
        .credentials_storage
        .insert_local_credentials(&mock_default_provider(), local_book)
        .unwrap();

    let visibility_scope = VisibilityScope::SelfScope;
    let cred = test_env
        .registry
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(visibility_scope));
    assert!(cred.is_err());
    let mut local_creds_changed = test_env.local_discovery_credentials_changed;
    let trigger = local_creds_changed.recv().await.unwrap();
    let crate::credentials::identity::CredentialUpdateTrigger::Replenish(provider_name, scope) =
        trigger
    else {
        panic!("Expected Replenish trigger")
    };
    let book = test_env.provider.prepare_credentials_for_provider(&provider_name, scope).unwrap();
    test_env.provider.save_primed_credentials(&mock_default_provider(), book).unwrap();

    let cred2 = test_env
        .registry
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(visibility_scope));
    assert!(cred2.is_ok());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_wipeout_credentials_specific_scope(test_env: TestEnv) {
    let provider = mock_default_provider();

    assert!(test_env
        .registry
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(
            VisibilityScope::SelfScope
        ))
        .is_ok());

    assert!(test_env
        .provider
        .wipeout_credentials(&provider, Some(VisibilityScope::SelfScope))
        .is_ok());

    let local_creds = test_env.credentials_storage.get_local_credentials(&provider).unwrap();
    assert!(local_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::SelfGroup))
        .is_none());
    assert!(local_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::ContactsGroup))
        .is_some());

    assert!(test_env
        .registry
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(
            VisibilityScope::SelfScope
        ))
        .is_err());

    assert!(test_env
        .provider
        .replenish_credentials(&provider, Some(VisibilityScope::SelfScope))
        .is_ok());
    let mut local_creds_changed = test_env.local_discovery_credentials_changed;
    let trigger = local_creds_changed.recv().await.unwrap();
    let crate::credentials::identity::CredentialUpdateTrigger::Replenish(provider_name, scope) =
        trigger
    else {
        panic!("Expected Replenish trigger")
    };
    let book = test_env.provider.prepare_credentials_for_provider(&provider_name, scope).unwrap();
    test_env.provider.save_primed_credentials(&provider, book).unwrap();

    assert!(test_env
        .registry
        .get_fixed_broadcast_credential_with_salt(&CredentialScope::Identity(
            VisibilityScope::SelfScope
        ))
        .is_ok());

    let local_creds_replenished =
        test_env.credentials_storage.get_local_credentials(&provider).unwrap();
    assert!(local_creds_replenished
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::SelfGroup))
        .is_some());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_frequent_discovery_credential_book_initially_empty(test_env: TestEnv) {
    let book = test_env.registry.get_frequent_contact_discovery_credential_book().unwrap();
    assert_eq!(book.fixed_iter().count(), 0);
    assert_eq!(book.standard_iter().count(), 0);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_on_demand_discovery_credential_book_returns_all_db_creds(test_env: TestEnv) {
    let book = test_env.registry.get_on_demand_contact_discovery_credential_book().unwrap();
    assert_eq!(book.fixed_iter().count(), 2);
    assert_eq!(book.standard_iter().count(), 2);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_remote_public_key_is_scope_aware(test_env: TestEnv) {
    let self_handle = IdentityHandle::new(1, mock_default_provider(), VisibilityScope::SelfScope);
    let self_pub_key = test_env.registry.get_remote_public_key(&self_handle).unwrap();
    assert!(!self_pub_key.is_empty());

    let contact_handle = IdentityHandle::new(2, mock_default_provider(), VisibilityScope::Contacts);
    let contact_pub_key = test_env.registry.get_remote_public_key(&contact_handle).unwrap();
    assert!(!contact_pub_key.is_empty());

    let wrong_scope_handle1 =
        IdentityHandle::new(1, mock_default_provider(), VisibilityScope::Contacts);
    assert!(test_env.registry.get_remote_public_key(&wrong_scope_handle1).is_err());

    let wrong_scope_handle2 =
        IdentityHandle::new(2, mock_default_provider(), VisibilityScope::SelfScope);
    assert!(test_env.registry.get_remote_public_key(&wrong_scope_handle2).is_err());
}

#[tokio::test]
#[serial]
async fn test_v2_registry_register_provider() {
    let mut preferences = FakePreferencesManager::default();
    preferences.set_provider_visibilities(HashMap::from([(String::new(), vec![0])])).unwrap();
    let preferences_reader = preferences.subscribe();
    let credentials_storage = Arc::new(FakeCredentialsStorage::new());

    let provider_name = ProviderName::default();

    let now = chrono::Utc::now().timestamp_millis();
    let (broadcast_cred, discovery_cred) = create_fake_credential_pair(now - 1000, now + 10000);
    let mut local_book = LocalCredentialBook::new();
    let mut self_creds = BroadcastCredentials::new();
    self_creds.broadcast_credentials_mut().push(broadcast_cred);
    self_creds.converted_discovery_credentials_mut().push(discovery_cred);
    let _ = local_book
        .local_credentials_mut()
        .insert(i32::from(ProtoVisibilityScope::SelfGroup), self_creds);
    credentials_storage.insert_local_credentials(&provider_name, local_book).unwrap();

    let provider = Arc::new(
        IdentityCredentialProviderImpl::<CryptoProviderImpl>::new(
            preferences_reader,
            credentials_storage.clone(),
        )
        .unwrap(),
    );

    let mut tls_auth_providers: HashMap<
        CredentialDomainKind,
        Arc<dyn crate::credentials::providers::TlsAuthProvider>,
    > = HashMap::new();
    let _ = tls_auth_providers.insert(CredentialDomainKind::Identity, provider.clone());

    let mut credential_providers: HashMap<CredentialDomainKind, Arc<dyn CredentialProvider>> =
        HashMap::new();
    let _ = credential_providers.insert(CredentialDomainKind::Identity, provider.clone());

    let identity_handle_providers: Vec<Arc<dyn IdentityHandleProvider>> = vec![provider.clone()];
    let _registry = CredentialManagerImpl::<CryptoProviderImpl>::new(
        credential_providers,
        identity_handle_providers,
        provider.clone(),
        tls_auth_providers,
    );
}

#[tokio::test]
#[serial]
async fn test_v2_registry_get_handle_from_id() {
    let test_env = TestEnv::new();
    let handle = test_env.registry.get_identity_handle_from_id(FAKE_CREDENTIAL_ID);
    assert!(handle.is_some());
    let handle = handle.unwrap();
    assert_eq!(handle.credential_id, FAKE_CREDENTIAL_ID);
    assert_eq!(handle.domain, CredentialDomain::Identity(mock_default_provider()));
}
