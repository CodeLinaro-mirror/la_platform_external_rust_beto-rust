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

use crate::api::{
    AuthenticationPolicy, DeviceInfo, DeviceToDeviceInteractionClient, DiscoveredDevice,
    DiscoveredDeviceHandler, DiscoveryConfig, OptimizationProfile, OutOfBandDiscoveryPayload,
    RegisteredService, ServiceConfig, ServiceId, SessionConfig, VisibilityScope,
};
use crate::discovery::{DeviceUniqueId, DiscoveredDeviceRegistry, MockDiscoveryManager};
use crate::service::discovery_handler::DiscoveredDeviceHandlerImpl;
use crate::service::registration_handler::RegisteredServiceImpl;
use crate::service::BetoCoreService;
use crate::service_registration::MockServiceRegistrationManager;
use crate::session::MockSessionManager;
use crate::system_state::MockSystemStateProvider;
use crypto_provider_default::CryptoProviderImpl;
use identity_manager::types::StableDeviceId;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;
use unified_protocol_common::DeviceType;

#[tokio::test(start_paused = true)]
async fn test_register_service_delegation() {
    let mock_discovery = Arc::new(MockDiscoveryManager::new());
    let mut mock_registration = MockServiceRegistrationManager::new();
    let mut mock_session_manager = MockSessionManager::new();

    let mock_system_state = Arc::new(MockSystemStateProvider::new());

    let service_id = ServiceId::new(1);
    let config = ServiceConfig::new(
        service_id,
        VisibilityScope::Everyone,
        AuthenticationPolicy::default(),
        false,
        None,
    );

    let config_clone = config.clone();
    mock_registration
        .expect_register_service()
        .withf(move |c| c == &config_clone)
        .times(1)
        .returning(|_| Ok(()));

    mock_session_manager
        .expect_register_server_listener()
        .withf(move |s| s == &service_id)
        .times(1)
        .returning(|_| {
            let (_tx, rx) = tokio::sync::mpsc::channel(1);
            rx
        });

    let (_tx, rx) = watch::channel(HashSet::new());
    mock_registration.expect_on_wakeup_observed().returning(move || rx.clone());

    let identity_manager =
        Arc::new(identity_manager::get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());

    let service = BetoCoreService::new(
        mock_discovery,
        Arc::new(mock_registration),
        Arc::new(mock_session_manager),
        mock_system_state,
        identity_manager,
    );

    let res = service.register_service(config).await;
    assert!(res.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_start_discovery_and_handler() {
    let mut mock_discovery = MockDiscoveryManager::new();
    let mock_registration = Arc::new(MockServiceRegistrationManager::new());
    let mock_session_manager = MockSessionManager::new();

    let mock_system_state = Arc::new(MockSystemStateProvider::new());

    let discovery_config = DiscoveryConfig::new(ServiceId::new(1), VisibilityScope::Everyone);

    let (tx, rx) = watch::channel(HashMap::new());

    mock_discovery.expect_start_discovery().times(1).returning(move |_| Ok(rx.clone()));

    let identity_manager =
        Arc::new(identity_manager::get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());

    let service = BetoCoreService::new(
        Arc::new(mock_discovery),
        mock_registration,
        Arc::new(mock_session_manager),
        mock_system_state,
        identity_manager,
    );

    let handler = service.start_discovery(discovery_config).await.unwrap();
    let mut devices_rx = handler.discovered_devices();

    assert!(devices_rx.borrow().is_empty());

    // Update registry
    let device_unique_id = DeviceUniqueId::Stable(StableDeviceId::new([0u8; 16]));
    let device_info = DeviceInfo::new(
        1,
        "test_device".to_string(),
        false,
        None,
        DeviceType::Phone,
        VisibilityScope::Everyone,
    );
    let registry_entry = DiscoveredDeviceRegistry {
        device: device_info.clone(),
        device_unique_id: device_unique_id.clone(),
        identity_handle: None,
        service_specific_info: Some(vec![1, 2, 3]),
        discovery_time: std::time::Instant::now(),
        medium: crate::medium::ScanMedium::Ble,
    };

    let mut new_registry = HashMap::new();
    new_registry.insert(device_unique_id, registry_entry);
    tx.send(new_registry).unwrap();

    // Wait for the handler to update
    devices_rx.changed().await.unwrap();
    let devices = devices_rx.borrow();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].device_info().id(), 1);
    assert_eq!(devices[0].service_specific_info(), Some(&[1, 2, 3][..]));
}

