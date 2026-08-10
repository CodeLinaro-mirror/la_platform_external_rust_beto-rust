// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

use crate::api::{AuthenticationPolicy, ServiceConfig, ServiceId, VisibilityScope};
use crate::service_registration::cache::RecentServiceIdsCache;
use crate::service_registration::engine::INSTANT_ON_LOST_PERIOD_MS;
use crate::service_registration::manager::ServiceRegistrationManagerImpl;
use crate::service_registration::wakeup_scan::{MockWakeupScan, WakeupScanState};
use crate::service_registration::{
    MockBroadcastEngine, ServiceRegistrationManager, TemporaryCredentialInfo,
};
use std::time::Duration;

use identity_manager::types::{CredentialDomain, IdentityHandle};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::watch;

fn create_test_config(service_id: ServiceId, use_unsolicited_broadcast: bool) -> ServiceConfig {
    ServiceConfig::new(
        service_id,
        VisibilityScope::Contacts,
        AuthenticationPolicy::default(),
        use_unsolicited_broadcast,
        None,
    )
}

#[tokio::test(start_paused = true)]
async fn test_register_service_unsolicited() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());

    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_id = ServiceId::new(100);
    let config = create_test_config(service_id, true);

    manager.register_service(config).await.expect("Failed to register service");

    // Verify active service config updated
    {
        let active_configs = active_service_config_receiver.borrow_and_update();
        assert!(active_configs.contains_key(&service_id));
        assert_eq!(
            active_configs.get(&service_id).unwrap().visibility_scope,
            VisibilityScope::Contacts
        );
    }
}

#[tokio::test(start_paused = true)]
async fn test_register_service_not_unsolicited() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_id = ServiceId::new(100);
    let config = create_test_config(service_id, false);

    manager.register_service(config).await.expect("Failed to register service");

    // Should NOT be active if no unsolicited broadcast and no wakeup
    assert!(active_service_config_receiver.borrow().is_empty());
}

#[tokio::test(start_paused = true)]
async fn test_unregister_service() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_wake_up_scan.expect_disable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_id = ServiceId::new(100);
    let config = create_test_config(service_id, true);

    manager.register_service(config).await.expect("Failed to register service");
    assert!(active_service_config_receiver.borrow().contains_key(&service_id));

    manager.unregister_service(service_id).await;
    assert!(!active_service_config_receiver.borrow().contains_key(&service_id));
}

#[tokio::test(start_paused = true)]
async fn test_temporary_public_visibility() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_id = ServiceId::new(100);
    let config = create_test_config(service_id, false);

    manager.register_service(config).await.expect("Failed to register service");
    assert!(active_service_config_receiver.borrow().is_empty());

    // Request temporary public visibility
    let _rx = manager
        .request_temporary_public_visibility(service_id)
        .await
        .expect("Failed to request visibility");

    {
        let active_configs = active_service_config_receiver.borrow_and_update();
        assert!(active_configs.contains_key(&service_id));
        assert_eq!(
            active_configs.get(&service_id).unwrap().visibility_scope,
            VisibilityScope::Everyone
        );
    }

    // Cancel it
    manager.cancel_temporary_public_visibility(service_id).await;
    assert!(active_service_config_receiver.borrow().is_empty());
}

#[tokio::test(start_paused = true)]
async fn test_on_wakeup_observed() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, _) = watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let mut wakeup_rx = manager.on_wakeup_observed();
    assert!(wakeup_rx.borrow().is_empty());

    let service_id = ServiceId::new(100);
    let mut mapping = HashMap::new();
    mapping.insert(service_id, std::collections::HashSet::from([VisibilityScope::Everyone]));

    wake_up_tx.send(WakeupScanState { service_id_visibility_mapping: mapping }).unwrap();

    // Give it a bit of time for the background task to process
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert!(wakeup_rx.borrow_and_update().contains(&service_id));
}

