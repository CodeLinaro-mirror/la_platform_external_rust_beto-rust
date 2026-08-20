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
    identity::provider::IdentityCredentialProviderImpl,
    identity::CredentialUpdateTrigger,
    identity::IdentityCredential,
    providers::{
        CredentialProvider, IdentityCredentialProvider, IdentityHandleProvider, TlsAuthProvider,
    },
    KEY_SEED_LEN,
};
use crate::identity_storage::{credentials_database::CredentialsDatabase, PreferencesManager};
use crate::types::IdentityHandle;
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
use tokio::sync::broadcast;
use unified_protocol_common::{ProviderName, VisibilityScope};
use up_adv::{credential::book::CredentialBook, v0::IDENTITY_TOKEN_LEN};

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
    let now = chrono::Utc::now().timestamp_millis();
    cred.set_start_time_millis(now - 1000 * 60 * 60);
    cred.set_end_time_millis(now + 1000 * 60 * 60 * 24);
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
    let now = chrono::Utc::now().timestamp_millis();
    cred.set_start_time_millis(now - 1000 * 60);
    cred.set_end_time_millis(now + 1000 * 60 * 60);
    [cred]
}

struct TestEnv {
    provider: Arc<IdentityCredentialProviderImpl<CryptoProviderImpl>>,
    credentials_storage: Arc<FakeCredentialsStorage>,
    preferences: FakePreferencesManager,
    local_discovery_credentials_changed: broadcast::Receiver<CredentialUpdateTrigger>,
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

        Self { provider, credentials_storage, preferences, local_discovery_credentials_changed }
    }
}

