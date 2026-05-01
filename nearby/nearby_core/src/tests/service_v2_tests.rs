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
    AuthenticationPolicy, DeviceInfo, DeviceToDeviceError, DeviceToDeviceInteractionClient,
    DiscoveredDevice, DiscoveryConfig, QrCodeData, RegisteredService, ServiceConfig, ServiceId,
    SessionConfig, VisibilityScope,
};
use crate::discovery::{DeviceUniqueId, DiscoveredDeviceRegistry, MockDiscoveryManagerV2};
use crate::service_registration::MockServiceRegistrationManagerV2;
use crate::service_v2::registration_handler::RegisteredServiceImpl;
use crate::service_v2::BetoCoreServiceV2;
#[cfg(feature = "session_v1")]
use crate::session::MockSessionManagerV1;
#[cfg(feature = "session_v2")]
use crate::session::{MockClientSessionManager, MockServerSessionManager};
use crate::system_state::MockSystemStateProvider;
use identity_manager::types::StableDeviceId;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::{oneshot, watch};
use unified_protocol_common::FormFactor;

#[tokio::test(start_paused = true)]
async fn test_register_service_delegation() {
    let mock_discovery = Arc::new(MockDiscoveryManagerV2::new());
    let mut mock_registration = MockServiceRegistrationManagerV2::new();
    #[cfg(feature = "session_v2")]
    let mock_client_session = Arc::new(MockClientSessionManager::new());
    #[cfg(feature = "session_v2")]
    let mock_server_session = Arc::new(MockServerSessionManager::new());
    #[cfg(feature = "session_v1")]
    let mock_session_v1 = Arc::new(MockSessionManagerV1::new());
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

    let (_tx, rx) = watch::channel(HashSet::new());
    mock_registration.expect_on_wakeup_observed().returning(move || rx.clone());

    let service = BetoCoreServiceV2::new(
        mock_discovery,
        Arc::new(mock_registration),
        #[cfg(feature = "session_v1")]
        mock_session_v1,
        #[cfg(feature = "session_v2")]
        mock_client_session,
        #[cfg(feature = "session_v2")]
        mock_server_session,
        mock_system_state,
    );

    let res = service.register_service(config).await;
    assert!(res.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_start_discovery_and_handler() {
    let mut mock_discovery = MockDiscoveryManagerV2::new();
    let mock_registration = Arc::new(MockServiceRegistrationManagerV2::new());
    #[cfg(feature = "session_v2")]
    let mock_client_session = Arc::new(MockClientSessionManager::new());
    #[cfg(feature = "session_v2")]
    let mock_server_session = Arc::new(MockServerSessionManager::new());
    #[cfg(feature = "session_v1")]
    let mock_session_v1 = Arc::new(MockSessionManagerV1::new());
    let mock_system_state = Arc::new(MockSystemStateProvider::new());

    let discovery_config = DiscoveryConfig::new(ServiceId::new(1), VisibilityScope::Everyone);

    let (tx, rx) = watch::channel(HashMap::new());

    mock_discovery.expect_start_discovery().times(1).returning(move |_| Ok(rx.clone()));

    let service = BetoCoreServiceV2::new(
        Arc::new(mock_discovery),
        mock_registration,
        #[cfg(feature = "session_v1")]
        mock_session_v1,
        #[cfg(feature = "session_v2")]
        mock_client_session,
        #[cfg(feature = "session_v2")]
        mock_server_session,
        mock_system_state,
    );

    let handler = service.start_discovery(discovery_config).await.unwrap();
    let mut devices_rx = handler.discovered_devices();

    assert!(devices_rx.borrow().is_empty());

    // Update registry
    let device_unique_id = DeviceUniqueId::Stable(StableDeviceId::new([0u8; 16]));
    let device_info = DeviceInfo::new(1, "test_device".to_string(), false, None, FormFactor::Phone);
    let registry_entry = DiscoveredDeviceRegistry {
        device: device_info.clone(),
        device_unique_id: device_unique_id.clone(),
        identity_handle: None,
        service_specific_info: Some(vec![1, 2, 3]),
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
    #[cfg(feature = "session_v2")]
    let mut mock_client_session = MockClientSessionManager::new();
    #[cfg(feature = "session_v1")]
    let mut mock_client_session = MockSessionManagerV1::new();

    let device_unique_id = DeviceUniqueId::Stable(StableDeviceId::new([1u8; 16]));
    let device_info = DeviceInfo::new(1, "test_device".to_string(), false, None, FormFactor::Phone);
    let registry_entry = DiscoveredDeviceRegistry {
        device: device_info.clone(),
        device_unique_id: device_unique_id.clone(),
        identity_handle: None,
        service_specific_info: None,
    };

    let session_config = SessionConfig::default();
    let session_config_clone = session_config.clone();
    let device_unique_id_clone = device_unique_id.clone();
    let service_id = ServiceId::new(1);

    mock_client_session
        .expect_create_small_message_session()
        .withf(move |sid, duid, handle, config| {
            sid == &service_id
                && duid == &device_unique_id_clone
                && handle.is_none()
                && config.expect_concurrent_sessions()
                    == session_config_clone.expect_concurrent_sessions()
        })
        .times(1)
        .returning(|_, _, _, _| Err(DeviceToDeviceError::DiscoveryFailure("test".to_string())));

    let mock_session_arc = Arc::new(mock_client_session);
    let device = crate::service_v2::discovery_handler::DiscoveredDeviceImpl::new(
        registry_entry,
        #[cfg(feature = "session_v1")]
        mock_session_arc.clone(),
        #[cfg(feature = "session_v2")]
        mock_session_arc.clone(),
        service_id,
    );

    let res = device.create_small_message_session(session_config).await;
    assert!(res.is_err());
}

#[tokio::test(start_paused = true)]
async fn test_discovery_handler_close() {
    let mut mock_discovery = MockDiscoveryManagerV2::new();
    let mock_registration = Arc::new(MockServiceRegistrationManagerV2::new());
    #[cfg(feature = "session_v2")]
    let mock_client_session = Arc::new(MockClientSessionManager::new());
    #[cfg(feature = "session_v2")]
    let mock_server_session = Arc::new(MockServerSessionManager::new());
    #[cfg(feature = "session_v1")]
    let mock_session_v1 = Arc::new(MockSessionManagerV1::new());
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

    let service = BetoCoreServiceV2::new(
        Arc::new(mock_discovery),
        mock_registration,
        #[cfg(feature = "session_v1")]
        mock_session_v1,
        #[cfg(feature = "session_v2")]
        mock_client_session,
        #[cfg(feature = "session_v2")]
        mock_server_session,
        mock_system_state,
    );

    let handler = service.start_discovery(discovery_config).await.unwrap();
    handler.close().await;
}

#[tokio::test(start_paused = true)]
async fn test_registered_service_delegation() {
    let mut mock_registration = MockServiceRegistrationManagerV2::new();
    #[cfg(feature = "session_v2")]
    let mut mock_server_session = MockServerSessionManager::new();
    #[cfg(feature = "session_v1")]
    let mut mock_server_session = MockSessionManagerV1::new();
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

    mock_server_session
        .expect_next_server_session()
        .withf(move |sid| sid == &service_id)
        .times(1)
        .returning(|_| None);

    let qr_data = QrCodeData::new(vec![1, 2, 3], SystemTime::now());
    let qr_data_clone = qr_data.clone();
    mock_registration
        .expect_get_qr_code_payload()
        .withf(move |sid| sid == &service_id)
        .times(1)
        .returning(move |_| Ok(qr_data_clone.clone()));

    let qr_data_received = qr_data.clone();
    mock_registration
        .expect_on_qr_code_payload()
        .withf(move |sid, data| sid == &service_id && data == &qr_data_received)
        .times(1)
        .returning(|_, _| ());

    mock_registration
        .expect_set_unsecured_metadata()
        .withf(move |sid, data| sid == &service_id && *data == Some(vec![4, 5, 6]))
        .times(1)
        .returning(|_, _| ());

    let (_tx, rx) = watch::channel(HashSet::new());
    mock_registration.expect_on_wakeup_observed().times(1).returning(move || rx.clone());

    let handler = RegisteredServiceImpl::new(
        service_id,
        Arc::new(mock_registration),
        #[cfg(feature = "session_v1")]
        Arc::new(mock_server_session),
        #[cfg(feature = "session_v2")]
        Arc::new(mock_server_session),
    );

    assert!(handler.request_temporary_public_visibility().await.is_ok());
    handler.cancel_temporary_public_visibility().await;
    assert!(handler.next_session().await.is_none());
    assert_eq!(handler.get_qr_code_payload(), qr_data);
    handler.on_qr_code_payload(qr_data);
    handler.set_unsecured_metadata(Some(vec![4, 5, 6]));
}

#[tokio::test(start_paused = true)]
async fn test_registered_service_unregister() {
    let mut mock_registration = MockServiceRegistrationManagerV2::new();
    let service_id = ServiceId::new(1);

    mock_registration
        .expect_unregister_service()
        .withf(move |sid| sid == &service_id)
        .times(1)
        .returning(|_| ());

    let (_tx, rx) = watch::channel(HashSet::new());
    mock_registration.expect_on_wakeup_observed().times(1).returning(move || rx.clone());

    let handler = RegisteredServiceImpl::new(
        service_id,
        Arc::new(mock_registration),
        #[cfg(feature = "session_v1")]
        Arc::new(MockSessionManagerV1::new()),
        #[cfg(feature = "session_v2")]
        Arc::new(MockServerSessionManager::new()),
    );
    Box::new(handler).unregister().await;
}

#[tokio::test(start_paused = true)]
async fn test_registered_service_on_wakeup_observed() {
    let mut mock_registration = MockServiceRegistrationManagerV2::new();
    let service_id = ServiceId::new(1);

    let (tx, rx) = watch::channel(HashSet::new());
    mock_registration.expect_on_wakeup_observed().times(1).returning(move || rx.clone());

    let handler = RegisteredServiceImpl::new(
        service_id,
        Arc::new(mock_registration),
        #[cfg(feature = "session_v1")]
        Arc::new(MockSessionManagerV1::new()),
        #[cfg(feature = "session_v2")]
        Arc::new(MockServerSessionManager::new()),
    );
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