#[tokio::test(start_paused = true)]
async fn test_set_unsecured_metadata() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_id = ServiceId::new(100);
    let config = create_test_config(service_id, true);

    manager.register_service(config).await.expect("Failed to register service");

    let metadata = vec![1, 2, 3];
    manager.set_unsecured_metadata(service_id, Some(metadata.clone()));

    // set_unsecured_metadata spawns a task, so we need to wait
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    {
        let active_configs = active_service_config_receiver.borrow_and_update();
        assert_eq!(active_configs.get(&service_id).unwrap().unsecured_metadata, Some(metadata));
    }
}

#[tokio::test(start_paused = true)]
async fn test_wakeup_triggers_active_service() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_id = ServiceId::new(100);
    let config = create_test_config(service_id, false);

    manager.register_service(config).await.expect("Failed to register service");
    assert!(active_service_config_receiver.borrow().is_empty());

    // Trigger wakeup for this service
    let mut mapping = HashMap::new();
    mapping.insert(service_id, std::collections::HashSet::from([VisibilityScope::Contacts]));

    wake_up_tx.send(WakeupScanState { service_id_visibility_mapping: mapping }).unwrap();

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let active_configs = active_service_config_receiver.borrow_and_update();
    assert!(active_configs.contains_key(&service_id));
}

#[tokio::test(start_paused = true)]
async fn test_secure_wakeup_visibility_scopes() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_id = ServiceId::new(100);
    let config = create_test_config(service_id, false);

    manager.register_service(config).await.expect("Failed to register service");
    assert!(active_service_config_receiver.borrow().is_empty());

    // 1. Send Everyone scope wakeup -> Should remain quiescent because Contacts < Everyone
    let mut mapping = HashMap::new();
    mapping.insert(service_id, std::collections::HashSet::from([VisibilityScope::Everyone]));
    wake_up_tx.send(WakeupScanState { service_id_visibility_mapping: mapping }).unwrap();

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(active_service_config_receiver.borrow_and_update().is_empty());

    // 2. Send SelfScope wakeup (narrower scope) -> Should activate because SelfScope <= Contacts
    let mut mapping = HashMap::new();
    mapping.insert(service_id, std::collections::HashSet::from([VisibilityScope::SelfScope]));
    wake_up_tx.send(WakeupScanState { service_id_visibility_mapping: mapping }).unwrap();

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    {
        let active_configs = active_service_config_receiver.borrow_and_update();
        assert!(active_configs.contains_key(&service_id));
    }

    // 3. Send Contacts scope wakeup (exact match) -> Should activate because Contacts <= Contacts
    let mut mapping = HashMap::new();
    mapping.insert(service_id, std::collections::HashSet::from([VisibilityScope::Contacts]));
    wake_up_tx.send(WakeupScanState { service_id_visibility_mapping: mapping }).unwrap();

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    {
        let active_configs = active_service_config_receiver.borrow_and_update();
        assert!(active_configs.contains_key(&service_id));
    }
}

#[tokio::test(start_paused = true)]
async fn test_secure_wakeup_visibility_scopes_multi_service_isolation() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_contacts = ServiceId::new(101);
    let service_self = ServiceId::new(102);

    let config_contacts = ServiceConfig::new(
        service_contacts,
        VisibilityScope::Contacts,
        AuthenticationPolicy::default(),
        false,
        None,
    );
    let config_self = ServiceConfig::new(
        service_self,
        VisibilityScope::SelfScope,
        AuthenticationPolicy::default(),
        false,
        None,
    );

    manager.register_service(config_contacts).await.expect("Failed to register Contacts service");
    manager.register_service(config_self).await.expect("Failed to register SelfScope service");

    // Send Contacts wakeup ONLY for service_self (registered with SelfScope)
    let mut mapping = HashMap::new();
    mapping.insert(service_self, std::collections::HashSet::from([VisibilityScope::Contacts]));

    wake_up_tx.send(WakeupScanState { service_id_visibility_mapping: mapping }).unwrap();

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let active_configs = active_service_config_receiver.borrow_and_update();
    // service_self should NOT be activated because observed scope (Contacts) exceeds registered limit (SelfScope)
    assert!(active_configs.is_empty());
}

