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

use crate::api::{DiscoveryConfig, ServiceId, VisibilityScope};
use crate::discovery::manager_v2::DiscoveryManagerV2Impl;
use crate::discovery::wakeup::MockWakeupAdv;
use crate::discovery::{
    DevicePropertiesV2, DeviceUniqueId, DiscoveredDeviceInfoV2, DiscoveryEnginePriorityV2,
    DiscoveryError, DiscoveryManagerV2, MockDiscoveryEngineV2,
};
use identity_manager::types::StableDeviceId;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::watch;
use unified_protocol_common::FormFactor;

#[tokio::test(start_paused = true)]
#[allow(clippy::expect_used)]
async fn test_start_stop_discovery() {
    let mut mock_engine = MockDiscoveryEngineV2::new();
    let mut mock_wake_up = MockWakeupAdv::new();

    let (_tx, rx) = watch::channel(HashMap::new());
    let _ = mock_engine.expect_discovered_device_info_list().returning(move || rx.clone());

    // Expect Active priority when discovery starts
    let _ = mock_engine
        .expect_set_priority()
        .with(mockall::predicate::eq(DiscoveryEnginePriorityV2::Active))
        .times(1)
        .returning(|_| Ok(()));

    // Expect wake up adv to be set when discovery starts
    let _ = mock_wake_up
        .expect_set_wakeup_adv()
        .withf(|requests| requests.len() == 1 && requests.contains_key(&ServiceId::new(1)))
        .times(1)
        .returning(|_| ());

    let manager = DiscoveryManagerV2Impl::new(Arc::new(mock_engine), Arc::new(mock_wake_up));

    let config = DiscoveryConfig::new(ServiceId::new(1), VisibilityScope::Everyone);
    let _rx = manager.start_discovery(config).await.expect("Failed to start discovery");
}

#[tokio::test(start_paused = true)]
#[allow(clippy::expect_used)]
async fn test_start_discovery_duplicate_service_id() {
    let mut mock_engine = MockDiscoveryEngineV2::new();
    let mut mock_wake_up = MockWakeupAdv::new();

    let (_tx, rx) = watch::channel(HashMap::new());
    let _ = mock_engine.expect_discovered_device_info_list().returning(move || rx.clone());

    // Expect set_priority and set_wake_up_adv only once for the first successful start
    let _ = mock_engine.expect_set_priority().times(1).returning(|_| Ok(()));
    let _ = mock_wake_up.expect_set_wakeup_adv().times(1).returning(|_| ());

    let manager = DiscoveryManagerV2Impl::new(Arc::new(mock_engine), Arc::new(mock_wake_up));

    let config1 = DiscoveryConfig::new(ServiceId::new(1), VisibilityScope::Everyone);
    let _rx1 = manager.start_discovery(config1).await.expect("First start should succeed");

    let config2 = DiscoveryConfig::new(ServiceId::new(1), VisibilityScope::Everyone);
    let result = manager.start_discovery(config2).await;

    assert!(matches!(
        result,
        Err(DiscoveryError::ExistingServiceId { service_id }) if service_id == ServiceId::new(1)
    ));
}

#[tokio::test(start_paused = true)]
#[allow(clippy::expect_used)]
async fn test_match_device_visibility() {
    let mut mock_engine = MockDiscoveryEngineV2::new();
    let mut mock_wake_up = MockWakeupAdv::new();

    let (engine_tx, engine_rx) = watch::channel(HashMap::new());
    let _ = mock_engine.expect_discovered_device_info_list().returning(move || engine_rx.clone());
    let _ = mock_engine.expect_set_priority().returning(|_| Ok(()));
    let _ = mock_wake_up.expect_set_wakeup_adv().returning(|_| ());

    let manager = DiscoveryManagerV2Impl::new(Arc::new(mock_engine), Arc::new(mock_wake_up));

    let service_id = ServiceId::new(1);
    let config = DiscoveryConfig::new(service_id, VisibilityScope::Contacts);
    let mut discovery_rx = manager.start_discovery(config).await.expect("Start discovery");

    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([0u8; 16]));

    // Case 1: Device visibility matches (SelfScope <= Contacts)
    let mut identity_handle_map = HashMap::new();
    let _ = identity_handle_map.insert(VisibilityScope::SelfScope, None);

    let mut service_id_specific_info_mapping = HashMap::new();
    let _ = service_id_specific_info_mapping.insert(service_id, Some(vec![1, 2, 3]));

    let info = DiscoveredDeviceInfoV2 {
        device_properties: Some(DevicePropertiesV2 {
            device_name: "test".to_string(),
            is_device_name_truncated: false,
            device_image_url: None,
            form_factor: FormFactor::Phone,
            identity_handle_map: identity_handle_map.clone(),
            service_id_specific_info_mapping: service_id_specific_info_mapping.clone(),
        }),
        connection_info_list: vec![],
    };

    let mut device_list = HashMap::new();
    let _ = device_list.insert(device_id.clone(), info);
    let _ = engine_tx.send(device_list);

    // Wait for the background task to process and update discovery_rx
    let _ = discovery_rx.changed().await;
    {
        let discovered = discovery_rx.borrow_and_update();
        assert!(discovered.contains_key(&device_id));
        assert_eq!(
            discovered.get(&device_id).expect("device").service_specific_info,
            Some(vec![1, 2, 3])
        );
    }

    // Case 2: Device visibility does NOT match (Everyone > Contacts)
    let mut identity_handle_map_2 = HashMap::new();
    let _ = identity_handle_map_2.insert(VisibilityScope::Everyone, None);
    let info_2 = DiscoveredDeviceInfoV2 {
        device_properties: Some(DevicePropertiesV2 {
            device_name: "test".to_string(),
            is_device_name_truncated: false,
            device_image_url: None,
            form_factor: FormFactor::Phone,
            identity_handle_map: identity_handle_map_2,
            service_id_specific_info_mapping,
        }),
        connection_info_list: vec![],
    };

    let mut device_list_2 = HashMap::new();
    let _ = device_list_2.insert(device_id.clone(), info_2);
    let _ = engine_tx.send(device_list_2);

    let _ = discovery_rx.changed().await;
    {
        let discovered_2 = discovery_rx.borrow();
        assert!(discovered_2.is_empty());
    }
}

