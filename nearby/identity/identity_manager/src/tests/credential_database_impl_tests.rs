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
#![allow(clippy::expect_used, clippy::panic, clippy::uninlined_format_args)]

use crate::identity_storage::credentials_database::{
    create_credentials_database, create_database_storage,
    credentials_database_impl::CredentialsDatabaseImpl, CredentialsDatabase, SavedDevicesDatabase,
};
use credential_proto::proto::{
    ConsumedSalts, ConsumedSaltsBook, LocalCredentialBook, RemoteCredentialBook, SavedDeviceRecord,
    SavedDeviceRecordBook, VisibilityScope as ProtoVisibilityScope,
};
use serial_test::serial;
use std::sync::Arc;
use unified_protocol_common::ProviderName;

fn create_db_with_data() -> Arc<dyn CredentialsDatabase> {
    let creds_db = create_credentials_database(
        create_database_storage().expect("Failed to get local app data dir"),
    );
    let provider1 = ProviderName("provider1".to_string());
    let provider2 = ProviderName("provider2".to_string());

    creds_db
        .insert_local_credentials(&provider1, LocalCredentialBook::default())
        .expect("Failed to insert local credentials");
    creds_db
        .insert_remote_credentials(&provider1, RemoteCredentialBook::default())
        .expect("Failed to insert remote credentials");
    creds_db
        .insert_consumed_salts(&provider1, ConsumedSaltsBook::default())
        .expect("Failed to insert consumed salts");
    creds_db
        .insert_local_credentials(&provider2, LocalCredentialBook::default())
        .expect("Failed to insert local credentials");
    creds_db
        .insert_remote_credentials(&provider2, RemoteCredentialBook::default())
        .expect("Failed to insert remote credentials");
    creds_db
        .insert_consumed_salts(&provider2, ConsumedSaltsBook::default())
        .expect("Failed to insert consumed salts");
    creds_db
}

#[test]
#[serial]
fn test_delete_all_credentials() {
    let creds_db = create_db_with_data();
    let provider1 = ProviderName("provider1".to_string());
    let provider2 = ProviderName("provider2".to_string());

    creds_db.delete_all_credentials().expect("Failed to delete all credentials");

    assert!(creds_db.get_local_credentials(&provider1).is_err());
    assert!(creds_db.get_remote_credentials(&provider1).unwrap().is_none());
    assert!(creds_db.get_consumed_salts(&provider1).is_err());
    assert!(creds_db.get_local_credentials(&provider2).is_err());
    assert!(creds_db.get_remote_credentials(&provider2).unwrap().is_none());
    assert!(creds_db.get_consumed_salts(&provider2).is_err());
}

#[test]
#[serial]
fn test_delete_credentials_for_provider() {
    let creds_db = create_db_with_data();
    let provider1 = ProviderName("provider1".to_string());
    let provider2 = ProviderName("provider2".to_string());

    creds_db
        .delete_credentials_for_provider(&provider1)
        .expect("Failed to delete credentials for provider");

    assert!(creds_db.get_local_credentials(&provider1).is_err());
    assert!(creds_db.get_remote_credentials(&provider1).unwrap().is_none());
    assert!(creds_db.get_consumed_salts(&provider1).is_err());
    assert!(creds_db.get_local_credentials(&provider2).is_ok());
    assert!(creds_db.get_remote_credentials(&provider2).is_ok());
    assert!(creds_db.get_consumed_salts(&provider2).is_ok());
}

#[test]
#[serial]
fn test_insert_and_get_consumed_salts() {
    let creds_db = create_credentials_database(
        create_database_storage().expect("Failed to get local app data dir"),
    );
    let provider = ProviderName("provider".to_string());
    let mut consumed_salts_book = ConsumedSaltsBook::default();
    let mut consumed_salts = ConsumedSalts::default();
    consumed_salts.salt_mut().push(vec![1, 2, 3]);
    let _ = consumed_salts_book.consumed_salts_map_mut().insert(123_u32, consumed_salts);

    creds_db
        .insert_consumed_salts(&provider, consumed_salts_book.clone())
        .expect("Failed to insert consumed salts");

    let retrieved_salts =
        creds_db.get_consumed_salts(&provider).expect("Failed to get consumed salts");

    let expected_map = consumed_salts_book.consumed_salts_map();
    let retrieved_map = retrieved_salts.consumed_salts_map();

    assert_eq!(
        expected_map.len(),
        retrieved_map.len(),
        "Mismatched number of credential IDs in salts map"
    );

    for (key, expected_salts) in expected_map.into_iter() {
        let Some(retrieved_salts) = retrieved_map.get(key) else {
            panic!("Missing credential ID in retrieved salts map for key: {}", key);
        };

        let expected_salt_set: std::collections::HashSet<_> =
            expected_salts.salt().into_iter().collect();
        let retrieved_salt_set: std::collections::HashSet<_> =
            retrieved_salts.salt().into_iter().collect();

        assert_eq!(
            expected_salt_set, retrieved_salt_set,
            "Mismatched salts for credential ID: {}",
            key
        );
    }
}