#[tokio::test(start_paused = true)]
async fn test_get_out_of_band_discovery_payload() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    let dummy_handle = identity_manager::types::IdentityHandle::new(
        1,
        unified_protocol_common::ProviderName::default(),
        VisibilityScope::Contacts,
    );
    let dummy_handle_clone = dummy_handle.clone();
    let dummy_handle_clone2 = dummy_handle.clone();

    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());

    let mut seq = mockall::Sequence::new();
    mock_broadcast_engine
        .expect_set_requests()
        .times(1)
        .in_sequence(&mut seq)
        .withf(|_, temp_creds| temp_creds.is_empty())
        .returning(|_, _| Ok(()));

    let dummy_handle_clone_for_expect = dummy_handle_clone.clone();
    mock_broadcast_engine
        .expect_set_requests()
        .times(1)
        .in_sequence(&mut seq)
        .withf(move |_, temp_creds| {
            temp_creds.get(&ServiceId::new(100))
                == Some(&TemporaryCredentialInfo {
                    handles: vec![dummy_handle_clone_for_expect.clone()],
                    service_specific_info: None,
                })
        })
        .returning(|_, _| Ok(()));

    let (active_service_config_sender, _) = watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let mut mock_codec = identity_codec::api::MockCodec::new();
    mock_codec
        .expect_encode_oob_payload()
        .times(1)
        .returning(move || Ok(("oob_encoded_payload".to_string(), dummy_handle_clone2.clone())));

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(mock_codec),
    );

    let service_id = ServiceId::new(100);
    let config = create_test_config(service_id, true);
    manager.register_service(config).await.expect("Failed to register service");

    let oob_payload = manager
        .get_out_of_band_discovery_payload(service_id)
        .await
        .expect("Failed to get OOB payload");
    assert_eq!(oob_payload.payload(), b"oob_encoded_payload");
}
#[tokio::test(start_paused = true)]
async fn test_unregister_all_services_disables_wakeup_scan() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    let disable_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let disable_called_clone = disable_called.clone();
    mock_wake_up_scan.expect_disable_wakeup_scan().times(1).returning(move || {
        disable_called_clone.store(true, std::sync::atomic::Ordering::SeqCst);
    });

    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, _) = watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_id_1 = ServiceId::new(100);
    let config_1 = create_test_config(service_id_1, true);
    let service_id_2 = ServiceId::new(200);
    let config_2 = create_test_config(service_id_2, true);

    manager.register_service(config_1).await.expect("Failed to register service 1");
    manager.register_service(config_2).await.expect("Failed to register service 2");

    // Unregister first service, should not disable wakeup scan
    manager.unregister_service(service_id_1).await;

    // Unregister second service, should disable wakeup scan after INSTANT_ON_LOST_PERIOD_MS
    manager.unregister_service(service_id_2).await;

    // Advance halfway through the instant-on-lost period
    tokio::time::sleep(Duration::from_millis(INSTANT_ON_LOST_PERIOD_MS / 2)).await;

    // Verify that disable_wakeup_scan has NOT been called intermediately
    assert!(!disable_called.load(std::sync::atomic::Ordering::SeqCst));

    // Advance the remaining duration
    tokio::time::sleep(Duration::from_millis(INSTANT_ON_LOST_PERIOD_MS / 2 + 10)).await;

    // Verify that disable_wakeup_scan WAS called after the full delay
    assert!(disable_called.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn test_unregister_service_does_not_disable_wakeup_scan_if_reregistered() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    // disable_wakeup_scan should never be called since a service is re-registered before timer expires
    mock_wake_up_scan.expect_disable_wakeup_scan().times(0);

    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, _) = watch::channel(HashMap::new());
    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_id_1 = ServiceId::new(100);
    let config_1 = create_test_config(service_id_1, true);
    let service_id_2 = ServiceId::new(200);
    let config_2 = create_test_config(service_id_2, true);

    manager.register_service(config_1).await.expect("Failed to register service 1");
    manager.unregister_service(service_id_1).await;

    // Advance time by half the instant on lost period
    tokio::time::sleep(Duration::from_millis(INSTANT_ON_LOST_PERIOD_MS / 2)).await;

    // Register a new service before the delay finishes
    manager.register_service(config_2).await.expect("Failed to register service 2");

    // Advance time past the original disable delay
    tokio::time::sleep(Duration::from_millis(INSTANT_ON_LOST_PERIOD_MS + 10)).await;
}