#[tokio::test(start_paused = true)]
async fn test_discovered_device_session_creation() {
    let device_unique_id = DeviceUniqueId::Stable(StableDeviceId::new([1u8; 16]));
    let device_info = DeviceInfo::new(
        1,
        "test_device".to_string(),
        false,
        None,
        DeviceType::Phone,
        VisibilityScope::Everyone,
    );
    let registry_entry = DiscoveredDeviceRegistry {
        device: device_info.clone(),
        device_unique_id: device_unique_id.clone(),
        identity_handle: None,
        service_specific_info: None,
        discovery_time: std::time::Instant::now(),
        medium: crate::medium::ScanMedium::Ble,
    };

    let session_config = SessionConfig::default();
    let session_config_clone = session_config.clone();
    let device_unique_id_clone = device_unique_id.clone();
    let service_id = ServiceId::new(1);

    let session_manager_arc = {
        let mut mock = MockSessionManager::new();
        mock.expect_create_session()
            .withf(move |sid, duid, handle, profile, config, _cancel| {
                sid == &service_id
                    && duid == &device_unique_id_clone
                    && handle.is_none()
                    && profile == &OptimizationProfile::SmallMessage
                    && config.expect_concurrent_sessions()
                        == session_config_clone.expect_concurrent_sessions()
            })
            .times(1)
            .returning(|_, _, _, _, _, _| {
                Err(crate::session::SessionError::Internal("test".to_string()))
            });
        Arc::new(mock)
    };

    let device = crate::service::discovery_handler::DiscoveredDeviceImpl::new(
        registry_entry,
        session_manager_arc.clone(),
        service_id,
    );

    let res = device
        .create_session(OptimizationProfile::SmallMessage, session_config, CancellationToken::new())
        .await;
    assert!(res.is_err());
}

#[tokio::test(start_paused = true)]
async fn test_discovery_handler_close() {
    let mut mock_discovery = MockDiscoveryManager::new();
    let mock_registration = Arc::new(MockServiceRegistrationManager::new());
    let mock_session_manager = MockSessionManager::new();

    let mock_system_state = Arc::new(MockSystemStateProvider::new());

    let service_id = ServiceId::new(1);
    let discovery_config = DiscoveryConfig::new(service_id, VisibilityScope::Everyone);

    let (_tx, rx) = watch::channel(HashMap::new());

    mock_discovery
        .expect_start_discovery()
        .withf(move |c| c.service_id() == service_id)
        .times(1)
        .returning(move |_| Ok(rx.clone()));

    mock_discovery
        .expect_stop_discovery()
        .withf(move |sid| sid == &service_id)
        .times(1)
        .returning(|_| ());

    let identity_manager =
        Arc::new(identity_manager::get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());

    let service = BetoCoreService::new(
        Arc::new(mock_discovery),
        mock_registration,
        Arc::new(mock_session_manager),
        mock_system_state,
        identity_manager,
    );

    let handler = service.start_discovery(discovery_config).await.unwrap();
    handler.close().await;
}

#[tokio::test(start_paused = true)]
async fn test_registered_service_delegation() {
    let mut mock_registration = MockServiceRegistrationManager::new();
    let _mock_session_manager = MockSessionManager::new();
    let service_id = ServiceId::new(1);

    mock_registration
        .expect_request_temporary_public_visibility()
        .withf(move |sid| sid == &service_id)
        .times(1)
        .returning(|_| {
            let (_tx, rx) = oneshot::channel();
            Ok(rx)
        });

    mock_registration
        .expect_cancel_temporary_public_visibility()
        .withf(move |sid| sid == &service_id)
        .times(1)
        .returning(|_| ());

    let oob_data = OutOfBandDiscoveryPayload::new(vec![1, 2, 3], SystemTime::now());
    let oob_data_clone = oob_data.clone();
    mock_registration
        .expect_get_out_of_band_discovery_payload()
        .withf(move |sid| sid == &service_id)
        .times(1)
        .returning(move |_| Ok(oob_data_clone.clone()));

    let oob_data_received = oob_data.clone();
    mock_registration
        .expect_on_out_of_band_discovery_payload()
        .withf(move |sid, data| sid == &service_id && data == &oob_data_received)
        .times(1)
        .returning(|_, _| Ok(()));

    mock_registration
        .expect_set_unsecured_metadata()
        .withf(move |sid, data| sid == &service_id && *data == Some(vec![4, 5, 6]))
        .times(1)
        .returning(|_, _| ());

    let (_tx, rx) = watch::channel(HashSet::new());
    mock_registration.expect_on_wakeup_observed().times(1).returning(move || rx.clone());

    let (_, v2_rx) = tokio::sync::mpsc::channel(1);

    let handler = RegisteredServiceImpl::new(service_id, Arc::new(mock_registration), v2_rx);

    assert!(handler.request_temporary_public_visibility().await.is_ok());
    handler.cancel_temporary_public_visibility().await;
    assert!(handler.next_session().await.is_none());
    assert_eq!(handler.get_out_of_band_discovery_payload().await.unwrap(), oob_data);
    assert!(handler.on_out_of_band_discovery_payload(oob_data).await.is_ok());
    handler.set_unsecured_metadata(Some(vec![4, 5, 6]));
}