#[test]
#[serial]
fn test_insert_and_get_local_credentials() {
    let creds_db = create_credentials_database(
        create_database_storage().expect("Failed to get local app data dir"),
    );

    let provider = ProviderName("provider".to_string());

    let local_credential_book = LocalCredentialBook::default();

    creds_db
        .insert_local_credentials(&provider, local_credential_book.clone())
        .expect("Failed to insert local credentials");

    let retrieved_creds =
        creds_db.get_local_credentials(&provider).expect("Failed to get local credentials");

    let expected_map = local_credential_book.local_credentials();
    let retrieved_map = retrieved_creds.local_credentials();

    assert_eq!(expected_map.len(), retrieved_map.len(), "Mismatched number of credential scopes");

    for (key, expected_creds) in expected_map.into_iter() {
        let Some(retrieved_creds) = retrieved_map.get(key) else {
            panic!("Missing credential scope in retrieved map for key: {}", key);
        };

        assert_eq!(
            expected_creds.broadcast_credentials().len(),
            retrieved_creds.broadcast_credentials().len(),
            "Mismatched number of broadcast_credentials for scope key: {}",
            key
        );

        let expected_bc_ids: std::collections::HashSet<_> =
            expected_creds.broadcast_credentials().into_iter().map(|c| c.id()).collect();
        let retrieved_bc_ids: std::collections::HashSet<_> =
            retrieved_creds.broadcast_credentials().into_iter().map(|c| c.id()).collect();
        assert_eq!(
            expected_bc_ids, retrieved_bc_ids,
            "Mismatched broadcast_credential IDs for scope key: {}",
            key
        );

        assert_eq!(
            expected_creds.converted_discovery_credentials().len(),
            retrieved_creds.converted_discovery_credentials().len(),
            "Mismatched number of converted_discovery_credentials for scope key: {}",
            key
        );

        let expected_dc_ids: std::collections::HashSet<_> =
            expected_creds.converted_discovery_credentials().into_iter().map(|c| c.id()).collect();
        let retrieved_dc_ids: std::collections::HashSet<_> =
            retrieved_creds.converted_discovery_credentials().into_iter().map(|c| c.id()).collect();
        assert_eq!(
            expected_dc_ids, retrieved_dc_ids,
            "Mismatched converted_discovery_credential IDs for scope key: {}",
            key
        );
    }
}

#[test]
#[serial]
fn test_insert_and_get_remote_credentials() {
    let creds_db = create_credentials_database(
        create_database_storage().expect("Failed to get local app data dir"),
    );

    let provider = ProviderName("provider".to_string());

    let remote_credential_book = RemoteCredentialBook::default();

    creds_db
        .insert_remote_credentials(&provider, remote_credential_book.clone())
        .expect("Failed to insert remote credentials");

    let retrieved_creds = creds_db
        .get_remote_credentials(&provider)
        .expect("Failed to get remote credentials")
        .expect("should exist");

    assert_eq!(
        remote_credential_book.self_remote_credentials().len(),
        retrieved_creds.self_remote_credentials().len(),
        "Mismatched number of self_remote_credentials"
    );
    let expected_self_ids: std::collections::HashSet<_> =
        remote_credential_book.self_remote_credentials().into_iter().map(|c| c.id()).collect();
    let retrieved_self_ids: std::collections::HashSet<_> =
        retrieved_creds.self_remote_credentials().into_iter().map(|c| c.id()).collect();
    assert_eq!(expected_self_ids, retrieved_self_ids, "Mismatched self_remote_credential IDs");

    assert_eq!(
        remote_credential_book.contacts_remote_credentials().len(),
        retrieved_creds.contacts_remote_credentials().len(),
        "Mismatched number of contacts_remote_credentials"
    );
    let expected_contacts_ids: std::collections::HashSet<_> =
        remote_credential_book.contacts_remote_credentials().into_iter().map(|c| c.id()).collect();
    let retrieved_contacts_ids: std::collections::HashSet<_> =
        retrieved_creds.contacts_remote_credentials().into_iter().map(|c| c.id()).collect();
    assert_eq!(
        expected_contacts_ids, retrieved_contacts_ids,
        "Mismatched contacts_remote_credential IDs"
    );
}

