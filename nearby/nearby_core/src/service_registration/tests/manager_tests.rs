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
use crate::broadcast::wakeup_scan::{MockWakeupScan, WakeupScanState};
use crate::service_registration::manager::ServiceRegistrationManagerV2Impl;
use crate::service_registration::{MockBroadcastEngineV2, ServiceRegistrationManagerV2};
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
    let mut mock_broadcast_engine = MockBroadcastEngineV2::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());

    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());
    let (registered_discovery_protocol_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerV2Impl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_discovery_protocol_sender,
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
    let mut mock_broadcast_engine = MockBroadcastEngineV2::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());
    let (registered_discovery_protocol_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerV2Impl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_discovery_protocol_sender,
    );

    let service_id = ServiceId::new(100);
    let config = create_test_config(service_id, false);

    manager.register_service(config).await.expect("Failed to register service");

    // Should NOT be active if no unsolicited broadcast and no wakeup
    assert!(active_service_config_receiver.borrow().is_empty());
}

#[tokio::test(start_paused = true)]
async fn test_unregister_service() {
    let mut mock_broadcast_engine = MockBroadcastEngineV2::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());
    let (registered_discovery_protocol_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerV2Impl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_discovery_protocol_sender,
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
    let mut mock_broadcast_engine = MockBroadcastEngineV2::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());
    let (registered_discovery_protocol_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerV2Impl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_discovery_protocol_sender,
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
    let mut mock_broadcast_engine = MockBroadcastEngineV2::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_| Ok(()));

    let (active_service_config_sender, _) = watch::channel(HashMap::new());
    let (registered_discovery_protocol_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerV2Impl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_discovery_protocol_sender,
    );

    let mut wakeup_rx = manager.on_wakeup_observed();
    assert!(wakeup_rx.borrow().is_empty());

    let service_id = ServiceId::new(100);
    let mut mapping = HashMap::new();
    mapping.insert(service_id, VisibilityScope::Everyone);

    wake_up_tx.send(WakeupScanState { service_id_visibility_mapping: mapping }).unwrap();

    // Give it a bit of time for the background task to process
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert!(wakeup_rx.borrow_and_update().contains(&service_id));
}

#[tokio::test(start_paused = true)]
async fn test_set_unsecured_metadata() {
    let mut mock_broadcast_engine = MockBroadcastEngineV2::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());
    let (registered_discovery_protocol_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerV2Impl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_discovery_protocol_sender,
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
    let mut mock_broadcast_engine = MockBroadcastEngineV2::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_| Ok(()));

    let (active_service_config_sender, mut active_service_config_receiver) =
        watch::channel(HashMap::new());
    let (registered_discovery_protocol_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerV2Impl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_discovery_protocol_sender,
    );

    let service_id = ServiceId::new(100);
    let config = create_test_config(service_id, false);

    manager.register_service(config).await.expect("Failed to register service");
    assert!(active_service_config_receiver.borrow().is_empty());

    // Trigger wakeup for this service
    let mut mapping = HashMap::new();
    mapping.insert(service_id, VisibilityScope::Contacts);

    wake_up_tx.send(WakeupScanState { service_id_visibility_mapping: mapping }).unwrap();

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let active_configs = active_service_config_receiver.borrow_and_update();
    assert!(active_configs.contains_key(&service_id));
}

#[tokio::test(start_paused = true)]
async fn test_get_qr_code_payload() {
    let mut mock_broadcast_engine = MockBroadcastEngineV2::new();
    let mut mock_wake_up_scan = MockWakeupScan::new();

    let (_wake_up_tx, wake_up_rx) =
        watch::channel(WakeupScanState { service_id_visibility_mapping: HashMap::new() });

    mock_wake_up_scan.expect_wakeup_scan_state().return_const(wake_up_rx);
    mock_wake_up_scan.expect_enable_wakeup_scan().returning(|| ());
    mock_broadcast_engine.expect_on_wake_up_state_changed().returning(|_| ());
    mock_broadcast_engine.expect_set_requests().returning(|_| Ok(()));

    let (active_service_config_sender, _) = watch::channel(HashMap::new());
    let (registered_discovery_protocol_sender, _) = watch::channel(Default::default());

    let manager = ServiceRegistrationManagerV2Impl::new(
        Arc::new(mock_broadcast_engine),
        Arc::new(mock_wake_up_scan),
        active_service_config_sender,
        registered_discovery_protocol_sender,
    );

    let service_id = ServiceId::new(100);

    // NotFound if not registered
    assert!(manager.get_qr_code_payload(service_id).is_err());

    let config = create_test_config(service_id, true);
    manager.register_service(config).await.expect("Failed to register service");

    let qr_payload = manager.get_qr_code_payload(service_id).expect("Failed to get QR payload");
    assert!(qr_payload.payload().is_empty()); // Current TODO implementation returns empty
}