#[tokio::test(start_paused = true)]
async fn test_registered_service_unregister() {
    let mut mock_registration = MockServiceRegistrationManager::new();
    let service_id = ServiceId::new(1);

    mock_registration
        .expect_unregister_service()
        .withf(move |sid| sid == &service_id)
        .times(1)
        .returning(|_| ());

    let (_tx, rx) = watch::channel(HashSet::new());
    mock_registration.expect_on_wakeup_observed().times(1).returning(move || rx.clone());

    let (_v2_tx, v2_rx) = tokio::sync::mpsc::channel(1);

    let handler = RegisteredServiceImpl::new(service_id, Arc::new(mock_registration), v2_rx);
    Box::new(handler).unregister().await;
}

#[tokio::test(start_paused = true)]
async fn test_registered_service_on_wakeup_observed() {
    let mut mock_registration = MockServiceRegistrationManager::new();
    let service_id = ServiceId::new(1);

    let (tx, rx) = watch::channel(HashSet::new());
    mock_registration.expect_on_wakeup_observed().times(1).returning(move || rx.clone());

    let (_v2_tx, v2_rx) = tokio::sync::mpsc::channel(1);

    let handler = RegisteredServiceImpl::new(service_id, Arc::new(mock_registration), v2_rx);
    let mut wakeup_rx = handler.on_wakeup_observed();

    assert!(!*wakeup_rx.borrow());

    // Update with our service ID
    let mut observed = HashSet::new();
    observed.insert(service_id);
    tx.send(observed).unwrap();

    wakeup_rx.changed().await.unwrap();
    assert!(*wakeup_rx.borrow());

    // Update with other service ID
    let mut observed = HashSet::new();
    observed.insert(ServiceId::new(2));
    tx.send(observed).unwrap();

    wakeup_rx.changed().await.unwrap();
    assert!(!*wakeup_rx.borrow());
}

#[tokio::test(start_paused = true)]
async fn test_identity_manager_client_delegation() {
    let mock_discovery = Arc::new(MockDiscoveryManager::new());
    let mock_registration = Arc::new(MockServiceRegistrationManager::new());
    let mock_session_manager = Arc::new(MockSessionManager::new());
    let mock_system_state = Arc::new(MockSystemStateProvider::new());

    let identity_manager =
        Arc::new(identity_manager::get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());

    let service = BetoCoreService::new(
        mock_discovery,
        mock_registration,
        mock_session_manager,
        mock_system_state,
        identity_manager.clone(),
    );

    // Cast to IdentityManagerClient trait
    let client: &dyn crate::api::IdentityManagerClient = &service;

    // Verify register_identity_provider
    use identity_provider::fake_provider::FakeIdentityProvider;
    use unified_protocol_common::VisibilityScope;
    let fake_provider = FakeIdentityProvider::new();
    client.register_identity_provider(
        Box::new(fake_provider),
        identity_manager::types::IdentityProviderConfig {
            provider_name: unified_protocol_common::ProviderName("test_provider".to_string()),
            visibility_scopes: vec![VisibilityScope::Everyone],
        },
    );
}