#[test]
#[serial]
fn test_delete_credentials_does_not_delete_saved_devices() {
    let storage = create_database_storage().expect("Failed to get local app data dir");
    let db = Arc::new(CredentialsDatabaseImpl::new(storage));
    let creds_db: Arc<dyn CredentialsDatabase> = db.clone();
    let saved_devices_db: Arc<dyn SavedDevicesDatabase> = db;

    let provider = ProviderName("provider1".to_string());

    // Insert credentials
    creds_db
        .insert_local_credentials(&provider, LocalCredentialBook::default())
        .expect("Failed to insert local credentials");

    // Insert SDRs
    let mut book = SavedDeviceRecordBook::new();
    let mut record = SavedDeviceRecord::new();
    record.set_id(123);
    {
        let mut list = credential_proto::proto::SavedDeviceRecords::new();
        list.records_mut().push(record);
        let _ = book
            .saved_device_records_mut()
            .insert(i32::from(ProtoVisibilityScope::ContactsGroup), list);
    }
    saved_devices_db.insert_saved_device_records(book).unwrap();

    // Delete credentials
    creds_db.delete_all_credentials().expect("Failed to delete all credentials");

    // Verify credentials are gone
    assert!(creds_db.get_local_credentials(&provider).is_err());

    // Verify SDRs are STILL there
    let retrieved = saved_devices_db.get_saved_device_records().unwrap();
    let records_list = retrieved
        .saved_device_records()
        .get(i32::from(ProtoVisibilityScope::ContactsGroup))
        .unwrap();
    assert_eq!(records_list.records().len(), 1);
    assert_eq!(records_list.records().get(0).unwrap().id(), 123);

    // Delete SDRs
    saved_devices_db.delete_all_records().expect("Failed to delete all records");

    // Verify SDRs are gone
    let retrieved = saved_devices_db.get_saved_device_records().unwrap();
    assert_eq!(retrieved.saved_device_records().len(), 0);
}

#[test]
#[serial]
fn test_insert_and_get_saved_device_records() {
    let storage = create_database_storage().expect("Failed to get local app data dir");
    let db = Arc::new(CredentialsDatabaseImpl::new(storage));
    let saved_devices_db: Arc<dyn SavedDevicesDatabase> = db;

    // By default, it should return an empty book
    let retrieved = saved_devices_db.get_saved_device_records().unwrap();
    assert_eq!(retrieved.saved_device_records().len(), 0);

    // Insert records
    let mut book = SavedDeviceRecordBook::new();
    let mut record1 = SavedDeviceRecord::new();
    record1.set_id(1);
    record1.set_start_time_millis(100);
    record1.set_end_time_millis(200);
    record1.set_signing_public_key(vec![1; 32]);
    record1.set_peer_public_key(vec![2; 32]);
    record1.set_visibility_scope(ProtoVisibilityScope::ContactsGroup);

    let mut record2 = SavedDeviceRecord::new();
    record2.set_id(2);
    record2.set_start_time_millis(300);
    record2.set_end_time_millis(400);
    record2.set_signing_public_key(vec![3; 32]);
    record2.set_peer_public_key(vec![4; 32]);
    record2.set_visibility_scope(ProtoVisibilityScope::SelfGroup);

    {
        let mut list1 = credential_proto::proto::SavedDeviceRecords::new();
        list1.records_mut().push(record1);
        let _ = book
            .saved_device_records_mut()
            .insert(i32::from(ProtoVisibilityScope::ContactsGroup), list1);

        let mut list2 = credential_proto::proto::SavedDeviceRecords::new();
        list2.records_mut().push(record2);
        let _ = book
            .saved_device_records_mut()
            .insert(i32::from(ProtoVisibilityScope::SelfGroup), list2);
    }

    saved_devices_db.insert_saved_device_records(book.clone()).unwrap();

    // Retrieve and verify
    let retrieved = saved_devices_db.get_saved_device_records().unwrap();
    assert_eq!(retrieved.saved_device_records().len(), 2);

    let list1 = retrieved
        .saved_device_records()
        .get(i32::from(ProtoVisibilityScope::ContactsGroup))
        .unwrap();
    let retrieved_record1 = list1.records().get(0).unwrap();
    assert_eq!(retrieved_record1.id(), 1);
    assert_eq!(retrieved_record1.start_time_millis(), 100);
    assert_eq!(retrieved_record1.end_time_millis(), 200);
    assert_eq!(retrieved_record1.signing_public_key(), vec![1; 32]);
    assert_eq!(retrieved_record1.peer_public_key(), vec![2; 32]);

    let list2 =
        retrieved.saved_device_records().get(i32::from(ProtoVisibilityScope::SelfGroup)).unwrap();
    let retrieved_record2 = list2.records().get(0).unwrap();
    assert_eq!(retrieved_record2.id(), 2);
    assert_eq!(retrieved_record2.start_time_millis(), 300);
    assert_eq!(retrieved_record2.end_time_millis(), 400);
    assert_eq!(retrieved_record2.signing_public_key(), vec![3; 32]);
    assert_eq!(retrieved_record2.peer_public_key(), vec![4; 32]);
}
