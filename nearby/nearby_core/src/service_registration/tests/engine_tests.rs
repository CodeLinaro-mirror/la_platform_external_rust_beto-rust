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
//

use crate::api::VisibilityScope;
use crate::medium::MockMediumManager;
use crate::service_registration::engine::{
    BroadcastEngineV2Impl, EngineActionV2, MockBroadcastEngineStateManager,
};
use crate::service_registration::wakeup_scan::WakeupScanState;
use crate::service_registration::{BroadcastEngine, ServiceInfo};
use crate::system_state::{MockSystemStateProvider, ScreenState};
use identity_codec::api::MockCodec;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::time::{timeout, Duration};

#[tokio::test(start_paused = true)]
async fn test_set_requests() {
    let mut mock_sm = MockBroadcastEngineStateManager::new();
    let mock_medium = MockMediumManager::new();
    let mut mock_system_state = MockSystemStateProvider::new();
    let mut mock_codec = MockCodec::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_system_state.expect_observe_screen_state().return_const(rx);
    mock_codec
        .expect_broadcast_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

    // Expect initial screen state call from spawn_screen_state_subscriber
    mock_sm
        .expect_on_screen_state_changed()
        .with(mockall::predicate::eq(ScreenState::Off))
        .returning(|_| Ok(None));

    let requests: HashMap<VisibilityScope, Vec<ServiceInfo>> = HashMap::new();
    let requests_clone = requests.clone();
    mock_sm
        .expect_update_broadcast_requests()
        .with(mockall::predicate::eq(requests_clone), mockall::predicate::eq(HashMap::new()))
        .returning(|_, _| Ok(None))
        .times(1);

    let engine = BroadcastEngineV2Impl::new(
        mock_sm,
        Arc::new(mock_medium),
        Arc::new(mock_system_state),
        Arc::new(mock_codec),
    );

    assert!(engine.set_requests(requests, HashMap::new()).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_on_wake_up_state_changed() {
    let mut mock_sm = MockBroadcastEngineStateManager::new();
    let mock_medium = MockMediumManager::new();
    let mut mock_system_state = MockSystemStateProvider::new();
    let mut mock_codec = MockCodec::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_system_state.expect_observe_screen_state().return_const(rx);
    mock_codec
        .expect_broadcast_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));

    let state = WakeupScanState::default();
    let state_clone = state.clone();
    mock_sm
        .expect_on_wake_up_state_changed()
        .with(mockall::predicate::eq(state_clone))
        .returning(|_| Ok(None))
        .times(1);

    let engine = BroadcastEngineV2Impl::new(
        mock_sm,
        Arc::new(mock_medium),
        Arc::new(mock_system_state),
        Arc::new(mock_codec),
    );

    engine.on_wake_up_state_changed(state).await;
}

#[tokio::test(start_paused = true)]
async fn test_screen_state_change_triggers_sm() {
    let mut mock_sm = MockBroadcastEngineStateManager::new();
    let mock_medium = MockMediumManager::new();
    let mut mock_system_state = MockSystemStateProvider::new();
    let mut mock_codec = MockCodec::new();

    let (tx, rx) = watch::channel(ScreenState::Off);
    mock_system_state.expect_observe_screen_state().return_const(rx);
    mock_codec
        .expect_broadcast_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

    // Initial call
    mock_sm
        .expect_on_screen_state_changed()
        .with(mockall::predicate::eq(ScreenState::Off))
        .returning(|_| Ok(None));

    // Wait for the second call
    let (notif_tx, mut notif_rx) = mpsc::channel(1);
    mock_sm
        .expect_on_screen_state_changed()
        .with(mockall::predicate::eq(ScreenState::Unlocked))
        .returning(move |_| {
            let _ = notif_tx.try_send(());
            Ok(None)
        });

    use tokio::sync::mpsc;
    let _engine = BroadcastEngineV2Impl::new(
        mock_sm,
        Arc::new(mock_medium),
        Arc::new(mock_system_state),
        Arc::new(mock_codec),
    );

    // Trigger change
    tx.send(ScreenState::Unlocked).unwrap();

    // Verify SM was called
    assert!(timeout(Duration::from_secs(1), notif_rx.recv()).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_broadcast_migration_session_id() {
    let mut mock_sm = MockBroadcastEngineStateManager::new();
    let mock_medium = MockMediumManager::new();
    let mut mock_system_state = MockSystemStateProvider::new();
    let mut mock_codec = MockCodec::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_system_state.expect_observe_screen_state().return_const(rx);
    mock_codec
        .expect_broadcast_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));

    let session_id = [1, 2, 3, 4, 5, 6, 7];
    mock_sm
        .expect_broadcast_migration_session_id()
        .with(mockall::predicate::eq(session_id))
        .returning(|_| Ok((None, None)))
        .times(1);

    mock_sm
        .expect_stop_migration_session_id_broadcast()
        .with(mockall::predicate::eq(session_id))
        .returning(|_| Ok(None))
        .times(1);

    let engine = BroadcastEngineV2Impl::new(
        mock_sm,
        Arc::new(mock_medium),
        Arc::new(mock_system_state),
        Arc::new(mock_codec),
    );

    assert!(engine
        .broadcast_migration_session_id(session_id, Duration::from_secs(5))
        .await
        .is_ok());

    tokio::time::sleep(Duration::from_secs(6)).await;
}

#[tokio::test(start_paused = true)]
async fn test_broadcast_multiple_migration_session_ids() {
    let mut mock_sm = MockBroadcastEngineStateManager::new();
    let mock_medium = MockMediumManager::new();
    let mut mock_system_state = MockSystemStateProvider::new();
    let mut mock_codec = MockCodec::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_system_state.expect_observe_screen_state().return_const(rx);
    mock_codec
        .expect_broadcast_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));

    let session_id_1 = [1, 2, 3, 4, 5, 6, 7];
    let session_id_2 = [7, 6, 5, 4, 3, 2, 1];

    mock_sm
        .expect_broadcast_migration_session_id()
        .with(mockall::predicate::eq(session_id_1))
        .returning(|_| Ok((None, None)))
        .times(1);

    mock_sm
        .expect_broadcast_migration_session_id()
        .with(mockall::predicate::eq(session_id_2))
        .returning(|_| Ok((None, None)))
        .times(1);

    mock_sm
        .expect_stop_migration_session_id_broadcast()
        .with(mockall::predicate::eq(session_id_1))
        .returning(|_| Ok(None))
        .times(1);

    mock_sm
        .expect_stop_migration_session_id_broadcast()
        .with(mockall::predicate::eq(session_id_2))
        .returning(|_| Ok(None))
        .times(1);

    let engine = BroadcastEngineV2Impl::new(
        mock_sm,
        Arc::new(mock_medium),
        Arc::new(mock_system_state),
        Arc::new(mock_codec),
    );

    assert!(engine
        .broadcast_migration_session_id(session_id_1, Duration::from_secs(5))
        .await
        .is_ok());

    assert!(engine
        .broadcast_migration_session_id(session_id_2, Duration::from_secs(10))
        .await
        .is_ok());

    // Advance past session_id_1 timeout (5s) but before session_id_2 timeout (10s)
    tokio::time::sleep(Duration::from_secs(6)).await;

    // Advance past session_id_2 timeout
    tokio::time::sleep(Duration::from_secs(5)).await;
}
