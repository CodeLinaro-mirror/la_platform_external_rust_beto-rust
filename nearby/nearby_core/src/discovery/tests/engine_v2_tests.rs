// Copyright 2026 Google LLC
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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//

use crate::discovery::engine::ScanRequest;
use crate::discovery::engine::{
    DiscoveryEngineImpl, MockDiscoveryEngineStateManager, MAX_FIXED_IDENTITY_HASHES,
};
use crate::discovery::{DiscoveryEngine, DiscoveryEnginePriority};
use crate::medium::{MediumScanPriority, MockMediumManager, ScanEvent, ScanId, ScanMedium};
use crate::service_registration::cache::{MockServiceIdCache, RecentServiceIdsCache};
use crate::service_registration::wakeup_scan::WakeupScan;
use crate::system_state::ScreenState;
use identity_codec::api::MockCodec;
use identity_manager::types::DiscoveryCredentialsChangesReceiver;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};
use tokio::time::{timeout, Duration};
use unified_protocol_common::ServiceId;

fn init_strict_test_panic_hook() {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            default_hook(info);
            std::process::abort();
        }));
    });
}

fn pending_discovery_credentials_changes() -> DiscoveryCredentialsChangesReceiver {
    let (tx, rx) = watch::channel(());
    Box::leak(Box::new(tx));
    DiscoveryCredentialsChangesReceiver::new_for_test(rx)
}

fn create_mock_codec() -> MockCodec {
    let mut mock_codec = MockCodec::new();
    mock_codec
        .expect_get_fixed_identity_hashes()
        .with(mockall::predicate::eq(vec![]), mockall::predicate::always())
        .returning(|_, _| vec![]);
    mock_codec
}