#[fixture]
fn test_env() -> TestEnv {
    TestEnv::new()
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_replenish_credentials_from_wiped_out_state_succeeds(test_env: TestEnv) {
    assert!(test_env.provider.wipeout_credentials(&mock_default_provider(), None).is_ok());
    assert!(test_env.credentials_storage.get_local_credentials(&mock_default_provider()).is_err());
    assert!(test_env
        .credentials_storage
        .get_remote_credentials(&mock_default_provider())
        .unwrap()
        .is_none());

    assert!(test_env.provider.replenish_credentials(&mock_default_provider(), None).is_ok());
    let mut local_creds_changed = test_env.local_discovery_credentials_changed;
    let trigger = local_creds_changed.recv().await.unwrap();
    let crate::credentials::identity::CredentialUpdateTrigger::Replenish(provider_name, scope) =
        trigger
    else {
        panic!("Expected Replenish trigger")
    };
    let book = test_env.provider.prepare_credentials_for_provider(&provider_name, scope).unwrap();
    test_env.provider.save_primed_credentials(&mock_default_provider(), book).unwrap();

    let final_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();
    let self_creds =
        final_creds.local_credentials().get(i32::from(ProtoVisibilityScope::SelfGroup)).unwrap();
    assert_eq!(self_creds.broadcast_credentials().len(), EXPECTED_NUM_LOCAL_CREDENTIALS);
    let acquainted_creds = final_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::ContactsGroup))
        .unwrap();
    assert_eq!(acquainted_creds.broadcast_credentials().len(), EXPECTED_NUM_LOCAL_CREDENTIALS);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_credential_generation_triggers_local_credentials_changed_event(
    mut test_env: TestEnv,
) {
    assert!(test_env.provider.wipeout_credentials(&mock_default_provider(), None).is_ok());
    assert!(test_env.credentials_storage.get_local_credentials(&mock_default_provider()).is_err());
    assert!(test_env
        .credentials_storage
        .get_remote_credentials(&mock_default_provider())
        .unwrap()
        .is_none());

    assert!(test_env.provider.replenish_credentials(&mock_default_provider(), None).is_ok());
    let trigger = test_env.local_discovery_credentials_changed.recv().await.unwrap();
    let crate::credentials::identity::CredentialUpdateTrigger::Replenish(provider_name, scope) =
        trigger
    else {
        panic!("Expected Replenish trigger");
    };
    let book = test_env.provider.prepare_credentials_for_provider(&provider_name, scope).unwrap();
    test_env.provider.save_primed_credentials(&mock_default_provider(), book.clone()).unwrap();
    assert_eq!(provider_name, mock_default_provider());
    assert_eq!(
        book.local_credentials()
            .get(i32::from(ProtoVisibilityScope::SelfGroup))
            .unwrap()
            .broadcast_credentials()
            .len(),
        EXPECTED_NUM_LOCAL_CREDENTIALS
    );
    assert_eq!(
        book.local_credentials()
            .get(i32::from(ProtoVisibilityScope::ContactsGroup))
            .unwrap()
            .broadcast_credentials()
            .len(),
        EXPECTED_NUM_LOCAL_CREDENTIALS
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_replenish_credentials_with_existing_not_expired(mut test_env: TestEnv) {
    let now = chrono::Utc::now().timestamp_millis();
    let mut local_creds = HashMap::new();

    let (self_broadcast_credentials, self_discovery_credentials): (Vec<_>, Vec<_>) = (0
        ..EXPECTED_NUM_LOCAL_CREDENTIALS)
        .map(|i| {
            let end_time = now + (i as i64 + 1) * 1000 * 60 * 60;
            create_fake_credential_pair(now, end_time)
        })
        .unzip();

    let (acquainted_broadcast_credentials, acquainted_discovery_credentials): (Vec<_>, Vec<_>) = (0
        ..2)
        .map(|i| {
            let j: i64 = i;
            let end_time = now + (j + 1) * 1000 * 60 * 60;
            create_fake_credential_pair(now, end_time)
        })
        .unzip();

    let mut self_bc = BroadcastCredentials::new();
    self_bc.broadcast_credentials_mut().extend(self_broadcast_credentials.clone());
    self_bc.converted_discovery_credentials_mut().extend(self_discovery_credentials);
    let _ = local_creds.insert(i32::from(ProtoVisibilityScope::SelfGroup), self_bc);

    let mut contact_bc = BroadcastCredentials::new();
    contact_bc.broadcast_credentials_mut().extend(acquainted_broadcast_credentials.clone());
    contact_bc.converted_discovery_credentials_mut().extend(acquainted_discovery_credentials);
    let _ = local_creds.insert(i32::from(ProtoVisibilityScope::ContactsGroup), contact_bc);

    let mut local_book = LocalCredentialBook::new();
    local_book.local_credentials_mut().extend(local_creds.clone());

    test_env
        .credentials_storage
        .insert_local_credentials(&mock_default_provider(), local_book)
        .unwrap();

    let initial_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();
    let self_creds_from_storage =
        initial_creds.local_credentials().get(i32::from(ProtoVisibilityScope::SelfGroup)).unwrap();
    assert_creds_eq(
        &self_creds_from_storage
            .broadcast_credentials()
            .iter()
            .map(|c| c.to_owned())
            .collect::<Vec<_>>(),
        self_broadcast_credentials.as_slice(),
    );
    assert!(self_creds_from_storage
        .broadcast_credentials()
        .iter()
        .all(|c| c.end_time_millis() > now));

    let acquainted_creds_from_storage = initial_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::ContactsGroup))
        .unwrap();
    assert_creds_eq(
        &acquainted_creds_from_storage
            .broadcast_credentials()
            .iter()
            .map(|c| c.to_owned())
            .collect::<Vec<_>>(),
        acquainted_broadcast_credentials.as_slice(),
    );
    assert!(acquainted_creds_from_storage
        .broadcast_credentials()
        .iter()
        .all(|c| c.end_time_millis() > now));

    assert!(test_env.provider.replenish_credentials(&mock_default_provider(), None).is_ok());
    let trigger = test_env.local_discovery_credentials_changed.recv().await.unwrap();
    let crate::credentials::identity::CredentialUpdateTrigger::Replenish(provider_name, scope) =
        trigger
    else {
        panic!("Expected Replenish trigger")
    };
    let book = test_env.provider.prepare_credentials_for_provider(&provider_name, scope).unwrap();
    test_env.provider.save_primed_credentials(&mock_default_provider(), book).unwrap();

    let final_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();
    let self_creds =
        final_creds.local_credentials().get(i32::from(ProtoVisibilityScope::SelfGroup)).unwrap();
    assert_eq!(self_creds.broadcast_credentials().len(), EXPECTED_NUM_LOCAL_CREDENTIALS);
    assert_creds_eq(
        &self_creds.broadcast_credentials().iter().map(|c| c.to_owned()).collect::<Vec<_>>(),
        self_broadcast_credentials.as_slice(),
    );

    let acquainted_creds = final_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::ContactsGroup))
        .unwrap();
    assert_eq!(acquainted_creds.broadcast_credentials().len(), EXPECTED_NUM_LOCAL_CREDENTIALS);
    assert!(acquainted_broadcast_credentials.iter().all(|orig_cred| acquainted_creds
        .broadcast_credentials()
        .iter()
        .any(|final_cred| final_cred.id() == orig_cred.id())));
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_replenish_credentials_with_expired(mut test_env: TestEnv) {
    assert!(test_env.provider.wipeout_credentials(&mock_default_provider(), None).is_ok());

    let now = chrono::Utc::now().timestamp_millis();
    let mut local_creds = HashMap::new();

    let (expired_local, expired_shared) = create_fake_credential_pair(now, now - 1000);
    let (not_expired_local, not_expired_shared) = create_fake_credential_pair(now, now + 1000);
    let mut self_bc = BroadcastCredentials::new();
    self_bc.broadcast_credentials_mut().push(expired_local);
    self_bc.broadcast_credentials_mut().push(not_expired_local);
    self_bc.converted_discovery_credentials_mut().push(expired_shared);
    self_bc.converted_discovery_credentials_mut().push(not_expired_shared);
    let _ = local_creds.insert(i32::from(ProtoVisibilityScope::SelfGroup), self_bc);

    let (expired_contact_local, expired_contact_shared) =
        create_fake_credential_pair(now, now - 2000);
    let mut contact_bc = BroadcastCredentials::new();
    contact_bc.broadcast_credentials_mut().push(expired_contact_local);
    contact_bc.converted_discovery_credentials_mut().push(expired_contact_shared);
    let _ = local_creds.insert(i32::from(ProtoVisibilityScope::ContactsGroup), contact_bc);
    let mut local_book = LocalCredentialBook::new();
    local_book.local_credentials_mut().extend(local_creds);

    test_env
        .credentials_storage
        .insert_local_credentials(&mock_default_provider(), local_book)
        .unwrap();

    let expired_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();
    let expired_self_creds =
        expired_creds.local_credentials().get(i32::from(ProtoVisibilityScope::SelfGroup)).unwrap();
    assert_eq!(expired_self_creds.broadcast_credentials().len(), 2);
    let expired_acquainted_creds = expired_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::ContactsGroup))
        .unwrap();
    assert_eq!(expired_acquainted_creds.broadcast_credentials().len(), 1);

    assert!(test_env.provider.replenish_credentials(&mock_default_provider(), None).is_ok());
    let trigger = test_env.local_discovery_credentials_changed.recv().await.unwrap();
    let crate::credentials::identity::CredentialUpdateTrigger::Replenish(provider_name, scope) =
        trigger
    else {
        panic!("Expected Replenish trigger")
    };
    let book = test_env.provider.prepare_credentials_for_provider(&provider_name, scope).unwrap();
    test_env.provider.save_primed_credentials(&mock_default_provider(), book).unwrap();

    let final_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();
    let self_creds =
        final_creds.local_credentials().get(i32::from(ProtoVisibilityScope::SelfGroup)).unwrap();
    assert_eq!(self_creds.broadcast_credentials().len(), EXPECTED_NUM_LOCAL_CREDENTIALS);
    assert_eq!(self_creds.converted_discovery_credentials().len(), EXPECTED_NUM_LOCAL_CREDENTIALS);
    assert!(self_creds.broadcast_credentials().iter().any(|c| c.end_time_millis() == now + 1000));
    assert!(self_creds.broadcast_credentials().iter().all(|c| c.end_time_millis() >= now));

    let acquainted_creds = final_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::ContactsGroup))
        .unwrap();
    assert_eq!(acquainted_creds.broadcast_credentials().len(), EXPECTED_NUM_LOCAL_CREDENTIALS);
    assert_eq!(
        acquainted_creds.converted_discovery_credentials().len(),
        EXPECTED_NUM_LOCAL_CREDENTIALS
    );
    assert!(acquainted_creds.broadcast_credentials().iter().all(|c| c.end_time_millis() >= now));
}

