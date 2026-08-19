// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use crate::{
    credentials::{
        providers::{IdentityHandleProvider, TlsAuthProvider},
        saved_devices::{provider::SavedDevicesProviderImpl, SavedDevices},
    },
    identity_storage::credentials_database::SavedDevicesDatabase,
    tests::fake_credentials::FakeCredentialsStorage,
    types::CredentialDomain,
};
use chrono::Utc;
use credential_proto::proto::{
    SavedDeviceRecord, SavedDeviceRecordBook, VisibilityScope as ProtoVisibilityScope,
};
use crypto_provider::{
    ed25519::{PublicKey, Signature},
    CryptoProvider,
};
use crypto_provider_default::CryptoProviderImpl;
use keystore::{DefaultKeyStoreImpl, KeyStore};
use serial_test::serial;
use std::sync::Arc;
use unified_protocol_common::VisibilityScope;

fn setup_keystore() {
    let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();
    let _ = keystore.delete_key();
}

#[test]
#[serial]
fn test_generate_saved_device_record() {
    setup_keystore();
    let db = Arc::new(FakeCredentialsStorage::new());
    let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();
    let provider = SavedDevicesProviderImpl::<CryptoProviderImpl, _>::new(db.clone(), keystore);

    let now_before = Utc::now().timestamp_millis();
    let (handle, public_key) =
        provider.generate_saved_device_record(VisibilityScope::Contacts).unwrap();
    let now_after = Utc::now().timestamp_millis();

    assert_eq!(handle.domain, CredentialDomain::SavedDevice);
    assert_eq!(handle.visibility_scope, VisibilityScope::Contacts);
    assert!(!public_key.is_empty());

    // Verify record is cached and saved to DB
    let active_locals = provider.get_active_local_identities().unwrap();
    assert_eq!(active_locals.len(), 1);
    assert_eq!(active_locals[0].0, handle);
    assert_eq!(active_locals[0].1, public_key);

    let db_book = db.get_saved_device_records().unwrap();
    let records_list =
        db_book.saved_device_records().get(i32::from(ProtoVisibilityScope::ContactsGroup)).unwrap();
    let db_records = records_list.records();
    assert_eq!(db_records.len(), 1);
    let record = db_records.get(0).unwrap();
    assert_eq!(record.id(), handle.credential_id);
    assert!(record.start_time_millis() >= now_before);
    assert!(record.start_time_millis() <= now_after);
    assert_eq!(record.end_time_millis(), record.start_time_millis() + 3_600_000);
}

#[test]
#[serial]
fn test_generate_saved_device_record_with_peer_rpk() {
    setup_keystore();
    let db = Arc::new(FakeCredentialsStorage::new());
    let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();
    let provider = SavedDevicesProviderImpl::<CryptoProviderImpl, _>::new(db.clone(), keystore);

    let peer_rpk = vec![3u8; 32];
    let now_before = Utc::now().timestamp_millis();
    let public_key = provider
        .generate_saved_device_record_with_peer_rpk(&peer_rpk, VisibilityScope::Contacts)
        .unwrap();
    let now_after = Utc::now().timestamp_millis();

    assert!(!public_key.is_empty());

    // Verify it saved with peer RPK
    let active_remotes = provider
        .get_active_remote_identities(&unified_protocol_common::ProviderName::default())
        .unwrap();
    assert_eq!(active_remotes.len(), 1);
    assert_eq!(active_remotes[0].1, peer_rpk);
    assert!(active_remotes[0].2 >= now_before + 15_552_000_000);
    assert!(active_remotes[0].2 <= now_after + 15_552_000_000);
}