fn create_mock_sm() -> MockDiscoveryEngineStateManager {
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    mock_sm
        .expect_on_fixed_identity_hash_changed()
        .with(mockall::predicate::eq(vec![]))
        .returning(|_| Ok(None));
    mock_sm
}
#[tokio::test(start_paused = true)]
async fn test_set_priority() {
    init_strict_test_panic_hook();
    let mut mock_sm = create_mock_sm();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = create_mock_codec();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_codec
        .expect_subscribe_to_discovery_credentials_changes()
        .returning(pending_discovery_credentials_changes);

    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    // Expect initial screen state call from spawn_screen_state_subscriber
    mock_sm
        .expect_on_screen_state_changed()
        .with(mockall::predicate::eq(ScreenState::Off))
        .returning(|_| Ok(None));

    let scan_request = ScanRequest {
        priority: MediumScanPriority::Passive,
        mediums: HashSet::from([ScanMedium::Ble]),
        fixed_identity_hashes: None,
    };
    let scan_request_clone = scan_request.clone();

    mock_sm
        .expect_set_priority()
        .with(mockall::predicate::eq(DiscoveryEnginePriority::Passive))
        .returning(move |_| Ok(Some(scan_request_clone.clone())))
        .times(1);

    mock_medium
        .expect_update_scan()
        .with(
            mockall::predicate::eq(scan_request.priority),
            mockall::predicate::eq(scan_request.mediums),
            mockall::predicate::eq(scan_request.fixed_identity_hashes.clone()),
        )
        .returning(|_, _, _| Box::pin(async { Ok(()) }))
        .times(1);

    let (_, rx_service_ids) = watch::channel(HashSet::new());
    let engine = DiscoveryEngineImpl::new(
        mock_sm,
        Arc::new(mock_codec),
        Arc::new(mock_medium),
        rx,
        rx_service_ids,
        Arc::new(RecentServiceIdsCache::default()),
    );

    assert!(engine.set_priority(DiscoveryEnginePriority::Passive).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_screen_state_change_triggers_sm() {
    init_strict_test_panic_hook();
    let mut mock_sm = create_mock_sm();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = create_mock_codec();

    mock_codec.expect_get_fixed_identity_hashes().returning(|_, _| vec![]);
    mock_sm.expect_on_fixed_identity_hash_changed().returning(|_| Ok(None));

    let (tx, rx) = watch::channel(ScreenState::Off);
    mock_codec
        .expect_subscribe_to_discovery_credentials_changes()
        .returning(pending_discovery_credentials_changes);

    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    // Initial call
    mock_sm
        .expect_on_screen_state_changed()
        .with(mockall::predicate::eq(ScreenState::Off))
        .returning(|_| Ok(None));

    // Wait for the second call
    let (notif_tx, mut notif_rx) = mpsc::channel(1);
    let scan_request = ScanRequest {
        priority: MediumScanPriority::Active,
        mediums: HashSet::from([ScanMedium::Ble]),
        fixed_identity_hashes: None,
    };
    let scan_request_clone = scan_request.clone();

    mock_sm
        .expect_on_screen_state_changed()
        .with(mockall::predicate::eq(ScreenState::Unlocked))
        .returning(move |_| {
            let _ = notif_tx.try_send(());
            Ok(Some(scan_request_clone.clone()))
        });

    mock_medium
        .expect_update_scan()
        .with(
            mockall::predicate::eq(scan_request.priority),
            mockall::predicate::eq(scan_request.mediums),
            mockall::predicate::eq(scan_request.fixed_identity_hashes.clone()),
        )
        .returning(|_, _, _| Box::pin(async { Ok(()) }))
        .times(1);

    let (_, rx_service_ids) = watch::channel(HashSet::new());
    let _engine = DiscoveryEngineImpl::new(
        mock_sm,
        Arc::new(mock_codec),
        Arc::new(mock_medium),
        rx,
        rx_service_ids,
        Arc::new(RecentServiceIdsCache::default()),
    );

    // Trigger change
    tx.send(ScreenState::Unlocked).unwrap();

    // Verify SM was called
    assert!(timeout(Duration::from_secs(1), notif_rx.recv()).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_scan_event_triggers_sm() {
    init_strict_test_panic_hook();
    let mut mock_sm = create_mock_sm();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = create_mock_codec();

    mock_codec.expect_get_fixed_identity_hashes().returning(|_, _| vec![]);
    mock_sm.expect_on_fixed_identity_hash_changed().returning(|_| Ok(None));

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_codec
        .expect_subscribe_to_discovery_credentials_changes()
        .returning(pending_discovery_credentials_changes);

    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));

    let (scan_event_tx, scan_event_rx) = mpsc::channel(1);
    let rx_mutex = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium.expect_scan_event().returning(move || {
        let rx_clone = rx_mutex.clone();
        Box::pin(async move { rx_clone.lock().await.recv().await })
    });

    let (notif_tx, mut notif_rx) = mpsc::channel(1);
    mock_sm.expect_on_scan_event().returning(move |_| {
        let _ = notif_tx.try_send(());
    });

    let (_, rx_service_ids) = watch::channel(HashSet::new());
    let _engine = DiscoveryEngineImpl::new(
        mock_sm,
        Arc::new(mock_codec),
        Arc::new(mock_medium),
        rx,
        rx_service_ids,
        Arc::new(RecentServiceIdsCache::default()),
    );

    scan_event_tx.send(ScanEvent::Lost { id: ScanId(1) }).await.unwrap();

    assert!(timeout(Duration::from_secs(1), notif_rx.recv()).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_credential_change_triggers_sm() {
    init_strict_test_panic_hook();
    let mut mock_sm = create_mock_sm();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = create_mock_codec();

    mock_codec.expect_get_fixed_identity_hashes().returning(|_, _| vec![]);
    mock_sm.expect_on_fixed_identity_hash_changed().returning(|_| Ok(None));

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));

    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    let (cred_tx, cred_rx) = tokio::sync::oneshot::channel::<()>();
    let (tx, _) = watch::channel(());
    let tx_holder = Arc::new(std::sync::Mutex::new(tx));
    let tx_holder_clone = tx_holder.clone();
    tokio::spawn(async move {
        let _ = cred_rx.await;
        let _ = tx_holder_clone.lock().unwrap().send(());
    });
    mock_codec.expect_subscribe_to_discovery_credentials_changes().returning(move || {
        let rx_inner = tx_holder.lock().unwrap().subscribe();
        DiscoveryCredentialsChangesReceiver::new_for_test(rx_inner)
    });

    let (notif_tx, mut notif_rx) = mpsc::channel(1);
    mock_sm.expect_on_discovery_credential_changed().returning(move || {
        let _ = notif_tx.try_send(());
    });

    let (_, rx_service_ids) = watch::channel(HashSet::new());
    let _engine = DiscoveryEngineImpl::new(
        mock_sm,
        Arc::new(mock_codec),
        Arc::new(mock_medium),
        rx,
        rx_service_ids,
        Arc::new(RecentServiceIdsCache::default()),
    );

    tokio::time::sleep(Duration::from_millis(1)).await;

    // Trigger credential change
    cred_tx.send(()).unwrap();

    assert!(timeout(Duration::from_secs(1), notif_rx.recv()).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_enable_wakeup_scan() {
    init_strict_test_panic_hook();
    let mut mock_sm = create_mock_sm();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = create_mock_codec();

    mock_codec.expect_get_fixed_identity_hashes().returning(|_, _| vec![]);
    mock_sm.expect_on_fixed_identity_hash_changed().returning(|_| Ok(None));

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_codec
        .expect_subscribe_to_discovery_credentials_changes()
        .returning(pending_discovery_credentials_changes);

    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));

    let scan_request = ScanRequest {
        priority: MediumScanPriority::Passive,
        mediums: HashSet::from([ScanMedium::Ble]),
        fixed_identity_hashes: None,
    };
    let scan_request_clone = scan_request.clone();

    mock_sm
        .expect_enable_wakeup_scan()
        .returning(move || Ok(Some(scan_request_clone.clone())))
        .times(1);

    mock_medium
        .expect_update_scan()
        .with(
            mockall::predicate::eq(scan_request.priority),
            mockall::predicate::eq(scan_request.mediums),
            mockall::predicate::eq(scan_request.fixed_identity_hashes.clone()),
        )
        .returning(|_, _, _| Box::pin(async { Ok(()) }))
        .times(1);

    let (_, rx_service_ids) = watch::channel(HashSet::new());
    let engine = DiscoveryEngineImpl::new(
        mock_sm,
        Arc::new(mock_codec),
        Arc::new(mock_medium),
        rx,
        rx_service_ids,
        Arc::new(RecentServiceIdsCache::default()),
    );

    engine.enable_wakeup_scan().await;
}

#[tokio::test(start_paused = true)]
async fn test_disable_wakeup_scan() {
    init_strict_test_panic_hook();
    let mut mock_sm = create_mock_sm();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = create_mock_codec();

    mock_codec.expect_get_fixed_identity_hashes().returning(|_, _| vec![]);
    mock_sm.expect_on_fixed_identity_hash_changed().returning(|_| Ok(None));

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_codec
        .expect_subscribe_to_discovery_credentials_changes()
        .returning(pending_discovery_credentials_changes);

    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));

    let scan_request = ScanRequest {
        priority: MediumScanPriority::Passive,
        mediums: HashSet::from([ScanMedium::Ble]),
        fixed_identity_hashes: None,
    };
    let scan_request_clone = scan_request.clone();

    mock_sm
        .expect_disable_wakeup_scan()
        .returning(move || Ok(Some(scan_request_clone.clone())))
        .times(1);

    mock_medium
        .expect_update_scan()
        .with(
            mockall::predicate::eq(scan_request.priority),
            mockall::predicate::eq(scan_request.mediums),
            mockall::predicate::eq(scan_request.fixed_identity_hashes.clone()),
        )
        .returning(|_, _, _| Box::pin(async { Ok(()) }))
        .times(1);

    let (_, rx_service_ids) = watch::channel(HashSet::new());
    let engine = DiscoveryEngineImpl::new(
        mock_sm,
        Arc::new(mock_codec),
        Arc::new(mock_medium),
        rx,
        rx_service_ids,
        Arc::new(RecentServiceIdsCache::default()),
    );

    engine.disable_wakeup_scan().await;
}