#[rstest]
#[tokio::test]
#[serial]
#[allow(clippy::indexing_slicing)]
async fn test_refresh_encrypted_metadata_on_device_name_change(mut test_env: TestEnv) {
    let initial_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();
    let initial_discovery_cred = initial_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::SelfGroup))
        .unwrap()
        .converted_discovery_credentials()
        .get(0)
        .unwrap()
        .to_owned();

    let _ = test_env.preferences.set_device_name("new_device_name".to_string());
    test_env.provider.refresh_metadata().unwrap();

    let updated_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();
    let updated_discovery_cred = updated_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::SelfGroup))
        .unwrap()
        .converted_discovery_credentials()
        .get(0)
        .unwrap();

    assert_ne!(
        initial_discovery_cred.encrypted_metadata_bytes_v0(),
        updated_discovery_cred.encrypted_metadata_bytes_v0()
    );
    assert_ne!(
        initial_discovery_cred.encrypted_metadata_bytes_v1(),
        updated_discovery_cred.encrypted_metadata_bytes_v1()
    );
}

#[rstest]
#[tokio::test]
#[serial]
#[allow(clippy::indexing_slicing)]
async fn test_refresh_encrypted_metadata_on_device_profile_uri_change(mut test_env: TestEnv) {
    let initial_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();
    let initial_discovery_cred = initial_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::SelfGroup))
        .unwrap()
        .converted_discovery_credentials()
        .get(0)
        .unwrap()
        .to_owned();

    // Change the device profile URI, which should trigger a metadata refresh.
    let _ = test_env
        .preferences
        .set_device_profile_uri("https://example.com/new_profile.jpg".to_string());
    test_env.provider.refresh_metadata().unwrap();

    // Now that we've confirmed the background task has completed and sent the updates,
    // we can safely check the state of the credentials.
    let updated_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();
    let updated_discovery_cred = updated_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::SelfGroup))
        .unwrap()
        .converted_discovery_credentials()
        .get(0)
        .unwrap();

    // The encrypted metadata should have changed.
    assert_ne!(
        initial_discovery_cred.encrypted_metadata_bytes_v0(),
        updated_discovery_cred.encrypted_metadata_bytes_v0()
    );
    assert_ne!(
        initial_discovery_cred.encrypted_metadata_bytes_v1(),
        updated_discovery_cred.encrypted_metadata_bytes_v1()
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_replenish_credentials_specific_scope(test_env: TestEnv) {
    let provider = mock_default_provider();

    assert!(test_env.provider.wipeout_credentials(&provider, None).is_ok());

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

    let local_creds = test_env.credentials_storage.get_local_credentials(&provider).unwrap();
    assert!(local_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::SelfGroup))
        .is_some());
    assert!(local_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::ContactsGroup))
        .is_none());
}