#[test]
#[serial]
fn test_attach_public_key() {
    setup_keystore();
    let db = Arc::new(FakeCredentialsStorage::new());
    let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();
    let provider = SavedDevicesProviderImpl::<CryptoProviderImpl, _>::new(db.clone(), keystore);

    let (handle, _) = provider.generate_saved_device_record(VisibilityScope::Contacts).unwrap();

    let peer_public_key = vec![5u8; 32];
    let now_before = Utc::now().timestamp_millis();
    provider.attach_public_key(&handle, &peer_public_key).unwrap();
    let now_after = Utc::now().timestamp_millis();

    // Verify public key is attached and active
    let active_remotes = provider
        .get_active_remote_identities(&unified_protocol_common::ProviderName::default())
        .unwrap();
    assert_eq!(active_remotes.len(), 1);
    assert_eq!(active_remotes[0].0, handle);
    assert_eq!(active_remotes[0].1, peer_public_key);
    assert!(active_remotes[0].2 >= now_before + 15_552_000_000);
    assert!(active_remotes[0].2 <= now_after + 15_552_000_000);

    let rpk = provider.get_identity_public_key(&handle).unwrap();
    assert_eq!(rpk, peer_public_key);
}

#[test]
#[serial]
fn test_sign_and_verify() {
    setup_keystore();
    let db = Arc::new(FakeCredentialsStorage::new());
    let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();
    let provider = SavedDevicesProviderImpl::<CryptoProviderImpl, _>::new(db.clone(), keystore);

    let (handle, public_key) =
        provider.generate_saved_device_record(VisibilityScope::Contacts).unwrap();
    let data = b"hello world";
    let signature = provider.sign(&handle, data).unwrap();
    assert!(!signature.is_empty());

    // Verify signature using crypto provider directly
    let pub_key_bytes: [u8; 32] = public_key.clone().try_into().unwrap();
    let pub_key =
        PublicKey::from_bytes::<<CryptoProviderImpl as CryptoProvider>::Ed25519>(pub_key_bytes)
            .unwrap();
    let signature_bytes: [u8; 64] = signature.try_into().unwrap();
    let sig = Signature::new(signature_bytes);
    assert!(pub_key
        .verify_strict::<<CryptoProviderImpl as CryptoProvider>::Ed25519>(data, sig)
        .is_ok());
}

#[test]
#[serial]
fn test_saved_device_record_limit() {
    setup_keystore();
    let db = Arc::new(FakeCredentialsStorage::new());
    let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();
    let provider = SavedDevicesProviderImpl::<CryptoProviderImpl, _>::new(db.clone(), keystore);

    let mut handles = Vec::new();
    for _ in 0..30 {
        let (handle, _) = provider.generate_saved_device_record(VisibilityScope::Contacts).unwrap();
        handles.push(handle);
        // Sleep slightly to guarantee distinct timestamps
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    assert_eq!(provider.get_active_local_identities().unwrap().len(), 30);

    // Generate 31st record
    let (new_handle, _) = provider.generate_saved_device_record(VisibilityScope::Contacts).unwrap();

    assert_eq!(provider.get_active_local_identities().unwrap().len(), 30);

    // The oldest handle (first one generated) should be purged, so it's not active anymore
    let active_locals = provider.get_active_local_identities().unwrap();
    let active_ids: Vec<i64> = active_locals.iter().map(|(h, _)| h.credential_id).collect();
    assert!(!active_ids.contains(&handles[0].credential_id));
    assert!(active_ids.contains(&new_handle.credential_id));
}

#[test]
#[serial]
fn test_saved_device_record_expiry() {
    setup_keystore();
    let db = Arc::new(FakeCredentialsStorage::new());
    let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();

    // Populate fake DB with one active, one expired, and one future record
    let now = Utc::now().timestamp_millis();
    let active_record = {
        let mut r = SavedDeviceRecord::new();
        r.set_id(1);
        r.set_start_time_millis(now - 1000);
        r.set_end_time_millis(now + 1000);
        r.set_signing_public_key(vec![1; 32]);
        r.set_peer_public_key(vec![11; 32]);
        r.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);
        r
    };
    let expired_record = {
        let mut r = SavedDeviceRecord::new();
        r.set_id(2);
        r.set_start_time_millis(now - 10000);
        r.set_end_time_millis(now - 5000);
        r.set_signing_public_key(vec![2; 32]);
        r.set_peer_public_key(vec![22; 32]);
        r.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);
        r
    };
    let future_record = {
        let mut r = SavedDeviceRecord::new();
        r.set_id(3);
        r.set_start_time_millis(now + 5000);
        r.set_end_time_millis(now + 10000);
        r.set_signing_public_key(vec![3; 32]);
        r.set_peer_public_key(vec![33; 32]);
        r.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);
        r
    };

    let mut book = SavedDeviceRecordBook::new();
    {
        let mut records_list = credential_proto::proto::SavedDeviceRecords::new();
        records_list.records_mut().push(active_record);
        records_list.records_mut().push(expired_record);
        records_list.records_mut().push(future_record);
        let _ = book
            .saved_device_records_mut()
            .insert(i32::from(ProtoVisibilityScope::ContactsGroup), records_list);
    }
    db.insert_saved_device_records(book).unwrap();

    let provider = SavedDevicesProviderImpl::<CryptoProviderImpl, _>::new(db.clone(), keystore);

    // Only 1 should be active
    let active_locals = provider.get_active_local_identities().unwrap();
    assert_eq!(active_locals.len(), 1);
    assert_eq!(active_locals[0].0.credential_id, 1);

    let active_remotes = provider
        .get_active_remote_identities(&unified_protocol_common::ProviderName::default())
        .unwrap();
    assert_eq!(active_remotes.len(), 1);
    assert_eq!(active_remotes[0].0.credential_id, 1);
}

