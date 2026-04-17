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

use crate::broadcast::fast_init_scan::{FastInitScan, FastInitScanState};
use crate::discovery::engine::DiscoveryEngineImpl;
use crate::discovery::{DeviceUniqueId, DiscoveryEngine, DiscoveryEnginePriority};
use crate::medium::{
    ConnectionInfo, ContentTypeHint, MediumScanPriority, MockMediumManager, Rssi, ScanEvent,
    ScanId, ScanMedium, ScanResult, ScannedConnectionInfo,
};
use crate::system_state::ScreenState;
use crate::ServiceId;
use common::data_elements::DiscoveryType;
use common::data_elements::{CoreDataElement, DeviceCapability};
use identity_codec::{
    api::MockCodec,
    types::{DecodedDeviceInfo, DecodedResult},
};
use identity_common::definitions::{FormFactor, VisibilityScope};
use identity_common::definitions::{ProviderName, VisibilityLevel};
use identity_manager::types::{IdentityHandle, StableDeviceId};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;
use std::vec;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{mpsc, watch, Notify};
fn init_logging() {
    let _ = env_logger::builder().is_test(true).try_init();
}

struct TestHarness {
    engine: DiscoveryEngineImpl,
    scan_event_tx: mpsc::Sender<ScanEvent>,
    device_id: DeviceUniqueId,
    _screen_state_tx: watch::Sender<ScreenState>,
}

fn setup_engine_with_mocks(supported_mediums: Vec<ScanMedium>) -> TestHarness {
    init_logging();
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    let (screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);
    let (scan_event_tx, scan_event_rx) = mpsc::channel(1);
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new(12345u128.to_be_bytes()));
    let cloned_device_id = device_id.clone();

    mock_medium_manager.expect_update_scan().returning(|_, _| Box::pin(async { Ok(()) }));
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });
    mock_medium_manager.expect_supported_discovery_mediums().return_const(supported_mediums);
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));
    mock_codec.expect_decode_with_visibility().returning(move |_, _| {
        Ok(DecodedResult::V1 {
            device_unique_id: cloned_device_id.clone(),
            decoded_info_list: vec![DecodedDeviceInfo {
                device_name: "test_device".to_string(),
                is_name_truncated: false,
                device_image_url: None,
                form_factor: FormFactor::Phone,
                visibility_scope: VisibilityScope::SelfScope { provider: None },
                identity_handle: None,
                data_elements: vec![CoreDataElement::ServiceIds(vec![ServiceId::from(8)])],
            }],
            invalid_sections_count: 0,
        })
    });

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );

    TestHarness { engine, scan_event_tx, device_id, _screen_state_tx: screen_state_tx }
}

#[tokio::test]
async fn test_fast_init_scan() {
    // Arrange
    init_logging();
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    let (_screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);
    let (scan_event_tx, scan_event_rx) = mpsc::channel(1);

    // Expect a scan request when fast init scan is enabled.
    mock_medium_manager
        .expect_update_scan()
        .withf(|_, mediums| !mediums.is_empty())
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    // Expect scans to be turned off when fast init scan is disabled.
    mock_medium_manager
        .expect_update_scan()
        .withf(|_, mediums| mediums.is_empty())
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    mock_medium_manager.expect_supported_discovery_mediums().return_const(vec![ScanMedium::Ble]);
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));
    mock_codec.expect_decode_with_visibility().returning(|_, _| {
        Ok(DecodedResult::Control {
            data_elements: vec![
                CoreDataElement::ServiceIds(vec![ServiceId::from(8)]),
                CoreDataElement::Requirements(
                    vec![DeviceCapability::Speaker].into_iter().collect(),
                ),
                CoreDataElement::DiscoveryType(DiscoveryType::Ambient),
            ],
        })
    });

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );
    let mut state_rx = engine.fast_init_scan_state();
    assert_eq!(*state_rx.borrow_and_update(), FastInitScanState::None);

    // Act & Assert
    // Enable fast init scan.
    engine.enable_fast_init_scan().await;

    // Send a scan event.
    scan_event_tx
        .send(ScanEvent::Discovered {
            id: ScanId(1),
            result: ScanResult {
                advertising_content: Arc::new(vec![]),
                content_type_hint: ContentTypeHint::Up,
                scanned_connection_info: None,
                medium: ScanMedium::Ble,
            },
        })
        .await
        .unwrap();

    state_rx.changed().await.unwrap();
    let expected_services = HashMap::from([(
        ServiceId::from(8),
        (vec![DeviceCapability::Speaker].into_iter().collect(), None),
    )]);
    assert_eq!(
        *state_rx.borrow(),
        FastInitScanState::Detected {
            discovery_type: DiscoveryType::Ambient,
            active_services: expected_services
        }
    );

    // Disable fast init scan.
    engine.disable_fast_init_scan().await;
    state_rx.changed().await.unwrap();
    assert_eq!(*state_rx.borrow(), FastInitScanState::None);
}