#[tokio::test(start_paused = true)]
async fn test_fixed_identity_hash_change_task_service_ids_change() {
    init_strict_test_panic_hook();
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));
    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));
    mock_codec
        .expect_subscribe_to_discovery_credentials_changes()
        .returning(pending_discovery_credentials_changes);

    let (service_ids_tx, service_ids_rx) = watch::channel(HashSet::new());

    let service_id = ServiceId::from_u128(12345);
    let mock_hash = identity_codec::api::FixedIdentityHash([1, 2, 3]);

    // Initial run expectations (due to interval.tick() firing immediately)
    mock_codec
        .expect_get_fixed_identity_hashes()
        .with(mockall::predicate::eq(vec![]), mockall::predicate::always())
        .returning(|_, _| vec![])
        .times(1);
    let (first_run_tx, first_run_rx) = tokio::sync::oneshot::channel::<()>();
    let mut first_run_tx_holder = Some(first_run_tx);
    mock_sm
        .expect_on_fixed_identity_hash_changed()
        .with(mockall::predicate::eq(vec![]))
        .returning(move |_| {
            if let Some(tx) = first_run_tx_holder.take() {
                let _ = tx.send(());
            }
            Ok(None)
        })
        .times(1);

    // Second run expectations (when we send new service IDs)
    let (notif_tx, mut notif_rx) = mpsc::channel(1);

    mock_codec
        .expect_get_fixed_identity_hashes()
        .with(mockall::predicate::eq(vec![service_id]), mockall::predicate::always())
        .returning(move |_, _| vec![mock_hash])
        .times(1);

    let scan_request = ScanRequest {
        priority: MediumScanPriority::Passive,
        mediums: HashSet::from([ScanMedium::Ble]),
        fixed_identity_hashes: Some(vec![mock_hash]),
    };
    let scan_request_clone = scan_request.clone();

    mock_sm
        .expect_on_fixed_identity_hash_changed()
        .with(mockall::predicate::eq(vec![mock_hash]))
        .returning(move |_| Ok(Some(scan_request_clone.clone())))
        .times(1);

    mock_medium
        .expect_update_scan()
        .with(
            mockall::predicate::eq(scan_request.priority),
            mockall::predicate::eq(scan_request.mediums),
            mockall::predicate::eq(scan_request.fixed_identity_hashes.clone()),
        )
        .returning(move |_, _, _| {
            let _ = notif_tx.try_send(());
            Box::pin(async { Ok(()) })
        })
        .times(1);

    let _engine = DiscoveryEngineImpl::new(
        mock_sm,
        Arc::new(mock_codec),
        Arc::new(mock_medium),
        rx,
        service_ids_rx,
        Arc::new(RecentServiceIdsCache::default()),
    );

    first_run_rx.await.unwrap();
    // Trigger change
    service_ids_tx.send(HashSet::from([service_id])).unwrap();

    // Verify update_scan was called
    assert!(timeout(Duration::from_secs(1), notif_rx.recv()).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_fixed_identity_hash_change_task_truncation() {
    init_strict_test_panic_hook();
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    let mut mock_cache = MockServiceIdCache::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));
    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));
    mock_codec
        .expect_subscribe_to_discovery_credentials_changes()
        .returning(pending_discovery_credentials_changes);

    let (service_ids_tx, service_ids_rx) = watch::channel(HashSet::new());

    // Initial run expectations
    let sid1 = ServiceId::from_u128(100);
    let sid2 = ServiceId::from_u128(200);
    let input_set = HashSet::from([sid1, sid2]);

    mock_cache.expect_sort_by_recency().returning(move |set| {
        if set.is_empty() {
            vec![]
        } else {
            vec![sid2, sid1]
        }
    });

    mock_codec
        .expect_get_fixed_identity_hashes()
        .with(mockall::predicate::eq(vec![]), mockall::predicate::always())
        .returning(|_, _| vec![])
        .times(1);
    let (first_run_tx, first_run_rx) = tokio::sync::oneshot::channel::<()>();
    let mut first_run_tx_holder = Some(first_run_tx);
    mock_sm
        .expect_on_fixed_identity_hash_changed()
        .with(mockall::predicate::eq(vec![]))
        .returning(move |_| {
            if let Some(tx) = first_run_tx_holder.take() {
                let _ = tx.send(());
            }
            Ok(None)
        })
        .times(1);

    // Create more than MAX_FIXED_IDENTITY_HASHES mock hashes
    let num_hashes = MAX_FIXED_IDENTITY_HASHES + 6;
    let mut many_hashes = Vec::new();
    for i in 0..num_hashes {
        many_hashes.push(identity_codec::api::FixedIdentityHash([i as u8; 3]));
    }
    let many_hashes_clone = many_hashes.clone();

    // Expect get_fixed_identity_hashes to receive sorted order [sid2, sid1]
    mock_codec
        .expect_get_fixed_identity_hashes()
        .with(mockall::predicate::eq(vec![sid2, sid1]), mockall::predicate::always())
        .returning(move |_, _| many_hashes_clone.clone())
        .times(1);

    // Expect on_fixed_identity_hash_changed to receive only MAX_FIXED_IDENTITY_HASHES hashes
    let expected_hashes: Vec<_> = many_hashes.into_iter().take(MAX_FIXED_IDENTITY_HASHES).collect();
    let (notif_tx, mut notif_rx) = mpsc::channel(1);

    mock_sm
        .expect_on_fixed_identity_hash_changed()
        .with(mockall::predicate::eq(expected_hashes))
        .returning(move |_| {
            let _ = notif_tx.try_send(());
            Ok(None)
        })
        .times(1);

    let _engine = DiscoveryEngineImpl::new(
        mock_sm,
        Arc::new(mock_codec),
        Arc::new(mock_medium),
        rx,
        service_ids_rx,
        Arc::new(mock_cache),
    );

    first_run_rx.await.unwrap();
    service_ids_tx.send(input_set).unwrap();

    // Verify on_fixed_identity_hash_changed was called
    assert!(timeout(Duration::from_secs(1), notif_rx.recv()).await.is_ok());
}