#[tokio::test(start_paused = true)]
async fn test_discovered_device_sorting_and_stability() {
    let (tx, rx) = watch::channel(HashMap::new());

    let session_manager = Arc::new(MockSessionManager::new());

    let handler = DiscoveredDeviceHandlerImpl::new(
        rx,
        session_manager,
        Arc::new(MockDiscoveryManager::new()),
        ServiceId::new(1),
    );
    let mut devices_rx = handler.discovered_devices();

    // 1. Discover device A at T0
    let device_unique_id_a = DeviceUniqueId::Stable(StableDeviceId::new([1u8; 16]));
    let device_info_a = DeviceInfo::new(
        1,
        "A".to_string(),
        false,
        None,
        DeviceType::Phone,
        VisibilityScope::Everyone,
    );
    let t0 = std::time::Instant::now();
    let reg_a = DiscoveredDeviceRegistry {
        device: device_info_a.clone(),
        device_unique_id: device_unique_id_a.clone(),
        identity_handle: None,
        service_specific_info: None,
        discovery_time: t0,
        medium: crate::medium::ScanMedium::Ble,
    };

    let mut registry = HashMap::new();
    registry.insert(device_unique_id_a.clone(), reg_a.clone());
    tx.send(registry.clone()).unwrap();
    devices_rx.changed().await.unwrap();
    {
        let devices = devices_rx.borrow();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].device_info().id(), 1);
    }

    // Advance time
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;

    // 2. Discover device B at T1 (T1 > T0)
    let device_unique_id_b = DeviceUniqueId::Stable(StableDeviceId::new([2u8; 16]));
    let device_info_b = DeviceInfo::new(
        2,
        "B".to_string(),
        false,
        None,
        DeviceType::Phone,
        VisibilityScope::Everyone,
    );
    let t1 = std::time::Instant::now();
    let reg_b = DiscoveredDeviceRegistry {
        device: device_info_b.clone(),
        device_unique_id: device_unique_id_b.clone(),
        identity_handle: None,
        service_specific_info: None,
        discovery_time: t1,
        medium: crate::medium::ScanMedium::Ble,
    };

    registry.insert(device_unique_id_b.clone(), reg_b.clone());
    tx.send(registry.clone()).unwrap();
    devices_rx.changed().await.unwrap();
    {
        let devices = devices_rx.borrow();
        assert_eq!(devices.len(), 2);
        // Sorted by discovery_time descending: B (T1) then A (T0)
        assert_eq!(devices[0].device_info().id(), 2); // B
        assert_eq!(devices[1].device_info().id(), 1); // A
    }

    // Advance time
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;

    // 3. Update device A (same discovery_time T0)
    let reg_a_updated = DiscoveredDeviceRegistry {
        device: DeviceInfo::new(
            1,
            "A_updated".to_string(),
            false,
            None,
            DeviceType::Phone,
            VisibilityScope::Everyone,
        ),
        ..reg_a.clone()
    };
    registry.insert(device_unique_id_a.clone(), reg_a_updated);
    tx.send(registry.clone()).unwrap();
    devices_rx.changed().await.unwrap();
    {
        let devices = devices_rx.borrow();
        assert_eq!(devices.len(), 2);
        // Order should still be B (T1) then A (T0)
        assert_eq!(devices[0].device_info().id(), 2); // B
        assert_eq!(devices[1].device_info().id(), 1); // A
        assert_eq!(devices[1].device_info().name().raw_device_name(), "A_updated");
    }

    // 4. Update A with NEW discovery_time (simulating lost and found)
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let t2 = std::time::Instant::now();
    let reg_a_rediscovered = DiscoveredDeviceRegistry { discovery_time: t2, ..reg_a.clone() };
    registry.insert(device_unique_id_a.clone(), reg_a_rediscovered);
    tx.send(registry.clone()).unwrap();
    devices_rx.changed().await.unwrap();
    {
        let devices = devices_rx.borrow();
        assert_eq!(devices.len(), 2);
        // Now A (T2) should be before B (T1)
        assert_eq!(devices[0].device_info().id(), 1); // A
        assert_eq!(devices[1].device_info().id(), 2); // B
    }
}

#[tokio::test(start_paused = true)]
async fn test_discovered_device_sorting_tie_breaker() {
    let (tx, rx) = watch::channel(HashMap::new());

    let session_manager = Arc::new(MockSessionManager::new());

    let handler = DiscoveredDeviceHandlerImpl::new(
        rx,
        session_manager,
        Arc::new(MockDiscoveryManager::new()),
        ServiceId::new(1),
    );
    let mut devices_rx = handler.discovered_devices();

    let t0 = std::time::Instant::now();

    // Device A with ID 1
    let device_unique_id_a = DeviceUniqueId::Stable(StableDeviceId::new([2u8; 16]));
    let device_info_a = DeviceInfo::new(
        1,
        "A".to_string(),
        false,
        None,
        DeviceType::Phone,
        VisibilityScope::Everyone,
    );
    let reg_a = DiscoveredDeviceRegistry {
        device: device_info_a.clone(),
        device_unique_id: device_unique_id_a.clone(),
        identity_handle: None,
        service_specific_info: None,
        discovery_time: t0,
        medium: crate::medium::ScanMedium::Ble,
    };

    // Device B with ID 2
    let device_unique_id_b = DeviceUniqueId::Stable(StableDeviceId::new([1u8; 16]));
    let device_info_b = DeviceInfo::new(
        2,
        "B".to_string(),
        false,
        None,
        DeviceType::Phone,
        VisibilityScope::Everyone,
    );
    let reg_b = DiscoveredDeviceRegistry {
        device: device_info_b.clone(),
        device_unique_id: device_unique_id_b.clone(),
        identity_handle: None,
        service_specific_info: None,
        discovery_time: t0,
        medium: crate::medium::ScanMedium::Ble, // Same time T0
    };

    let mut registry = HashMap::new();
    registry.insert(device_unique_id_b.clone(), reg_b.clone());
    registry.insert(device_unique_id_a.clone(), reg_a.clone());

    tx.send(registry).unwrap();
    devices_rx.changed().await.unwrap();

    {
        let devices = devices_rx.borrow();
        assert_eq!(devices.len(), 2);
        // Both have same time, should be sorted by ID ascending: A then B
        assert_eq!(devices[0].device_info().id(), 1); // A
        assert_eq!(devices[1].device_info().id(), 2); // B
    }
}