#[tokio::test]
async fn test_discover_device() {
    // Arrange
    let harness =
        setup_engine_with_mocks(vec![ScanMedium::Ble, ScanMedium::Mdns, ScanMedium::WifiAware]);
    let engine = harness.engine;
    let scan_event_tx = harness.scan_event_tx;
    let device_id = harness.device_id;
    tokio::task::yield_now().await;

    let mut discovered_devices_rx = engine.discovered_device_info_list();
    // The initial state is empty.
    assert!(discovered_devices_rx.borrow_and_update().is_empty());

    // Act
    let expected_ip_addr = IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4));
    let expected_port = 1234;
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();
    let scanned_connection_info =
        ScannedConnectionInfo::MdnsUdp { ip_addr: expected_ip_addr, port: expected_port };
    scan_event_tx
        .send(ScanEvent::Discovered {
            id: ScanId(1),
            result: ScanResult {
                advertising_content: Arc::new(vec![]),
                content_type_hint: ContentTypeHint::Up,
                scanned_connection_info: Some(scanned_connection_info),
                medium: ScanMedium::Mdns,
            },
        })
        .await
        .unwrap();

    // Wait for the device to be discovered.
    discovered_devices_rx.changed().await.unwrap();

    // Assert
    let discovered_devices = discovered_devices_rx.borrow();
    assert!(discovered_devices.contains_key(&device_id));
    let discovered_info = discovered_devices.get(&device_id).unwrap();
    assert_eq!(discovered_info.connection_info_list.len(), 1);
    assert!(matches!(
        discovered_info.connection_info_list.first().unwrap(),
        ConnectionInfo::Udp { ip_addr, port } if ip_addr == &expected_ip_addr && port == &expected_port
    ));
}

#[tokio::test]
async fn test_rssi_update() {
    // Arrange
    let harness = setup_engine_with_mocks(vec![ScanMedium::Ble]);
    let engine = harness.engine;
    let scan_event_tx = harness.scan_event_tx;
    let device_id = harness.device_id;
    tokio::task::yield_now().await;

    let mut discovered_devices_rx = engine.discovered_device_info_list();
    assert!(discovered_devices_rx.borrow_and_update().is_empty());

    // Act
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();
    scan_event_tx
        .send(ScanEvent::Discovered {
            id: ScanId(1),
            result: ScanResult {
                advertising_content: Arc::new(vec![]),
                content_type_hint: ContentTypeHint::Up,
                scanned_connection_info: None,
                medium: ScanMedium::Ble,
            },
        })
        .await
        .unwrap();
    discovered_devices_rx.changed().await.unwrap();
    let mut rssi_rx = engine.rssi_for_device(&device_id).unwrap();

    scan_event_tx.send(ScanEvent::Rssi { id: ScanId(1), rssi: Rssi::Ble(-50) }).await.unwrap();

    // Assert
    let received_rssi = rssi_rx.recv().await.unwrap();
    assert!(matches!(received_rssi, Rssi::Ble(-50)));
}