#[test]
fn test_get_closest_time_slots() {
    use crate::discovery::engine::get_closest_time_slots;

    // Slot 0 (0..900s)
    // First half (100s < 450s): assigns adjacent slot 1 because slot 0 has no predecessor
    assert_eq!(get_closest_time_slots(100), vec![0, 1]);
    // Second half (700s >= 450s): assigns adjacent slot 1
    assert_eq!(get_closest_time_slots(700), vec![0, 1]);

    // Slot 10 (9000..9900s)
    // First half (9100s < 9450s): assigns adjacent slot 9
    assert_eq!(get_closest_time_slots(9100), vec![9, 10]);
    // Second half (9700s >= 9450s): assigns adjacent slot 11
    assert_eq!(get_closest_time_slots(9700), vec![10, 11]);
}

#[tokio::test(start_paused = true)]
async fn test_detect_session_id() {
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    let mut mock_codec = create_mock_codec();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_cache = MockServiceIdCache::new();
    let (_tx, rx) = watch::channel(ScreenState::Unlocked);
    let (_service_ids_tx, service_ids_rx) = watch::channel(HashSet::new());

    mock_cache.expect_sort_by_recency().returning(|set| set.iter().cloned().collect());
    mock_codec
        .expect_subscribe_to_discovery_credentials_changes()
        .returning(pending_discovery_credentials_changes);
    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    let (broadcast_tx, _broadcast_rx) = tokio::sync::broadcast::channel(16);
    let broadcast_tx_clone = broadcast_tx.clone();
    mock_sm
        .expect_subscribe_to_migration_session_id()
        .returning(move || broadcast_tx_clone.subscribe());
    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));
    mock_sm.expect_on_fixed_identity_hash_changed().returning(|_| Ok(None));

    let engine = DiscoveryEngineImpl::new(
        mock_sm,
        Arc::new(mock_codec),
        Arc::new(mock_medium),
        rx,
        service_ids_rx,
        Arc::new(mock_cache),
    );

    let session_id = [1u8, 2, 3, 4, 5, 6, 7];
    use ble::api::BleResult as BleApiResult;
    let ble_id = BleApiResult::get_default().identifier;
    let conn_info = crate::medium::ScannedConnectionInfo::Ble { identifier: ble_id };

    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let _ = broadcast_tx.send((session_id, Some(conn_info)));
    });

    let res = engine.detect_session_id(session_id, Duration::from_secs(1)).await.unwrap();
    assert_eq!(res, Some(ble_id));
}