#[test]
#[serial]
fn test_pending_record_remote_identities_exclusion_and_ttl() {
    setup_keystore();
    let db = Arc::new(FakeCredentialsStorage::new());
    let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();
    let provider = SavedDevicesProviderImpl::<CryptoProviderImpl, _>::new(db.clone(), keystore);

    // Generate local record (Pending)
    let now_before = Utc::now().timestamp_millis();
    let (handle, _) = provider.generate_saved_device_record(VisibilityScope::Contacts).unwrap();
    let now_after = Utc::now().timestamp_millis();

    // Verify initial TTL is 1 hour
    let db_book = db.get_saved_device_records().unwrap();
    let records_list =
        db_book.saved_device_records().get(i32::from(ProtoVisibilityScope::ContactsGroup)).unwrap();
    let record = records_list.records().get(0).unwrap();
    assert!(record.start_time_millis() >= now_before);
    assert!(record.start_time_millis() <= now_after);
    assert_eq!(record.end_time_millis(), record.start_time_millis() + 3_600_000); // 1 hour

    // It should be active for local advertising
    let active_locals = provider.get_active_local_identities().unwrap();
    assert_eq!(active_locals.len(), 1);
    assert_eq!(active_locals[0].0, handle);

    // It should NOT be active for remote identification because peer key is missing
    let active_remotes = provider
        .get_active_remote_identities(&unified_protocol_common::ProviderName::default())
        .unwrap();
    assert_eq!(active_remotes.len(), 0);

    // Attach peer key
    let peer_pk = vec![5u8; 32];
    let attach_before = Utc::now().timestamp_millis();
    provider.attach_public_key(&handle, &peer_pk).unwrap();
    let attach_after = Utc::now().timestamp_millis();

    // Now it should be active for remote identification
    let active_remotes = provider
        .get_active_remote_identities(&unified_protocol_common::ProviderName::default())
        .unwrap();
    assert_eq!(active_remotes.len(), 1);
    assert_eq!(active_remotes[0].0, handle);
    assert_eq!(active_remotes[0].1, peer_pk);

    // Verify TTL is extended to 180 days (15,552,000,000)
    let db_book = db.get_saved_device_records().unwrap();
    let records_list =
        db_book.saved_device_records().get(i32::from(ProtoVisibilityScope::ContactsGroup)).unwrap();
    let record = records_list.records().get(0).unwrap();
    assert!(record.start_time_millis() >= attach_before);
    assert!(record.start_time_millis() <= attach_after);
    assert_eq!(record.end_time_millis(), record.start_time_millis() + 15_552_000_000);
}
#[test]
#[serial]
fn test_saved_device_multi_scope_limits() {
    setup_keystore();
    let db = Arc::new(FakeCredentialsStorage::new());
    let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();
    let provider = SavedDevicesProviderImpl::<CryptoProviderImpl, _>::new(db.clone(), keystore);

    // 1. Generate a SelfScope record (oldest)
    let (self_handle, _) =
        provider.generate_saved_device_record(VisibilityScope::SelfScope).unwrap();
    // Sleep slightly to guarantee distinct timestamps
    std::thread::sleep(std::time::Duration::from_millis(5));

    // 2. Generate 29 Contacts records (total 30 with the SelfScope one)
    let mut contact_handles = Vec::new();
    for _ in 0..29 {
        let (handle, _) = provider.generate_saved_device_record(VisibilityScope::Contacts).unwrap();
        contact_handles.push(handle);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    // Verify we have 30 active records (1 SelfScope + 29 Contacts)
    assert_eq!(provider.get_active_local_identities().unwrap().len(), 30);

    // 3. Generate 31st record (Contacts) to trigger global eviction
    let (new_contact_handle, _) =
        provider.generate_saved_device_record(VisibilityScope::Contacts).unwrap();

    // 4. Verify total in-memory count is still 30 (limit enforced)
    let active_locals = provider.get_active_local_identities().unwrap();
    assert_eq!(active_locals.len(), 30);

    // 5. Verify that the oldest record (SelfScope) WAS evicted
    let active_ids: Vec<i64> = active_locals.iter().map(|(h, _)| h.credential_id).collect();
    assert!(!active_ids.contains(&self_handle.credential_id));

    // 6. Verify that the first Contacts record (2nd oldest overall) was NOT evicted
    assert!(active_ids.contains(&contact_handles[0].credential_id));

    // 7. Verify the new Contacts record exists
    assert!(active_ids.contains(&new_contact_handle.credential_id));
}

#[test]
#[serial]
fn test_get_identity_handle_from_id() {
    setup_keystore();
    let db = Arc::new(FakeCredentialsStorage::new());
    let keystore = DefaultKeyStoreImpl::<CryptoProviderImpl>::default();

    let now = Utc::now().timestamp_millis();
    let record_with_long_validity = {
        let mut r = SavedDeviceRecord::new();
        r.set_id(1);
        r.set_start_time_millis(now);
        r.set_end_time_millis(now + 40 * 24 * 60 * 60 * 1000); // 40 days
        r.set_signing_public_key(vec![1; 32]);
        r.set_peer_public_key(vec![11; 32]);
        r.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);
        r
    };
    let record_needing_upgrade = {
        let mut r = SavedDeviceRecord::new();
        r.set_id(2);
        r.set_start_time_millis(now);
        r.set_end_time_millis(now + 20 * 24 * 60 * 60 * 1000); // 20 days (less than 30)
        r.set_signing_public_key(vec![2; 32]);
        r.set_peer_public_key(vec![22; 32]);
        r.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);
        r
    };

    let mut book = SavedDeviceRecordBook::new();
    {
        let mut list = credential_proto::proto::SavedDeviceRecords::new();
        list.records_mut().push(record_with_long_validity);
        list.records_mut().push(record_needing_upgrade);
        let _ = book
            .saved_device_records_mut()
            .insert(i32::from(ProtoVisibilityScope::ContactsGroup), list);
    }
    db.insert_saved_device_records(book).unwrap();

    let provider = SavedDevicesProviderImpl::<CryptoProviderImpl, _>::new(db.clone(), keystore);

    // 1. Check record with long validity (not eligible for upgrade)
    let handle_1 = provider.get_identity_handle_from_id(1).unwrap();
    assert_eq!(handle_1.credential_id, 1);
    assert_eq!(handle_1.domain, CredentialDomain::SavedDevice);
    assert_eq!(handle_1.visibility_scope, VisibilityScope::Contacts);
    assert!(!handle_1.is_eligible_for_sdr_upgrade);

    // 2. Check record needing upgrade (eligible for upgrade)
    let handle_2 = provider.get_identity_handle_from_id(2).unwrap();
    assert_eq!(handle_2.credential_id, 2);
    assert_eq!(handle_2.domain, CredentialDomain::SavedDevice);
    assert_eq!(handle_2.visibility_scope, VisibilityScope::Contacts);
    assert!(handle_2.is_eligible_for_sdr_upgrade);

    // 3. Check non-existent record
    assert!(provider.get_identity_handle_from_id(99).is_none());
}
