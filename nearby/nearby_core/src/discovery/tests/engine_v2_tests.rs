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

use crate::broadcast::wakeup_scan::{WakeupScan, WakeupScanState};
use crate::discovery::engine::ScanRequest;
use crate::discovery::engine_v2::{DiscoveryEngineV2Impl, MockDiscoveryEngineStateManager};
use crate::discovery::{
    DeviceUniqueId, DiscoveredDeviceInfoV2, DiscoveryEnginePriorityV2, DiscoveryEngineV2,
};
use crate::medium::{
    ContentTypeHint, MediumScanPriority, MockMediumManager, ScanEvent, ScanId, ScanMedium,
    ScanResult,
};
use crate::system_state::ScreenState;
use identity_codec::api_v2::MockCodecV2;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};
use tokio::time::{timeout, Duration};

#[tokio::test(start_paused = true)]
async fn test_set_priority() {
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = MockCodecV2::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    // Expect initial screen state call from spawn_screen_state_subscriber
    mock_sm
        .expect_on_screen_state_changed()
        .with(mockall::predicate::eq(ScreenState::Off))
        .returning(|_| Ok(None));

    let scan_request = ScanRequest {
        priority: MediumScanPriority::Passive,
        mediums: HashSet::from([ScanMedium::Ble]),
    };
    let scan_request_clone = scan_request.clone();

    mock_sm
        .expect_set_priority()
        .with(mockall::predicate::eq(DiscoveryEnginePriorityV2::Passive))
        .returning(move |_| Ok(Some(scan_request_clone.clone())))
        .times(1);

    mock_medium
        .expect_update_scan()
        .with(
            mockall::predicate::eq(scan_request.priority),
            mockall::predicate::eq(scan_request.mediums),
        )
        .returning(|_, _| Box::pin(async { Ok(()) }))
        .times(1);

    let engine =
        DiscoveryEngineV2Impl::new(mock_sm, Arc::new(mock_codec), Arc::new(mock_medium), rx);

    assert!(engine.set_priority(DiscoveryEnginePriorityV2::Passive).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_screen_state_change_triggers_sm() {
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = MockCodecV2::new();

    let (tx, rx) = watch::channel(ScreenState::Off);
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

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
        )
        .returning(|_, _| Box::pin(async { Ok(()) }))
        .times(1);

    let _engine =
        DiscoveryEngineV2Impl::new(mock_sm, Arc::new(mock_codec), Arc::new(mock_medium), rx);

    // Trigger change
    tx.send(ScreenState::Unlocked).unwrap();

    // Verify SM was called
    assert!(timeout(Duration::from_secs(1), notif_rx.recv()).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_scan_event_triggers_sm() {
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = MockCodecV2::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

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

    let _engine =
        DiscoveryEngineV2Impl::new(mock_sm, Arc::new(mock_codec), Arc::new(mock_medium), rx);

    scan_event_tx.send(ScanEvent::Lost { id: ScanId(1) }).await.unwrap();

    assert!(timeout(Duration::from_secs(1), notif_rx.recv()).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_credential_change_triggers_sm() {
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = MockCodecV2::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));

    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    let (cred_tx, cred_rx) = tokio::sync::oneshot::channel::<()>();
    let mut cred_rx = Some(cred_rx);
    mock_codec.expect_discovery_credentials_changed().returning(move || {
        if let Some(rx) = cred_rx.take() {
            Box::pin(async move {
                let _ = rx.await;
                Ok(())
            })
        } else {
            Box::pin(std::future::pending())
        }
    });

    let (notif_tx, mut notif_rx) = mpsc::channel(1);
    mock_sm.expect_on_discovery_credential_changed().returning(move || {
        let _ = notif_tx.try_send(());
    });

    let _engine =
        DiscoveryEngineV2Impl::new(mock_sm, Arc::new(mock_codec), Arc::new(mock_medium), rx);

    // Trigger credential change
    cred_tx.send(()).unwrap();

    assert!(timeout(Duration::from_secs(1), notif_rx.recv()).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_enable_wakeup_scan() {
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = MockCodecV2::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));

    let scan_request = ScanRequest {
        priority: MediumScanPriority::Passive,
        mediums: HashSet::from([ScanMedium::Ble]),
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
        )
        .returning(|_, _| Box::pin(async { Ok(()) }))
        .times(1);

    let engine =
        DiscoveryEngineV2Impl::new(mock_sm, Arc::new(mock_codec), Arc::new(mock_medium), rx);

    engine.enable_wakeup_scan().await;
}

#[tokio::test(start_paused = true)]
async fn test_disable_wakeup_scan() {
    let mut mock_sm = MockDiscoveryEngineStateManager::new();
    let mut mock_medium = MockMediumManager::new();
    let mut mock_codec = MockCodecV2::new();

    let (_tx, rx) = watch::channel(ScreenState::Off);
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

    mock_medium.expect_scan_event().returning(|| Box::pin(std::future::pending()));

    mock_sm.expect_on_screen_state_changed().returning(|_| Ok(None));

    let scan_request = ScanRequest {
        priority: MediumScanPriority::Passive,
        mediums: HashSet::from([ScanMedium::Ble]),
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
        )
        .returning(|_, _| Box::pin(async { Ok(()) }))
        .times(1);

    let engine =
        DiscoveryEngineV2Impl::new(mock_sm, Arc::new(mock_codec), Arc::new(mock_medium), rx);

    engine.disable_wakeup_scan().await;
}