#[tokio::test(start_paused = true)]
#[allow(clippy::expect_used)]
async fn test_match_device_id_stability() {
    let mut mock_engine = MockDiscoveryEngineV2::new();
    let mut mock_wake_up = MockWakeupAdv::new();

    let (engine_tx, engine_rx) = watch::channel(HashMap::new());
    let _ = mock_engine.expect_discovered_device_info_list().returning(move || engine_rx.clone());
    let _ = mock_engine.expect_set_priority().returning(|_| Ok(()));
    let _ = mock_wake_up.expect_set_wakeup_adv().returning(|_| ());

    let manager = DiscoveryManagerV2Impl::new(Arc::new(mock_engine), Arc::new(mock_wake_up));

    let service_id_1 = ServiceId::new(1);
    let service_id_2 = ServiceId::new(2);

    let mut rx1 = manager
        .start_discovery(DiscoveryConfig::new(service_id_1, VisibilityScope::Everyone))
        .await
        .expect("rx1");
    let mut rx2 = manager
        .start_discovery(DiscoveryConfig::new(service_id_2, VisibilityScope::Everyone))
        .await
        .expect("rx2");

    let device_id_1 = DeviceUniqueId::Stable(StableDeviceId::new([1u8; 16]));
    let device_id_2 = DeviceUniqueId::Stable(StableDeviceId::new([2u8; 16]));

    let mut identity_handle_map = HashMap::new();
    let _ = identity_handle_map.insert(VisibilityScope::Everyone, None);

    let mut service_id_specific_info_mapping = HashMap::new();
    let _ = service_id_specific_info_mapping.insert(service_id_1, None);
    let _ = service_id_specific_info_mapping.insert(service_id_2, None);

    let info1 = DiscoveredDeviceInfoV2 {
        device_properties: Some(DevicePropertiesV2 {
            device_name: "test1".to_string(),
            is_device_name_truncated: false,
            device_image_url: None,
            form_factor: FormFactor::Phone,
            identity_handle_map: identity_handle_map.clone(),
            service_id_specific_info_mapping: service_id_specific_info_mapping.clone(),
        }),
        connection_info_list: vec![],
    };

    let info2 = DiscoveredDeviceInfoV2 {
        device_properties: Some(DevicePropertiesV2 {
            device_name: "test2".to_string(),
            is_device_name_truncated: false,
            device_image_url: None,
            form_factor: FormFactor::Phone,
            identity_handle_map,
            service_id_specific_info_mapping,
        }),
        connection_info_list: vec![],
    };

    let mut device_list = HashMap::new();
    let _ = device_list.insert(device_id_1.clone(), info1);
    let _ = device_list.insert(device_id_2.clone(), info2);
    let _ = engine_tx.send(device_list);

    let _ = rx1.changed().await;
    let _ = rx2.changed().await;

    {
        let discovered1 = rx1.borrow();
        let discovered2 = rx2.borrow();

        let res_1_1 = discovered1.get(&device_id_1).expect("Match 1-1");
        let res_1_2 = discovered1.get(&device_id_2).expect("Match 1-2");
        let res_2_1 = discovered2.get(&device_id_1).expect("Match 2-1");

        // Stable ID for same device and same service (inherently stable by hashing)
        assert_ne!(res_1_1.device.id(), 0);

        // Different ID for different device same service
        assert_ne!(res_1_1.device.id(), res_1_2.device.id());

        // Different ID for same device different service
        assert_ne!(res_1_1.device.id(), res_2_1.device.id());
    }
}