#[rstest]
#[tokio::test]
#[serial]
#[allow(clippy::indexing_slicing)]
async fn test_device_id_change_does_not_trigger_refresh(mut test_env: TestEnv) {
    let initial_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();

    let initial_self_discovery = initial_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::SelfGroup))
        .unwrap()
        .converted_discovery_credentials()
        .get(0)
        .unwrap();

    let new_device_id = 1234567890u128.to_be_bytes();
    let _ = test_env.preferences.set_device_id(new_device_id);
    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;

    let updated_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();

    let updated_self_discovery = updated_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::SelfGroup))
        .unwrap()
        .converted_discovery_credentials()
        .get(0)
        .unwrap()
        .to_owned();

    assert_eq!(
        initial_self_discovery.encrypted_metadata_bytes_v0(),
        updated_self_discovery.encrypted_metadata_bytes_v0()
    );

    assert!(test_env
        .provider
        .wipeout_credentials(&mock_default_provider(), Some(VisibilityScope::SelfScope))
        .is_ok());

    assert!(test_env
        .provider
        .replenish_credentials(&mock_default_provider(), Some(VisibilityScope::SelfScope))
        .is_ok());
    let mut local_creds_changed = test_env.local_discovery_credentials_changed;
    let trigger = local_creds_changed.recv().await.unwrap();
    let crate::credentials::identity::CredentialUpdateTrigger::Replenish(provider_name, scope) =
        trigger
    else {
        panic!("Expected Replenish trigger")
    };
    let book = test_env.provider.prepare_credentials_for_provider(&provider_name, scope).unwrap();
    test_env.provider.save_primed_credentials(&mock_default_provider(), book).unwrap();

    let replenished_creds =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();

    let replenished_self_discovery = replenished_creds
        .local_credentials()
        .get(i32::from(ProtoVisibilityScope::SelfGroup))
        .unwrap()
        .converted_discovery_credentials()
        .get(0)
        .unwrap()
        .to_owned();

    assert_ne!(
        initial_self_discovery.encrypted_metadata_bytes_v0(),
        replenished_self_discovery.encrypted_metadata_bytes_v0()
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_expand_local_discovery_credentials(test_env: TestEnv) {
    let local_book =
        test_env.credentials_storage.get_local_credentials(&mock_default_provider()).unwrap();

    let expanded = test_env.provider.expand_local_discovery_credentials(&local_book);

    assert!(expanded.contains_key(&VisibilityScope::SelfScope));
    assert!(expanded.contains_key(&VisibilityScope::Contacts));
    assert!(!expanded.contains_key(&VisibilityScope::Family));
    assert!(!expanded.contains_key(&VisibilityScope::Organization));

    let self_creds = expanded.get(&VisibilityScope::SelfScope).unwrap();
    let contacts_creds = expanded.get(&VisibilityScope::Contacts).unwrap();

    assert_eq!(contacts_creds.len(), 1);
    assert_eq!(
        contacts_creds.first().unwrap().visibility_scope(),
        ProtoVisibilityScope::ContactsGroup
    );

    assert_eq!(self_creds.len(), 2);

    let true_self_cred = self_creds.iter().find(|c| c.key_seed() == self_key_seed()).unwrap();
    let copied_contacts_cred =
        self_creds.iter().find(|c| c.key_seed() == contacts_key_seed()).unwrap();

    assert_eq!(true_self_cred.visibility_scope(), ProtoVisibilityScope::SelfGroup);
    assert_eq!(copied_contacts_cred.visibility_scope(), ProtoVisibilityScope::SelfGroup);

    assert_eq!(copied_contacts_cred.id(), contacts_creds.first().unwrap().id());
    assert_ne!(
        copied_contacts_cred.encrypted_metadata_bytes_v0(),
        contacts_creds.first().unwrap().encrypted_metadata_bytes_v0()
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_fixed_broadcast_credential(test_env: TestEnv) {
    let visibility_scope = VisibilityScope::SelfScope;
    let result = test_env.provider.get_fixed_broadcast_credential_with_salt(visibility_scope);
    assert!(result.is_ok(), "expected OK, got {result:?}");
    assert_eq!(result.as_ref().unwrap().0.key_seed, self_key_seed());
    assert_eq!(result.as_ref().unwrap().0.identity_token.as_slice(), &[101; V0_IDENTITY_TOKEN_LEN]);
    assert_eq!(result.as_ref().unwrap().1.bytes().len(), V0_SALT_LEN);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_broadcast_credentials(test_env: TestEnv) {
    let cred = test_env.provider.get_broadcast_credentials(&VisibilityScope::SelfScope);
    assert_eq!(cred.as_ref().unwrap().first().unwrap().key_seed, self_key_seed());
    assert_eq!(
        cred.as_ref().unwrap().first().unwrap().identity_token.as_slice(),
        &[2; IDENTITY_TOKEN_LEN]
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_broadcast_credentials_contacts_scope(test_env: TestEnv) {
    let creds = test_env.provider.get_broadcast_credentials(&VisibilityScope::Contacts);
    assert!(creds.is_ok());
    let key_seeds: Vec<_> = creds.unwrap().iter().map(|c| c.key_seed).collect();
    assert!(key_seeds.contains(&contacts_key_seed()));
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_broadcast_credentials_fallback(test_env: TestEnv) {
    let creds = test_env.provider.get_broadcast_credentials(&VisibilityScope::Contacts);
    assert!(creds.is_ok());
    let creds = creds.unwrap();
    assert_eq!(creds.len(), 2);
    let key_seeds: Vec<_> = creds.iter().map(|c| c.key_seed).collect();
    assert!(key_seeds.contains(&contacts_key_seed()));
    assert!(key_seeds.contains(&self_key_seed()));
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_active_local_public_key(test_env: TestEnv) {
    let provider_name = mock_default_provider();
    let visibility_scope = VisibilityScope::SelfScope;
    let result = test_env.provider.get_active_local_public_key(&provider_name, visibility_scope);
    assert!(result.is_ok(), "expected OK, got {result:?}");
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_active_local_identities_empty_when_no_creds(test_env: TestEnv) {
    assert!(test_env.provider.wipeout_credentials(&mock_default_provider(), None).is_ok());
    assert!(test_env.provider.wipeout_credentials(&mock_provider2(), None).is_ok());

    let results = test_env.provider.get_active_local_identities();
    assert!(results.is_ok(), "expected OK, got {results:?}");
    assert!(results.unwrap().is_empty(), "expected empty vector");
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_active_remote_identities(test_env: TestEnv) {
    let provider_name = mock_default_provider();
    let results = test_env.provider.get_active_remote_identities(&provider_name).unwrap();

    assert_eq!(results.len(), 2);

    // Verify first result (SelfScope)
    let (handle1, pub_key1, _) = results.first().unwrap();
    assert_eq!(handle1.credential_id, 1);
    assert_eq!(handle1.provider_name(), Some(&provider_name));
    assert_eq!(handle1.visibility_scope, VisibilityScope::SelfScope);
    assert_eq!(pub_key1, &[4; 32]);

    // Verify second result (Contacts)
    let (handle2, pub_key2, _) = results.get(1).unwrap();
    assert_eq!(handle2.credential_id, 2);
    assert_eq!(handle2.provider_name(), Some(&provider_name));
    assert_eq!(handle2.visibility_scope, VisibilityScope::Contacts);
    assert_eq!(pub_key2, &[4; 32]);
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
    let cred = test_env.provider.get_fixed_broadcast_credential_with_salt(visibility_scope);
    assert!(cred.is_err());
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
    let cred = test_env.provider.get_fixed_broadcast_credential_with_salt(visibility_scope);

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

    let cred = test_env.provider.get_fixed_broadcast_credential_with_salt(visibility_scope);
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
    // Initially cache is empty.
    let remote_creds = test_env
        .credentials_storage
        .get_remote_credentials(&mock_default_provider())
        .unwrap()
        .unwrap();
    let contact_cred = remote_creds.contacts_remote_credentials().get(0).unwrap();
    let contact_cred_id = contact_cred.id();

    // 2. Notify used
    let provider_name = mock_default_provider();
    let handle =
        IdentityHandle::new(contact_cred_id, provider_name.clone(), VisibilityScope::Contacts);
    test_env.provider.notify_contact_credential_used(&handle);

    // 3. Verify it is in the frequent list at index 0
    let contact_creds = test_env.provider.get_frequent_contacts().unwrap();
    assert_eq!(contact_creds.len(), 1);
    assert_eq!(contact_creds.first().unwrap().id(), contact_cred_id);

    // 4. Add another one to make it interesting
    // provider2 has another contact cred
    let remote_creds_2 =
        test_env.credentials_storage.get_remote_credentials(&mock_provider2()).unwrap().unwrap();
    let contact_cred_2 = remote_creds_2.contacts_remote_credentials().get(0).unwrap();
    let contact_cred_2_id = contact_cred_2.id();

    assert_ne!(contact_cred_id, contact_cred_2_id);

    // Notify used for second credential
    let handle2 =
        IdentityHandle::new(contact_cred_2_id, mock_provider2(), VisibilityScope::Contacts);
    test_env.provider.notify_contact_credential_used(&handle2);

    // Now list should have cred 2 at index 0
    let contact_creds = test_env.provider.get_frequent_contacts().unwrap();
    assert_eq!(contact_creds.len(), 2);
    assert_eq!(contact_creds.first().unwrap().id(), contact_cred_2_id); // MRU first
    assert_eq!(contact_creds.get(1).unwrap().id(), contact_cred_id); // LRU second

    // 5. Notify first one again -> should move to front
    test_env.provider.notify_contact_credential_used(&handle);

    let contact_creds = test_env.provider.get_frequent_contacts().unwrap();
    assert_eq!(contact_creds.first().unwrap().id(), contact_cred_id); // MRU (moved)
    assert_eq!(contact_creds.get(1).unwrap().id(), contact_cred_2_id); // LRU
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_remote_public_key_is_scope_aware(test_env: TestEnv) {
    let self_handle = IdentityHandle::new(1, mock_default_provider(), VisibilityScope::SelfScope);
    let self_pub_key = test_env.provider.get_identity_public_key(&self_handle);
    assert!(self_pub_key.is_ok());

    let contact_handle = IdentityHandle::new(2, mock_default_provider(), VisibilityScope::Contacts);
    let contact_pub_key = test_env.provider.get_identity_public_key(&contact_handle);
    assert!(contact_pub_key.is_ok());

    let wrong_scope_handle1 =
        IdentityHandle::new(1, mock_default_provider(), VisibilityScope::Contacts);
    assert!(test_env.provider.get_identity_public_key(&wrong_scope_handle1).is_err());

    let wrong_scope_handle2 =
        IdentityHandle::new(2, mock_default_provider(), VisibilityScope::SelfScope);
    assert!(test_env.provider.get_identity_public_key(&wrong_scope_handle2).is_err());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_primary_discovery_credentials(test_env: TestEnv) {
    let result = test_env.provider.get_primary_discovery_credentials().unwrap();
    // Default provider has 1 self remote cred (seed 0)
    // Secondary provider has 1 self remote cred (seed 4)
    assert_eq!(result.len(), 2);
    assert!(result.iter().any(|c| c.key_seed() == self_remote_key_seed1()));
    assert!(result.iter().any(|c| c.key_seed() == self_remote_key_seed2()));
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_remote_fih_key_seeds(test_env: TestEnv) {
    let seeds = test_env.provider.get_remote_fih_key_seeds().unwrap();
    // Default provider has:
    // - Self remote seed: self_remote_key_seed1()
    // Secondary provider has:
    // - Self remote seed: self_remote_key_seed2()
    assert_eq!(seeds.len(), 2);
    assert!(seeds.contains(&self_remote_key_seed1()));
    assert!(seeds.contains(&self_remote_key_seed2()));
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_identity_handle_from_id(test_env: TestEnv) {
    // Valid IDs from default provider (database has 1 for self, 2 for contact)
    let handle1 = test_env.provider.get_identity_handle_from_id(1).unwrap();
    assert_eq!(handle1.credential_id, 1);
    assert_eq!(handle1.provider_name(), Some(&mock_default_provider()));
    assert_eq!(handle1.visibility_scope, VisibilityScope::SelfScope);

    let handle2 = test_env.provider.get_identity_handle_from_id(2).unwrap();
    assert_eq!(handle2.credential_id, 2);
    assert_eq!(handle2.provider_name(), Some(&mock_default_provider()));
    assert_eq!(handle2.visibility_scope, VisibilityScope::Contacts);

    // Invalid ID
    assert!(test_env.provider.get_identity_handle_from_id(999).is_none());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_get_lazy_on_demand_contacts(test_env: TestEnv) {
    let book = test_env.provider.get_lazy_on_demand_contacts().unwrap();
    let contact_creds: Vec<_> = book.standard_iter().collect();
    // Default provider has 1 contacts remote credential in DB (ID 2).
    // Secondary provider has 1 contacts remote credential in DB (ID 4).
    // The book returned by the provider should contain contacts remote credentials from all providers.
    assert_eq!(contact_creds.len(), 2);
    assert!(contact_creds.iter().any(|(_, c)| c.id() == 2));
    assert!(contact_creds.iter().any(|(_, c)| c.id() == 4));
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_subscribe_frequent_contacts_changes(test_env: TestEnv) {
    let mut rx = test_env.provider.subscribe_frequent_contacts_changes();

    // Notify used -> should trigger notification
    let remote_creds = test_env
        .credentials_storage
        .get_remote_credentials(&mock_default_provider())
        .unwrap()
        .unwrap();
    let contact_cred = remote_creds.contacts_remote_credentials().get(0).unwrap();
    let handle =
        IdentityHandle::new(contact_cred.id(), mock_default_provider(), VisibilityScope::Contacts);
    test_env.provider.notify_contact_credential_used(&handle);

    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), rx.changed())
        .await
        .is_ok());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_subscribe_broadcast_credential_changes_wipeout_all(test_env: TestEnv) {
    let mut rx = test_env.provider.subscribe_broadcast_credential_changes();

    // Wipeout all credentials -> should trigger notification with SelfScope (default if None)
    assert!(test_env.provider.wipeout_credentials(&mock_default_provider(), None).is_ok());
    let res = tokio::time::timeout(std::time::Duration::from_millis(100), rx.recv()).await;
    assert!(res.is_ok());
    assert_eq!(res.unwrap().unwrap(), VisibilityScope::SelfScope);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_subscribe_broadcast_credential_changes_wipeout_scope(test_env: TestEnv) {
    let mut rx = test_env.provider.subscribe_broadcast_credential_changes();

    // Wipeout with specific scope -> should trigger notification with that scope
    assert!(test_env
        .provider
        .wipeout_credentials(&mock_default_provider(), Some(VisibilityScope::Contacts))
        .is_ok());
    let res = tokio::time::timeout(std::time::Duration::from_millis(100), rx.recv()).await;
    assert!(res.is_ok());
    assert_eq!(res.unwrap().unwrap(), VisibilityScope::Contacts);
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_subscribe_remote_discovery_credential_changes(test_env: TestEnv) {
    let mut rx = test_env.provider.subscribe_remote_discovery_credential_changes();

    // 1. Wipeout credentials -> should trigger notification
    assert!(test_env.provider.wipeout_credentials(&mock_default_provider(), None).is_ok());
    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), rx.changed())
        .await
        .is_ok());

    // 2. Update remote credentials -> should trigger notification
    let remote_creds = mock_remote_credentials(
        &mock_default_provider(),
        self_remote_key_seed1(),
        ProtoVisibilityScope::SelfGroup,
        1,
    );
    assert!(test_env
        .provider
        .update_remote_credentials(&mock_default_provider(), remote_creds.to_vec())
        .is_ok());

    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), rx.changed())
        .await
        .is_ok());
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_frequent_contacts_pruning_and_notifications(test_env: TestEnv) {
    let mut rx = test_env.provider.subscribe_frequent_contacts_changes();

    // 1. Populate frequent contacts cache first by notifying that the contact credential (ID 2) was used
    let handle = IdentityHandle::new(2, mock_default_provider(), VisibilityScope::Contacts);
    test_env.provider.notify_contact_credential_used(&handle);
    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), rx.changed())
        .await
        .is_ok());
    let _ = rx.borrow_and_update(); // reset receiver state

    let frequent = test_env.provider.get_frequent_contacts().unwrap();
    assert_eq!(frequent.len(), 1);
    assert_eq!(frequent.first().unwrap().id(), 2);

    // 2. Update remote credentials for default provider with a NEW list of contact credentials
    // that does NOT contain ID 2.
    let empty_contacts = RemoteCredentialBook::new(); // no contacts
    test_env
        .credentials_storage
        .insert_remote_credentials(&mock_default_provider(), empty_contacts)
        .unwrap();

    let new_remote_creds = Vec::new(); // no remote creds
    test_env
        .provider
        .update_remote_credentials(&mock_default_provider(), new_remote_creds)
        .unwrap();

    // Notification should fire
    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), rx.changed())
        .await
        .is_ok());
    let _ = rx.borrow_and_update(); // reset

    // Frequent contacts list should now be empty
    let frequent = test_env.provider.get_frequent_contacts().unwrap();
    assert!(frequent.is_empty());

    // 3. Populate it again
    let mut remote_book = RemoteCredentialBook::new();
    remote_book.contacts_remote_credentials_mut().extend(mock_remote_credentials(
        &mock_default_provider(),
        contacts_remote_key_seed1(),
        ProtoVisibilityScope::ContactsGroup,
        2,
    ));
    test_env
        .credentials_storage
        .insert_remote_credentials(&mock_default_provider(), remote_book)
        .unwrap();
    // Notify used
    test_env.provider.notify_contact_credential_used(&handle);
    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), rx.changed())
        .await
        .is_ok());
    let _ = rx.borrow_and_update(); // reset

    // 4. Wipeout default provider -> should prune ID 2 again and trigger notification
    test_env.provider.wipeout_credentials(&mock_default_provider(), None).unwrap();
    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), rx.changed())
        .await
        .is_ok());

    let frequent = test_env.provider.get_frequent_contacts().unwrap();
    assert!(frequent.is_empty());
}