#[tokio::test(start_paused = true)]
async fn test_priority_with_screen_off() {
    init_logging();
    // Arrange
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));
    let (screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);

    // Expect a scan request when priority is set with screen on.
    let (_scan_event_tx, scan_event_rx) = mpsc::channel(1);
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });
    mock_medium_manager
        .expect_update_scan()
        .withf(|_, mediums| !mediums.is_empty())
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    // Expect scans to be turned off when screen goes off.
    mock_medium_manager
        .expect_update_scan()
        .withf(|_, mediums| mediums.is_empty())
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    mock_medium_manager.expect_supported_discovery_mediums().return_const(vec![ScanMedium::Ble]);

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );

    // Act & Assert
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();

    tokio::time::sleep(Duration::from_millis(100)).await;

    // Turn screen off.
    screen_state_tx.send(ScreenState::Off).unwrap();

    // Yield to allow the engine to process the screen state change.
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test(start_paused = true)]
async fn test_set_priority_idempotent() {
    // Arrange
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));
    let (_screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);
    let (_scan_event_tx, scan_event_rx) = mpsc::channel(1);
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });
    mock_medium_manager.expect_update_scan().times(1).returning(|_, _| Box::pin(async { Ok(()) }));
    mock_medium_manager.expect_supported_discovery_mediums().return_const(vec![ScanMedium::Ble]);

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );

    // Act & Assert
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    // Set the same priority again.
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn test_set_priority_active() {
    init_logging();
    // Arrange
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));
    let (_screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);
    let supported_mediums = [ScanMedium::Ble, ScanMedium::Mdns, ScanMedium::WifiAware];
    let (_scan_event_tx, scan_event_rx) = mpsc::channel(1);
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });
    mock_medium_manager
        .expect_update_scan()
        .withf(move |priority, mediums| {
            mediums.len() == supported_mediums.len() && *priority == MediumScanPriority::Active
        })
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    mock_medium_manager.expect_supported_discovery_mediums().return_const(vec![
        ScanMedium::Ble,
        ScanMedium::Mdns,
        ScanMedium::WifiAware,
    ]);

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );

    // Act & Assert
    engine.set_priority(DiscoveryEnginePriority::Active).await.unwrap();

    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test(start_paused = true)]
async fn test_set_priority_ambient() {
    // Arrange
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));
    let (_screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);
    let (_scan_event_tx, scan_event_rx) = mpsc::channel(1);
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });
    mock_medium_manager
        .expect_update_scan()
        .withf(|priority, _| *priority == MediumScanPriority::Active)
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    mock_medium_manager
        .expect_supported_discovery_mediums()
        .return_const(vec![ScanMedium::Ble, ScanMedium::Mdns]);

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );

    // Act & Assert
    engine.set_priority(DiscoveryEnginePriority::Ambient).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test(start_paused = true)]
async fn test_set_priority_passive() {
    // Arrange
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));
    let (_screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);
    let (_scan_event_tx, scan_event_rx) = mpsc::channel(1);
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });
    mock_medium_manager
        .expect_update_scan()
        .withf(|priority, _| *priority == MediumScanPriority::Passive)
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    mock_medium_manager
        .expect_supported_discovery_mediums()
        .return_const(vec![ScanMedium::Ble, ScanMedium::Mdns]);

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );

    // Act & Assert
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test(start_paused = true)]
async fn test_set_priority_off() {
    // Arrange
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));
    let (_screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);
    let (_scan_event_tx, scan_event_rx) = mpsc::channel(1);
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });

    // Initially, expect a passive scan when priority is set.
    mock_medium_manager
        .expect_update_scan()
        .withf(|_, mediums| !mediums.is_empty())
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    // Then, expect scanning to be turned off.
    mock_medium_manager
        .expect_update_scan()
        .withf(|_, mediums| mediums.is_empty())
        .times(1)
        .returning(|_, _| Box::pin(async { Ok(()) }));
    mock_medium_manager.expect_supported_discovery_mediums().return_const(vec![ScanMedium::Ble]);

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );

    // Act & Assert
    // Set a priority to start scanning.
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Set priority to Off to stop scanning.
    engine.set_priority(DiscoveryEnginePriority::Off).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test]
async fn test_lost_device() {
    // Arrange
    let harness = setup_engine_with_mocks(vec![ScanMedium::Ble]);
    let engine = harness.engine;
    let scan_event_tx = harness.scan_event_tx;
    let device_id = harness.device_id;
    tokio::task::yield_now().await;

    let mut discovered_devices_rx = engine.discovered_device_info_list();
    assert!(discovered_devices_rx.borrow_and_update().is_empty());
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();
    scan_event_tx
        .send(ScanEvent::Discovered {
            id: ScanId(1),
            result: ScanResult {
                advertising_content: Arc::new(vec![]),
                content_type_hint: ContentTypeHint::Up,
                scanned_connection_info: None,
                medium: ScanMedium::Ble,
            },
        })
        .await
        .unwrap();
    discovered_devices_rx.changed().await.unwrap();
    assert!(discovered_devices_rx.borrow().contains_key(&device_id));

    // Act
    scan_event_tx.send(ScanEvent::Lost { id: ScanId(1) }).await.unwrap();

    // Wait for the device to be lost.
    discovered_devices_rx.changed().await.unwrap();

    // Assert
    assert!(!discovered_devices_rx.borrow().contains_key(&device_id));
}