#[tokio::test(start_paused = true)]
async fn test_unregister_reregister_unregister_delays_disable_wakeup_scan() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    let disable_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let disable_called_clone = disable_called.clone();
    mock_wake_up_scan.expect_disable_wakeup_scan().times(1).returning(move || {
        disable_called_clone.store(true, std::sync::atomic::Ordering::SeqCst);
    });

    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_, _| Ok(()));

    let (active_service_config_sender, _) = watch::channel(HashMap::new());
    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(identity_codec::api::MockCodec::new()),
    );

    let service_id_1 = ServiceId::new(100);
    let config_1 = create_test_config(service_id_1, true);
    let service_id_2 = ServiceId::new(200);
    let config_2 = create_test_config(service_id_2, true);

    // 1. Register and unregister service 1 -> spawns Timer 1 (t = 3000ms)
    manager.register_service(config_1).await.expect("Failed to register service 1");
    manager.unregister_service(service_id_1).await;

    // 2. Advance time by 1500ms
    tokio::time::sleep(Duration::from_millis(INSTANT_ON_LOST_PERIOD_MS / 2)).await;

    // 3. Register and unregister service 2 -> spawns Timer 2 (t = 1500ms + 3000ms = 4500ms)
    manager.register_service(config_2).await.expect("Failed to register service 2");
    manager.unregister_service(service_id_2).await;

    // 4. Advance time by another 1500ms + 10ms (reaching t = 3010ms, past Timer 1's scheduled time)
    tokio::time::sleep(Duration::from_millis(INSTANT_ON_LOST_PERIOD_MS / 2 + 10)).await;

    // Verify that disable_wakeup_scan has NOT been called by Timer 1
    assert!(!disable_called.load(std::sync::atomic::Ordering::SeqCst));

    // 5. Advance time by another 1500ms (reaching t = 4510ms, past Timer 2's scheduled time)
    tokio::time::sleep(Duration::from_millis(INSTANT_ON_LOST_PERIOD_MS / 2)).await;

    // Verify that disable_wakeup_scan WAS called by Timer 2 after the second full delay
    assert!(disable_called.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn test_temporary_credentials_lifecycle() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());

    let (temp_creds_tx, mut temp_creds_rx) = tokio::sync::mpsc::unbounded_channel();
    mock_broadcast_engine.expect_set_requests().returning(move |_, temp_creds| {
        let _ = temp_creds_tx.send(temp_creds);
        Ok(())
    });

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let dummy_handle1 = identity_manager::types::IdentityHandle::new(
        1,
        unified_protocol_common::ProviderName::default(),
        VisibilityScope::Contacts,
    );
    let dummy_handle1_clone = dummy_handle1.clone();
    let dummy_handle1_clone2 = dummy_handle1.clone();

    let dummy_handle2 = identity_manager::types::IdentityHandle::new(
        2,
        unified_protocol_common::ProviderName::default(),
        VisibilityScope::Contacts,
    );
    let dummy_handle2_clone = dummy_handle2.clone();
    let dummy_handle2_clone2 = dummy_handle2.clone();

    let mut mock_codec = identity_codec::api::MockCodec::new();
    let mut seq = mockall::Sequence::new();
    mock_codec
        .expect_encode_oob_payload()
        .times(1)
        .in_sequence(&mut seq)
        .returning(move || Ok(("oob_encoded_payload1".to_string(), dummy_handle1_clone.clone())));
    mock_codec
        .expect_encode_oob_payload()
        .times(1)
        .in_sequence(&mut seq)
        .returning(move || Ok(("oob_encoded_payload2".to_string(), dummy_handle2_clone.clone())));

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(mock_codec),
    );

    // Let monitor_wake_up_scan run its initial loop
    tokio::task::yield_now().await;

    let service_id = ServiceId::new(100);
    // Register with SelfScope
    let config = ServiceConfig::new(
        service_id,
        VisibilityScope::SelfScope,
        AuthenticationPolicy::default(),
        true, // use_unsolicited_broadcast to make it active
        None,
    );

    manager.register_service(config).await.expect("Failed to register service");

    // Consume initial empty messages (one from monitor, one from register)
    let _ = temp_creds_rx.recv().await.unwrap();
    let _ = temp_creds_rx.recv().await.unwrap();

    // Verify initial visibility is SelfScope
    {
        let active_configs = active_service_config_receiver.borrow_and_update();
        assert!(active_configs.contains_key(&service_id));
        assert_eq!(
            active_configs.get(&service_id).unwrap().visibility_scope,
            VisibilityScope::SelfScope
        );
    }

    // Trigger OOB 1 which pushes first temp credential to engine
    let oob1 = manager
        .get_out_of_band_discovery_payload(service_id)
        .await
        .expect("Failed to get OOB payload");
    assert_eq!(oob1.payload(), b"oob_encoded_payload1");

    // Verify the engine received the first temp credential
    let received_creds = temp_creds_rx.recv().await.unwrap();
    assert_eq!(
        received_creds.get(&service_id),
        Some(&TemporaryCredentialInfo {
            handles: vec![dummy_handle1_clone2.clone()],
            service_specific_info: None,
        })
    );

    // Sleep 5 minutes
    tokio::time::sleep(std::time::Duration::from_secs(300)).await;

    // Trigger OOB 2 which pushes second temp credential to engine
    let oob2 = manager
        .get_out_of_band_discovery_payload(service_id)
        .await
        .expect("Failed to get OOB payload");
    assert_eq!(oob2.payload(), b"oob_encoded_payload2");

    // Verify the engine received both temp credentials (order: [1, 2])
    let received_creds = temp_creds_rx.recv().await.unwrap();
    assert_eq!(
        received_creds.get(&service_id),
        Some(&TemporaryCredentialInfo {
            handles: vec![dummy_handle1_clone2.clone(), dummy_handle2_clone2.clone()],
            service_specific_info: None,
        })
    );

    // Sleep another 5 minutes (total 10 minutes from OOB 1) -> OOB 1 should expire
    tokio::time::sleep(std::time::Duration::from_secs(300)).await;

    // Verify the engine received updated credentials (only OOB 2 remains)
    let received_creds = temp_creds_rx.recv().await.unwrap();
    assert_eq!(
        received_creds.get(&service_id),
        Some(&TemporaryCredentialInfo {
            handles: vec![dummy_handle2_clone2.clone()],
            service_specific_info: None,
        })
    );

    // Sleep another 5 minutes (total 10 minutes from OOB 2) -> OOB 2 should expire
    tokio::time::sleep(std::time::Duration::from_secs(300)).await;

    // Verify the engine received empty temp credentials (both expired)
    let received_creds_after_timeout = temp_creds_rx.recv().await.unwrap();
    assert!(received_creds_after_timeout
        .get(&service_id)
        .map(|info| info.handles.is_empty())
        .unwrap_or(true));
}