#[tokio::test(start_paused = true)]
async fn test_detect_session_id_channel_lagged() {
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    let mut mock_codec = create_mock_codec();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_cache = MockServiceIdCache::new();
    let (_tx, rx) = watch::channel(ScreenState::Unlocked);
    let (_service_ids_tx, service_ids_rx) = watch::channel(HashSet::new());

    mock_cache.expect_sort_by_recency().returning(|set| set.iter().cloned().collect());
    mock_codec
        .expect_subscribe_to_discovery_credentials_changes()
        .returning(pending_discovery_credentials_changes);
    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    let (broadcast_tx, _broadcast_rx) = tokio::sync::broadcast::channel(16);
    let broadcast_tx_clone = broadcast_tx.clone();
    mock_sm
        .expect_subscribe_to_migration_session_id()
        .returning(move || broadcast_tx_clone.subscribe());
    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));
    mock_sm.expect_on_fixed_identity_hash_changed().returning(|_| Ok(None));

    let engine = DiscoveryEngineImpl::new(
        mock_sm,
        Arc::new(mock_codec),
        Arc::new(mock_medium),
        rx,
        service_ids_rx,
        Arc::new(mock_cache),
    );

    let session_id = [1u8, 2, 3, 4, 5, 6, 7];
    let dummy_id = [9u8; 7];
    use ble::api::BleResult as BleApiResult;
    let ble_id = BleApiResult::get_default().identifier;
    let conn_info = crate::medium::ScannedConnectionInfo::Ble { identifier: ble_id };

    // Spawn task that overflows the channel (capacity 16) with 20 dummy messages before target
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        for _ in 0..20 {
            let _ = broadcast_tx.send((dummy_id, None));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _ = broadcast_tx.send((session_id, Some(conn_info)));
    });

    let res = engine.detect_session_id(session_id, Duration::from_secs(1)).await.unwrap();
    assert_eq!(res, Some(ble_id));
}