#[tokio::test]
async fn test_credential_change_redecodes_cached_result() {
    // Arrange
    init_logging();
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    let (_screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new(12345u128.to_be_bytes()));
    let cloned_device_id = device_id.clone();

    mock_medium_manager.expect_supported_discovery_mediums().return_const(vec![ScanMedium::Ble]);
    let (scan_event_tx, scan_event_rx) = mpsc::channel(1);
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });
    mock_medium_manager.expect_update_scan().returning(|_, _| Box::pin(async { Ok(()) }));
    let notify = Arc::new(Notify::new());
    let notified = notify.clone();
    mock_codec.expect_discovery_credentials_changed().returning(move || {
        let notified = notified.clone();
        // Wrap the async block in Box::pin
        Box::pin(async move {
            notified.notified().await;
            Ok(())
        })
    });

    let mut seq = mockall::Sequence::new();
    mock_codec
        .expect_decode_with_visibility()
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_, _| Ok(DecodedResult::NotDecoded));
    mock_codec.expect_decode_with_visibility().times(1).in_sequence(&mut seq).returning(
        move |_, _| {
            Ok(DecodedResult::V1 {
                device_unique_id: cloned_device_id.clone(),
                decoded_info_list: vec![DecodedDeviceInfo {
                    device_name: "test_device".to_string(),
                    is_name_truncated: false,
                    device_image_url: None,
                    form_factor: FormFactor::Phone,
                    visibility_scope: VisibilityScope::SelfScope { provider: None },
                    identity_handle: None,
                    data_elements: vec![CoreDataElement::ServiceIds(vec![ServiceId::from(8)])],
                }],
                invalid_sections_count: 0,
            })
        },
    );

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );
    let mut discovered_devices_rx = engine.discovered_device_info_list();
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();

    // Act
    // 1. Send a scan event that results in NotDecoded.
    scan_event_tx
        .send(ScanEvent::Discovered {
            id: ScanId(1),
            result: ScanResult {
                advertising_content: Arc::new(vec![]),
                content_type_hint: ContentTypeHint::Up,
                scanned_connection_info: None,
                medium: ScanMedium::Ble,
            },
        })
        .await
        .unwrap();
    tokio::task::yield_now().await;
    assert!(discovered_devices_rx.borrow().is_empty());

    // 2. Trigger credential change, which should re-decode and succeed.
    notify.notify_one();
    discovered_devices_rx.changed().await.unwrap();

    // Assert
    let discovered_devices = discovered_devices_rx.borrow();
    assert!(discovered_devices.contains_key(&device_id));
}

#[tokio::test]
async fn test_credential_change_removes_stale_device() {
    // Arrange
    init_logging();
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    let (_screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);
    let (scan_event_tx, scan_event_rx) = mpsc::channel(1);
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new(12345u128.to_be_bytes()));
    let cloned_device_id = device_id.clone();
    let identity_handle =
        IdentityHandle::new(42, ProviderName::default(), VisibilityLevel::SelfScope);
    mock_medium_manager.expect_supported_discovery_mediums().return_const(vec![ScanMedium::Ble]);
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });
    mock_medium_manager.expect_update_scan().returning(|_, _| Box::pin(async { Ok(()) }));

    let notify = Arc::new(Notify::new());
    let notified = notify.clone();
    mock_codec.expect_discovery_credentials_changed().returning(move || {
        let notified = notified.clone();
        // Wrap the async block in Box::pin
        Box::pin(async move {
            notified.notified().await;
            Ok(())
        })
    });

    let identity_handle_clone = identity_handle.clone();
    mock_codec.expect_decode_with_visibility().returning(move |_, _| {
        Ok(DecodedResult::V1 {
            device_unique_id: cloned_device_id.clone(),
            decoded_info_list: vec![DecodedDeviceInfo {
                device_name: "test_device".to_string(),
                is_name_truncated: false,
                device_image_url: None,
                form_factor: FormFactor::Phone,
                visibility_scope: VisibilityScope::SelfScope { provider: None },
                identity_handle: Some(identity_handle_clone.clone()),
                data_elements: vec![CoreDataElement::ServiceIds(vec![ServiceId::from(8)])],
            }],
            invalid_sections_count: 0,
        })
    });

    mock_codec
        .expect_is_decoded_device_valid()
        .withf(move |t| t == &identity_handle)
        .times(1)
        .return_const(false);

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );
    let mut discovered_devices_rx = engine.discovered_device_info_list();
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();

    // Act
    // 1. Discover a device.
    scan_event_tx
        .send(ScanEvent::Discovered {
            id: ScanId(1),
            result: ScanResult {
                advertising_content: Arc::new(vec![]),
                content_type_hint: ContentTypeHint::Up,
                scanned_connection_info: None,
                medium: ScanMedium::Ble,
            },
        })
        .await
        .unwrap();
    discovered_devices_rx.changed().await.unwrap();
    assert!(discovered_devices_rx.borrow().contains_key(&device_id));

    // 2. Trigger credential change, which should invalidate the device.
    notify.notify_one();
    discovered_devices_rx.changed().await.unwrap();

    // Assert
    assert!(discovered_devices_rx.borrow().is_empty());
}