#[tokio::test(start_paused = true)]
async fn test_temporary_contact_visibility_requires_encrypted_broadcast() {
    let mut mock_broadcast_engine = MockBroadcastEngine::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());

    let (temp_creds_tx, mut temp_creds_rx) = tokio::sync::mpsc::unbounded_channel();
    mock_broadcast_engine.expect_set_requests().returning(move |_, temp_creds| {
        let _ = temp_creds_tx.send(temp_creds);
        Ok(())
    });

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());

    let (registered_service_ids_sender, _) = watch::channel(Default::default());

    let dummy_handle = identity_manager::types::IdentityHandle::new(
        1,
        unified_protocol_common::ProviderName::default(),
        VisibilityScope::Contacts,
    );
    let dummy_handle_clone = dummy_handle.clone();

    let mut mock_codec = identity_codec::api::MockCodec::new();
    mock_codec
        .expect_encode_oob_payload()
        .returning(move || Ok(("oob_encoded_payload".to_string(), dummy_handle_clone.clone())));

    let manager = ServiceRegistrationManagerImpl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_service_ids_sender,
        Arc::new(RecentServiceIdsCache::default()),
        Arc::new(mock_codec),
    );

    // Let monitor_wake_up_scan run its initial loop
    tokio::task::yield_now().await;

    let service_id = ServiceId::new(100);
    // Register with SelfScope and use_unsolicited_broadcast = false
    let config = ServiceConfig::new(
        service_id,
        VisibilityScope::SelfScope,
        AuthenticationPolicy::default(),
        false, // use_unsolicited_broadcast = false
        None,
    );

    manager.register_service(config).await.expect("Failed to register service");

    // Consume initial empty messages (one from monitor, one from register)
    let _ = temp_creds_rx.recv().await.unwrap();
    let _ = temp_creds_rx.recv().await.unwrap();

    // Verify initial visibility is None (since use_unsolicited_broadcast is false and no wakeup)
    {
        let active_configs = active_service_config_receiver.borrow_and_update();
        assert!(!active_configs.contains_key(&service_id));
    }

    // Trigger OOB
    let _oob = manager
        .get_out_of_band_discovery_payload(service_id)
        .await
        .expect("Failed to get OOB payload");

    // Verify the engine received the temp credential
    let received_creds = temp_creds_rx.recv().await.unwrap();
    assert_eq!(
        received_creds.get(&service_id),
        Some(&TemporaryCredentialInfo {
            handles: vec![dummy_handle.clone()],
            service_specific_info: None,
        })
    );

    // Verify visibility is STILL None (because enable_encrypted_broadcast is false)
    {
        let active_configs = active_service_config_receiver.borrow_and_update();
        assert!(!active_configs.contains_key(&service_id));
    }

    // Trigger wakeup for this service (makes enable_encrypted_broadcast true)
    let mut mapping = HashMap::new();
    mapping.insert(service_id, std::collections::HashSet::from([VisibilityScope::SelfScope]));
    wake_up_tx.send(WakeupScanState { service_id_visibility_mapping: mapping }).unwrap();

    // Consume the message triggered by wakeup (temp credentials are still present)
    let received_creds_wakeup = temp_creds_rx.recv().await.unwrap();
    assert_eq!(
        received_creds_wakeup.get(&service_id),
        Some(&TemporaryCredentialInfo {
            handles: vec![dummy_handle.clone()],
            service_specific_info: None,
        })
    );

    // Wait for the update to propagate
    active_service_config_receiver.changed().await.expect("receiver changed");

    // Verify visibility is now SelfScope (min(Contacts, SelfScope))
    {
        let active_configs = active_service_config_receiver.borrow_and_update();
        assert_eq!(
            active_configs.get(&service_id).unwrap().visibility_scope,
            VisibilityScope::SelfScope
        );
    }

    // Sleep 10 minutes to trigger OOB timeout
    tokio::time::sleep(std::time::Duration::from_secs(600)).await;

    // Verify the engine received empty temp credentials (cleared)
    let received_creds_after_timeout = temp_creds_rx.recv().await.unwrap();
    assert!(received_creds_after_timeout.is_empty());

    // Verify visibility remains SelfScope (since we are still woken up)
    {
        let active_configs = active_service_config_receiver.borrow_and_update();
        assert_eq!(
            active_configs.get(&service_id).unwrap().visibility_scope,
            VisibilityScope::SelfScope
        );
    }

    // Clear wakeup
    wake_up_tx.send(WakeupScanState { service_id_visibility_mapping: HashMap::new() }).unwrap();

    // Consume the message triggered by clearing wakeup (temp credentials are empty)
    let received_creds_clear = temp_creds_rx.recv().await.unwrap();
    assert!(received_creds_clear.is_empty());

    // Wait for the update to propagate
    active_service_config_receiver.changed().await.expect("receiver changed");

    // Verify visibility is None again
    {
        let active_configs = active_service_config_receiver.borrow();
        assert!(!active_configs.contains_key(&service_id));
    }
}