#[tokio::test]
async fn test_merge_advs_picks_untruncated_name() {
    init_logging();
    let mut mock_medium_manager = MockMediumManager::new();
    let mut mock_codec = MockCodec::new();
    let (_screen_state_tx, screen_state_rx) = watch::channel(ScreenState::Unlocked);
    let (scan_event_tx, scan_event_rx) = mpsc::channel(2);
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new(12345u128.to_be_bytes()));

    mock_medium_manager.expect_update_scan().returning(|_, _| Box::pin(async { Ok(()) }));
    let rx = Arc::new(AsyncMutex::new(scan_event_rx));
    mock_medium_manager.expect_scan_event().returning(move || {
        let rx = rx.clone();
        Box::pin(async move { rx.clone().lock().await.recv().await })
    });
    mock_medium_manager.expect_supported_discovery_mediums().return_const(vec![ScanMedium::Ble]);
    mock_codec
        .expect_discovery_credentials_changed()
        .returning(|| Box::pin(std::future::pending()));

    let cloned_device_id_1 = device_id.clone();
    let cloned_device_id_2 = device_id.clone();

    mock_codec.expect_decode_with_visibility().returning(move |content, _| {
        if content == b"truncated" {
            Ok(DecodedResult::V1 {
                device_unique_id: cloned_device_id_1.clone(),
                decoded_info_list: vec![DecodedDeviceInfo {
                    device_name: "test...".to_string(),
                    is_name_truncated: true,
                    device_image_url: None,
                    form_factor: FormFactor::Phone,
                    visibility_scope: VisibilityScope::Public,
                    identity_handle: None,
                    data_elements: vec![CoreDataElement::ServiceIds(vec![ServiceId::from(8)])],
                }],
                invalid_sections_count: 0,
            })
        } else {
            Ok(DecodedResult::V1 {
                device_unique_id: cloned_device_id_2.clone(),
                decoded_info_list: vec![DecodedDeviceInfo {
                    device_name: "test_device".to_string(),
                    is_name_truncated: false,
                    device_image_url: None,
                    form_factor: FormFactor::Phone,
                    visibility_scope: VisibilityScope::Public,
                    identity_handle: None,
                    data_elements: vec![CoreDataElement::ServiceIds(vec![ServiceId::from(8)])],
                }],
                invalid_sections_count: 0,
            })
        }
    });

    let engine = DiscoveryEngineImpl::new(
        Arc::new(mock_codec),
        Arc::new(mock_medium_manager),
        screen_state_rx,
    );

    let mut discovered_devices_rx = engine.discovered_device_info_list();
    engine.set_priority(DiscoveryEnginePriority::Passive).await.unwrap();

    // 1. Send truncated name advertisement.
    scan_event_tx
        .send(ScanEvent::Discovered {
            id: ScanId(1),
            result: ScanResult {
                advertising_content: Arc::new(b"truncated".to_vec()),
                content_type_hint: ContentTypeHint::Up,
                scanned_connection_info: None,
                medium: ScanMedium::Ble,
            },
        })
        .await
        .unwrap();

    discovered_devices_rx.changed().await.unwrap();
    assert_eq!(
        discovered_devices_rx
            .borrow()
            .get(&device_id)
            .unwrap()
            .device_properties
            .as_ref()
            .unwrap()
            .device_name,
        "test..."
    );

    // 2. Send untruncated name advertisement.
    scan_event_tx
        .send(ScanEvent::Discovered {
            id: ScanId(2),
            result: ScanResult {
                advertising_content: Arc::new(b"full".to_vec()),
                content_type_hint: ContentTypeHint::Up,
                scanned_connection_info: None,
                medium: ScanMedium::Ble,
            },
        })
        .await
        .unwrap();

    discovered_devices_rx.changed().await.unwrap();
    assert_eq!(
        discovered_devices_rx
            .borrow()
            .get(&device_id)
            .unwrap()
            .device_properties
            .as_ref()
            .unwrap()
            .device_name,
        "test_device"
    );
}
