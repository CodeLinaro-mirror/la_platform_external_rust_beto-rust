// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use super::init_logging;
use crate::discovery::engine::device_state::{DeviceStateTracker, DiscoveredEvent};
use crate::medium::{ContentTypeHint, ScanId, ScanMedium, ScanResult};
use identity_codec::api::{ConnectivityConfig, DecodedDeviceInfo, DecodingResult, MockCodec};
use identity_codec::types::DeviceUniqueId;
use identity_manager::types::{
    IdentityHandle, StableDeviceId, TempDeviceId, TEMP_CREDENTIAL_DEFAULT_DEVICE_NAME,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use unified_protocol_common::{DeviceName, DeviceType, ProviderName, ServiceId, VisibilityScope};

fn new_scan_result(medium: ScanMedium) -> ScanResult {
    ScanResult {
        medium,
        scanned_connection_info: None,
        advertising_content: Default::default(),
        content_type_hint: ContentTypeHint::Up,
        discovery_time: std::time::Instant::now(),
    }
}

fn new_decoded_info(device_name: String) -> DecodedDeviceInfo {
    DecodedDeviceInfo {
        device_name: DeviceName::new(device_name, false),
        device_image_url: None,
        device_type: DeviceType::Phone,
    }
}

#[test]
fn test_new_tracker_is_empty() {
    let mock_codec = Arc::new(MockCodec::new());
    let tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();
    assert!(rx.borrow().is_empty());
}

#[tokio::test]
async fn test_discover_single_device() {
    init_logging();
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityScope::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());

    let mut scan_result = new_scan_result(ScanMedium::Ble);
    scan_result.advertising_content = vec![1].into(); // Unique content for mocking

    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let mut service_info = HashMap::new();
    let _ = service_info.insert(ServiceId::new(8), None);

    let decoded_result = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("test_device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info,
        identity_handle: Some(test_identity_handle_1),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let returned_decoded_result = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_to_compare)
        .returning(move |_| Ok(returned_decoded_result.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();
    assert!(rx.borrow_and_update().is_empty());

    // ACT
    let result = tracker.device_info_discovered(ScanId(1), scan_result);

    // ASSERT
    assert!(result.is_none()); // Standard adv should not return wakeup event
    rx.changed().await.unwrap();
    let device_map = rx.borrow();
    assert_eq!(device_map.len(), 1);
    assert!(device_map.contains_key(&device_id));
    let device_info = device_map.get(&device_id).unwrap();
    assert_eq!(
        device_info.device_properties.as_ref().unwrap().device_name,
        "test_device".to_string()
    );
}

#[test]
fn test_discover_wakeup_advertisement() {
    init_logging();
    // ARRANGE
    let mut scan_result = new_scan_result(ScanMedium::Ble);
    scan_result.advertising_content = vec![0xCA, 0xFE].into();

    let service_id = ServiceId::new(15);
    let visibility_scope = VisibilityScope::Contacts;
    let decoded_result = DecodingResult::Wakeup { service_id, visibility_scope };

    let mut mock_codec = MockCodec::new();
    let returned_decoded_result = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_to_compare)
        .returning(move |_| Ok(returned_decoded_result.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    // ACT
    let result = tracker.device_info_discovered(ScanId(1), scan_result);

    // ASSERT
    match result {
        Some(DiscoveredEvent::Wakeup { service_id: sid, visibility_scope: vis }) => {
            assert_eq!(sid, service_id);
            assert_eq!(vis, visibility_scope);
        }
        _ => panic!("Expected Wakeup event"),
    }

    // The device state should not change
    assert!(rx.borrow().is_empty());
}

#[tokio::test]
async fn test_lose_discovered_device() {
    init_logging();
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityScope::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());

    let mut scan_result = new_scan_result(ScanMedium::Ble);
    scan_result.advertising_content = vec![1].into();

    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let decoded_result = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("test_device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: Some(test_identity_handle_1),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let returned_decoded_result = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_to_compare)
        .returning(move |_| Ok(returned_decoded_result.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT & ASSERT (Discover)
    assert!(tracker.device_info_discovered(ScanId(1), scan_result).is_none());
    rx.changed().await.unwrap();
    assert_eq!(rx.borrow().len(), 1);

    // ACT & ASSERT (Lose)
    tracker.device_info_lost(ScanId(1));
    rx.changed().await.unwrap();
    assert!(rx.borrow().is_empty());
}

#[tokio::test]
async fn test_instant_on_lost_for_same_advertisement_source() {
    init_logging();
    // ARRANGE
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);

    // Decoded advertisement
    let mut scan_result = new_scan_result(ScanMedium::Ble);
    scan_result.advertising_content = vec![1].into();
    let decoded_result = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("test_device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Instant on-lost advertisement
    let mut instant_on_lost_scan_result = new_scan_result(ScanMedium::Ble);
    instant_on_lost_scan_result.advertising_content = vec![2].into();
    let instant_on_lost_decoded_result = DecodingResult::OnLost {
        device_unique_id: device_id.clone(),
        lost_visibilities: HashSet::from_iter(vec![VisibilityScope::Contacts]),
    };

    let mut mock_codec = MockCodec::new();
    let returned_decoded = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_to_compare)
        .returning(move |_| Ok(returned_decoded.clone()));

    let returned_instant_on_lost = instant_on_lost_decoded_result.clone();
    let instant_on_lost_content = instant_on_lost_scan_result.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *instant_on_lost_content)
        .returning(move |_| Ok(returned_instant_on_lost.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT & ASSERT (Discover adv)
    assert!(tracker.device_info_discovered(ScanId(1), scan_result).is_none());
    rx.changed().await.unwrap();
    assert_eq!(rx.borrow().len(), 1);

    // ACT & ASSERT (Discover instant on-lost adv for the same device)
    assert!(tracker.device_info_discovered(ScanId(2), instant_on_lost_scan_result).is_none());
    rx.changed().await.unwrap();

    // The map should be empty now
    let device_map = rx.borrow();
    assert!(device_map.is_empty());
}

#[tokio::test]
async fn test_instant_on_lost_disjoint_scopes() {
    init_logging();
    // ARRANGE
    let device_id =
        DeviceUniqueId::Public(identity_manager::types::BroadcastSessionId::new([1; 5]));

    // 1. Everyone scope advertisement (Service 123)
    let mut scan_result_everyone = new_scan_result(ScanMedium::Ble);
    scan_result_everyone.advertising_content = vec![1].into();
    let service_id_everyone = ServiceId::new(123);
    let decoded_result_everyone = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: new_decoded_info("Everyone_Device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::from_iter(vec![(service_id_everyone, None)]),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // 2. Contacts scope advertisement (Service 345)
    let mut scan_result_contacts = new_scan_result(ScanMedium::Ble);
    scan_result_contacts.advertising_content = vec![2].into();
    let service_id_contacts = ServiceId::new(345);
    let decoded_result_contacts = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("Contacts_Device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::from_iter(vec![(service_id_contacts, None)]),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // 3. Instant on-lost advertisement for Everyone scope
    let mut instant_on_lost_scan_result = new_scan_result(ScanMedium::Ble);
    instant_on_lost_scan_result.advertising_content = vec![3].into();
    let instant_on_lost_decoded_result = DecodingResult::OnLost {
        device_unique_id: device_id.clone(),
        lost_visibilities: HashSet::from_iter(vec![VisibilityScope::Everyone]),
    };

    let mut mock_codec = MockCodec::new();

    let ret_everyone = decoded_result_everyone.clone();
    let content_everyone = scan_result_everyone.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_everyone)
        .returning(move |_| Ok(ret_everyone.clone()));

    let ret_contacts = decoded_result_contacts.clone();
    let content_contacts = scan_result_contacts.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_contacts)
        .returning(move |_| Ok(ret_contacts.clone()));

    let ret_on_lost = instant_on_lost_decoded_result.clone();
    let content_on_lost = instant_on_lost_scan_result.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_on_lost)
        .returning(move |_| Ok(ret_on_lost.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT & ASSERT (Discover Everyone adv)
    assert!(tracker.device_info_discovered(ScanId(1), scan_result_everyone).is_none());
    rx.changed().await.unwrap();
    {
        let device_map = rx.borrow();
        assert_eq!(device_map.len(), 1);
        let device_info = device_map.get(&device_id).unwrap();
        assert!(device_info
            .device_properties
            .as_ref()
            .unwrap()
            .service_id_specific_info_mapping
            .contains_key(&service_id_everyone));
        assert!(!device_info
            .device_properties
            .as_ref()
            .unwrap()
            .service_id_specific_info_mapping
            .contains_key(&service_id_contacts));
    }

    // ACT & ASSERT (Discover Contacts adv)
    assert!(tracker.device_info_discovered(ScanId(2), scan_result_contacts).is_none());
    rx.changed().await.unwrap();
    {
        let device_map = rx.borrow();
        assert_eq!(device_map.len(), 1);
        let device_info = device_map.get(&device_id).unwrap();
        // Should have both services merged
        assert!(device_info
            .device_properties
            .as_ref()
            .unwrap()
            .service_id_specific_info_mapping
            .contains_key(&service_id_everyone));
        assert!(device_info
            .device_properties
            .as_ref()
            .unwrap()
            .service_id_specific_info_mapping
            .contains_key(&service_id_contacts));
    }

    // ACT & ASSERT (Discover Everyone On-Lost adv)
    assert!(tracker.device_info_discovered(ScanId(3), instant_on_lost_scan_result).is_none());
    rx.changed().await.unwrap();
    {
        let device_map = rx.borrow();
        assert_eq!(device_map.len(), 1);
        let device_info = device_map.get(&device_id).unwrap();
        // Should ONLY have Contacts service now, Everyone service should be evicted
        assert!(!device_info
            .device_properties
            .as_ref()
            .unwrap()
            .service_id_specific_info_mapping
            .contains_key(&service_id_everyone));
        assert!(device_info
            .device_properties
            .as_ref()
            .unwrap()
            .service_id_specific_info_mapping
            .contains_key(&service_id_contacts));
    }
}

#[tokio::test]
async fn test_dedupe_links_public_and_private_advertisements() {
    init_logging();
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityScope::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let test_broadcast_session_id = identity_manager::types::BroadcastSessionId::new([1; 5]);

    // Private advertisement
    let mut private_scan = new_scan_result(ScanMedium::Ble);
    private_scan.advertising_content = vec![1].into();
    let stable_id = DeviceUniqueId::Stable(test_stable_id_1);
    let mut service_info_private = HashMap::new();
    let _ = service_info_private.insert(ServiceId::new(8), None);

    let private_decoded = DecodingResult::Decoded {
        device_unique_id: stable_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("private_name".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: service_info_private,
        identity_handle: Some(test_identity_handle_1),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Public advertisement
    let mut public_scan = new_scan_result(ScanMedium::Ble);
    public_scan.advertising_content = vec![2].into();
    let public_id = DeviceUniqueId::Public(test_broadcast_session_id);
    let mut service_info_public = HashMap::new();
    let _ = service_info_public.insert(ServiceId::new(9), None);

    let public_decoded = DecodingResult::Decoded {
        device_unique_id: public_id,
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: new_decoded_info("public_name".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: service_info_public,
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let _ = mock_codec
        .expect_is_the_same_device()
        .withf(move |&s_id, &hint| s_id == test_stable_id_1 && hint == test_broadcast_session_id)
        .returning(|_, _| true);

    let returned_private = private_decoded.clone();
    let private_content = private_scan.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *private_content)
        .returning(move |_| Ok(returned_private.clone()));

    let returned_public = public_decoded.clone();
    let public_content = public_scan.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *public_content)
        .returning(move |_| Ok(returned_public.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT & ASSERT (1. Discover private device)
    assert!(tracker.device_info_discovered(ScanId(1), private_scan).is_none());
    rx.changed().await.unwrap();
    assert_eq!(rx.borrow().len(), 1);

    // ACT & ASSERT (2. Discover public device with matching dedupe hint)
    assert!(tracker.device_info_discovered(ScanId(2), public_scan).is_none());
    rx.changed().await.unwrap();

    // Assert that there is still only one device, under the stable ID, with merged properties.
    let device_map = rx.borrow();
    assert_eq!(device_map.len(), 1);
    assert!(device_map.contains_key(&stable_id));
    let device_info = device_map.get(&stable_id).unwrap();
    let properties = device_info.device_properties.as_ref().unwrap();
    // Name should be from private adv
    assert_eq!(properties.device_name, "private_name".to_string());
    // Should have services from both
    assert_eq!(properties.service_id_specific_info_mapping.len(), 2);
    assert!(properties.service_id_specific_info_mapping.contains_key(&ServiceId::new(8)));
    assert!(properties.service_id_specific_info_mapping.contains_key(&ServiceId::new(9)));
}

#[tokio::test]
async fn test_merge_properties_from_multiple_advertisements() {
    init_logging();
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityScope::SelfScope);
    let test_identity_handle_2 =
        IdentityHandle::new(2, ProviderName::default(), VisibilityScope::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);

    // Adv 1: BLE GATT
    use crate::medium::{ConnectionInfo, ScannedConnectionInfo};
    use ble::api::BleResult as BleApiResult;
    let ble_gatt_id = BleApiResult::get_default().identifier;
    let mut scan_1 = new_scan_result(ScanMedium::Ble);
    scan_1.scanned_connection_info = Some(ScannedConnectionInfo::Ble { identifier: ble_gatt_id });
    scan_1.advertising_content = vec![1].into();

    let mut service_info_1 = HashMap::new();
    let _ = service_info_1.insert(ServiceId::new(8), None);
    let decoded_1 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: service_info_1,
        identity_handle: Some(test_identity_handle_1),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Adv 2: IP UDP
    use std::net::{IpAddr, Ipv4Addr};
    let mut scan_2 = new_scan_result(ScanMedium::Mdns);
    scan_2.scanned_connection_info = Some(ScannedConnectionInfo::MdnsUdp {
        ip_addr: IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
        port: 8080,
    });
    scan_2.advertising_content = vec![2].into();

    let mut service_info_2 = HashMap::new();
    let _ = service_info_2.insert(ServiceId::new(9), None);
    let decoded_2 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: new_decoded_info("device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: service_info_2,
        identity_handle: Some(test_identity_handle_2),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1)
        .returning(move |_| Ok(returned_1.clone()));
    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2)
        .returning(move |_| Ok(returned_2.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT
    assert!(tracker.device_info_discovered(ScanId(1), scan_1).is_none());
    rx.changed().await.unwrap();
    assert!(tracker.device_info_discovered(ScanId(2), scan_2).is_none());
    rx.changed().await.unwrap();

    // ASSERT
    let device_map = rx.borrow();
    assert_eq!(device_map.len(), 1);
    let device_info = device_map.get(&device_id).unwrap();

    // Check merged connection info
    assert_eq!(device_info.connection_info_list.len(), 2);
    assert!(device_info
        .connection_info_list
        .contains(&ConnectionInfo::BleGatt { identifier: ble_gatt_id }));
    assert!(device_info.connection_info_list.contains(&ConnectionInfo::Udp {
        ip_addr: IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
        port: 8080
    }));

    // Check merged properties
    let props = device_info.device_properties.as_ref().unwrap();
    assert_eq!(props.service_id_specific_info_mapping.len(), 2);
    assert!(props.service_id_specific_info_mapping.contains_key(&ServiceId::new(8)));
    assert!(props.service_id_specific_info_mapping.contains_key(&ServiceId::new(9)));
    assert_eq!(props.identity_handle_map.len(), 2); // Both identity handles should be present
}

#[tokio::test]
async fn test_credential_refresh_removes_invalid_advertisements() {
    init_logging();
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityScope::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());

    let mut scan_result = new_scan_result(ScanMedium::Ble);
    scan_result.advertising_content = vec![1].into();

    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let mut service_info = HashMap::new();
    let _ = service_info.insert(ServiceId::new(8), None);

    let decoded_result = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("test_device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info,
        identity_handle: Some(test_identity_handle_1.clone()),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    // Mock the handle becoming invalid after the refresh.
    let _ = mock_codec
        .expect_is_decoded_device_valid()
        .withf(move |handle| handle == &test_identity_handle_1)
        .returning(|_| false);
    let returned_decoded = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_to_compare)
        .returning(move |_| Ok(returned_decoded.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT (Discover)
    assert!(tracker.device_info_discovered(ScanId(1), scan_result).is_none());
    rx.changed().await.unwrap();
    assert_eq!(rx.borrow().len(), 1);

    // ACT (Refresh)
    tracker.discovery_credential_refresh();
    rx.changed().await.unwrap();

    // ASSERT
    assert!(rx.borrow().is_empty());
}

#[tokio::test]
async fn test_credential_refresh_keeps_valid_and_public_advertisements() {
    init_logging();
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityScope::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let test_stable_id_2 = StableDeviceId::new(2u128.to_be_bytes());

    // Private advertisement (will remain valid)
    let mut scan_1 = new_scan_result(ScanMedium::Ble);
    scan_1.advertising_content = vec![1].into();
    let id_1 = DeviceUniqueId::Stable(test_stable_id_1);
    let mut service_info_1 = HashMap::new();
    let _ = service_info_1.insert(ServiceId::new(8), None);

    let decoded_1 = DecodingResult::Decoded {
        device_unique_id: id_1.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("private_device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: service_info_1,
        identity_handle: Some(test_identity_handle_1.clone()),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Public advertisement
    let mut scan_2 = new_scan_result(ScanMedium::Ble);
    scan_2.advertising_content = vec![2].into();
    let id_2 = DeviceUniqueId::Stable(test_stable_id_2);
    let mut service_info_2 = HashMap::new();
    let _ = service_info_2.insert(ServiceId::new(9), None);

    let decoded_2 = DecodingResult::Decoded {
        device_unique_id: id_2.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: new_decoded_info("public_device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: service_info_2,
        identity_handle: None, // No identity handle for public
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let _ = mock_codec
        .expect_is_decoded_device_valid()
        .withf(move |handle| handle == &test_identity_handle_1)
        .returning(|_| true); // handle remains valid

    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |c| c == *content_1)
        .returning(move |_| Ok(returned_1.clone()));

    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |c| c == *content_2)
        .returning(move |_| Ok(returned_2.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT (Discover)
    assert!(tracker.device_info_discovered(ScanId(1), scan_1).is_none());
    rx.changed().await.unwrap();
    assert!(tracker.device_info_discovered(ScanId(2), scan_2).is_none());
    rx.changed().await.unwrap();
    assert_eq!(rx.borrow().len(), 2);

    // ACT (Refresh)
    tracker.discovery_credential_refresh();

    // ASSERT
    // Should be no change, so we just check the final state.
    assert_eq!(rx.borrow().len(), 2);
    assert!(rx.borrow().contains_key(&id_1));
    assert!(rx.borrow().contains_key(&id_2));
}

#[tokio::test]
async fn test_credential_refresh_decodes_previously_undecoded() {
    init_logging();
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityScope::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);

    let mut scan_result = new_scan_result(ScanMedium::Ble);
    scan_result.advertising_content = vec![1].into();

    let decoded_result = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("test_device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: Some(test_identity_handle_1.clone()),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let content_to_compare = scan_result.advertising_content.clone();

    let mut seq = mockall::Sequence::new();

    // First call returns NotDecoded
    let content_1 = content_to_compare.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1)
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_| Ok(DecodingResult::NotDecoded));

    // Second call (after refresh) returns Decoded
    let content_2 = content_to_compare.clone();
    let returned_decoded = decoded_result.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2)
        .times(1)
        .in_sequence(&mut seq)
        .returning(move |_| Ok(returned_decoded.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT & ASSERT (Discover - should not be added yet)
    assert!(tracker.device_info_discovered(ScanId(1), scan_result).is_none());
    assert!(rx.borrow().is_empty());

    // ACT & ASSERT (Refresh - should decode and add)
    tracker.discovery_credential_refresh();
    rx.changed().await.unwrap();
    assert_eq!(rx.borrow().len(), 1);
    assert!(rx.borrow().contains_key(&device_id));
}

#[tokio::test]
async fn test_credential_refresh_decodes_undecoded_with_instant_on_lost() {
    init_logging();
    // ARRANGE
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);

    // Scan result 1: will eventually be Decoded
    let mut scan_result_1 = new_scan_result(ScanMedium::Ble);
    scan_result_1.advertising_content = vec![1].into();
    let decoded_result_1 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("test_device".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Scan result 2: will eventually be OnLost
    let mut scan_result_2 = new_scan_result(ScanMedium::Ble);
    scan_result_2.advertising_content = vec![2].into();
    let decoded_result_2 = DecodingResult::OnLost {
        device_unique_id: device_id.clone(),
        lost_visibilities: HashSet::from_iter(vec![VisibilityScope::Contacts]),
    };

    let mut mock_codec = MockCodec::new();
    let mut seq = mockall::Sequence::new();

    // Initial discovery calls return NotDecoded
    let content_1_a = scan_result_1.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1_a)
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_| Ok(DecodingResult::NotDecoded));

    let content_2_a = scan_result_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2_a)
        .times(1)
        .in_sequence(&mut seq)
        .returning(|_| Ok(DecodingResult::NotDecoded));

    // Refresh calls return Decoded and OnLost
    let content_1_b = scan_result_1.advertising_content.clone();
    let ret_1 = decoded_result_1.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1_b)
        .times(1)
        .in_sequence(&mut seq)
        .returning(move |_| Ok(ret_1.clone()));

    let content_2_b = scan_result_2.advertising_content.clone();
    let ret_2 = decoded_result_2.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2_b)
        .times(1)
        .in_sequence(&mut seq)
        .returning(move |_| Ok(ret_2.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    // ACT & ASSERT (Discover both - should be empty)
    assert!(tracker.device_info_discovered(ScanId(1), scan_result_1).is_none());
    assert!(tracker.device_info_discovered(ScanId(2), scan_result_2).is_none());
    assert!(rx.borrow().is_empty());

    // ACT (Refresh)
    tracker.discovery_credential_refresh();

    // ASSERT
    // Final state should still be empty because OnLost cancels Decoded during refresh
    assert!(rx.borrow().is_empty());
}

#[test]
fn test_discovery_time_stability_and_dedupe() {
    init_logging();

    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let stable_id = DeviceUniqueId::Stable(test_stable_id_1);
    let test_broadcast_session_id = identity_manager::types::BroadcastSessionId::new([1; 5]);
    let public_id = DeviceUniqueId::Public(test_broadcast_session_id);

    // Public scan (T0) on BLE
    let mut public_scan = new_scan_result(ScanMedium::Ble);
    public_scan.advertising_content = vec![1].into();
    let public_decoded = DecodingResult::Decoded {
        device_unique_id: public_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: new_decoded_info("public_name".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Stable scan (T1) on BLE
    let mut stable_scan = new_scan_result(ScanMedium::Ble);
    stable_scan.advertising_content = vec![2].into();
    let stable_decoded = DecodingResult::Decoded {
        device_unique_id: stable_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("private_name".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Stable scan 2 (T2) on Mdns
    let mut stable_scan_2 = new_scan_result(ScanMedium::Mdns);
    stable_scan_2.advertising_content = vec![3].into();
    let stable_decoded_2 = DecodingResult::Decoded {
        device_unique_id: stable_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("private_name_mdns".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();

    // Mock decode for public
    let returned_public = public_decoded.clone();
    let public_content = public_scan.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *public_content)
        .returning(move |_| Ok(returned_public.clone()));

    // Mock decode for stable
    let returned_stable = stable_decoded.clone();
    let stable_content = stable_scan.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *stable_content)
        .returning(move |_| Ok(returned_stable.clone()));

    // Mock decode for stable 2
    let returned_stable_2 = stable_decoded_2.clone();
    let stable_content_2 = stable_scan_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *stable_content_2)
        .returning(move |_| Ok(returned_stable_2.clone()));

    // Mock dedupe check
    let _ = mock_codec
        .expect_is_the_same_device()
        .withf(move |&s_id, &hint| s_id == test_stable_id_1 && hint == test_broadcast_session_id)
        .returning(|_, _| true);

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    // 1. Discover public device at T0 (BLE)
    let t0 = std::time::Instant::now();
    assert!(tracker.device_info_discovered(ScanId(1), public_scan).is_none());

    let t0_discovered = {
        let device_map = rx.borrow();
        assert_eq!(device_map.len(), 1);
        let time = device_map.get(&public_id).unwrap().discovery_time;
        assert!(time >= t0);
        time
    };

    // Advance time
    std::thread::sleep(std::time::Duration::from_millis(10));
    let t1 = std::time::Instant::now();
    assert!(t0_discovered < t1);

    // 2. Discover stable device at T1 (BLE, should trigger dedupe and merge)
    assert!(tracker.device_info_discovered(ScanId(2), stable_scan).is_none());

    // Assert: only stable device exists, and its discovery time is still t0_discovered
    {
        let device_map = rx.borrow();
        assert_eq!(device_map.len(), 1);
        assert!(device_map.contains_key(&stable_id));
        assert_eq!(device_map.get(&stable_id).unwrap().discovery_time, t0_discovered);
    }

    // Advance time
    std::thread::sleep(std::time::Duration::from_millis(10));

    // 3. Receive another scan for stable device (Mdns, simulating update, should not change time)
    assert!(tracker.device_info_discovered(ScanId(3), stable_scan_2).is_none());
    {
        let device_map = rx.borrow();
        assert_eq!(device_map.len(), 1);
        assert_eq!(device_map.get(&stable_id).unwrap().discovery_time, t0_discovered);
    }

    // 4. Lose the T0 event (ScanId 1, BLE public) - partial loss
    tracker.device_info_lost(ScanId(1));
    {
        let device_map = rx.borrow();
        assert_eq!(device_map.len(), 1);
        assert!(device_map.contains_key(&stable_id));
        // Should STILL be T0 because the device is still active via ScanId 2 (BLE stable) and ScanId 3 (Mdns stable)
        assert_eq!(device_map.get(&stable_id).unwrap().discovery_time, t0_discovered);
    }

    // Lose ScanId 3 as well (Mdns stable, still active via ScanId 2 (BLE stable))
    tracker.device_info_lost(ScanId(3));
    {
        let device_map = rx.borrow();
        assert_eq!(device_map.len(), 1);
        assert_eq!(device_map.get(&stable_id).unwrap().discovery_time, t0_discovered);
    }

    // 5. Lose the T1 event (ScanId 2, BLE stable) - full loss
    tracker.device_info_lost(ScanId(2));
    {
        let device_map = rx.borrow();
        assert!(device_map.is_empty());
    }
}

#[tokio::test]
async fn test_credential_refresh_sharing_discovery_time() {
    init_logging();

    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let old_id = DeviceUniqueId::Stable(test_stable_id_1);
    let test_stable_id_2 = StableDeviceId::new(2u128.to_be_bytes());
    let new_id = DeviceUniqueId::Stable(test_stable_id_2);

    // Scan result 1: BLE, has undecrypted sections
    let mut scan_1 = new_scan_result(ScanMedium::Ble);
    scan_1.advertising_content = vec![1].into();
    let decoded_1_initial = DecodingResult::Decoded {
        device_unique_id: old_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("device_ble".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: true, // RETRY
    };
    let decoded_1_refresh = DecodingResult::Decoded {
        device_unique_id: new_id.clone(), // Changes ID
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("device_ble_decrypted".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Scan result 2: Mdns, fully decrypted
    use crate::medium::ScannedConnectionInfo;
    use std::net::{IpAddr, Ipv4Addr};
    let mut scan_2 = new_scan_result(ScanMedium::Mdns);
    scan_2.scanned_connection_info = Some(ScannedConnectionInfo::MdnsUdp {
        ip_addr: IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
        port: 8080,
    });
    scan_2.advertising_content = vec![2].into();
    let decoded_2 = DecodingResult::Decoded {
        device_unique_id: old_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("device_mdns".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false, // NO RETRY
    };

    let mut mock_codec = MockCodec::new();
    let mut seq = mockall::Sequence::new();

    // 1. Initial decode scan 1
    let content_1 = scan_1.advertising_content.clone();
    let ret_1_initial = decoded_1_initial.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |c| c == *content_1)
        .times(1)
        .in_sequence(&mut seq)
        .returning(move |_| Ok(ret_1_initial.clone()));

    // 2. Initial decode scan 2
    let content_2 = scan_2.advertising_content.clone();
    let ret_2 = decoded_2.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |c| c == *content_2)
        .times(1)
        .in_sequence(&mut seq)
        .returning(move |_| Ok(ret_2.clone()));

    // 3. Refresh decode scan 1 (retry)
    let content_1_retry = scan_1.advertising_content.clone();
    let ret_1_refresh = decoded_1_refresh.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |c| c == *content_1_retry)
        .times(1)
        .in_sequence(&mut seq)
        .returning(move |_| Ok(ret_1_refresh.clone()));

    // Mock dedupe check (return false to keep them separate)
    let _ = mock_codec.expect_is_the_same_device().returning(|_, _| false);

    // Mock validity check for refresh (always valid for simplicity)
    let _ = mock_codec.expect_is_decoded_device_valid().returning(|_| true);

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // Discover both
    let t0 = std::time::Instant::now();
    assert!(tracker.device_info_discovered(ScanId(1), scan_1).is_none());
    rx.changed().await.unwrap();
    assert!(tracker.device_info_discovered(ScanId(2), scan_2).is_none());
    rx.changed().await.unwrap();

    let t0_discovered = {
        let device_map = rx.borrow();
        assert_eq!(device_map.len(), 1);
        device_map.get(&old_id).unwrap().discovery_time
    };
    assert!(t0_discovered >= t0);

    // Advance time
    std::thread::sleep(std::time::Duration::from_millis(10));

    // Trigger refresh
    tracker.discovery_credential_refresh();
    rx.changed().await.unwrap();

    // Assert: We should now have BOTH old_id and new_id, and BOTH should have t0_discovered
    {
        let device_map = rx.borrow();
        assert_eq!(device_map.len(), 2);

        assert!(device_map.contains_key(&old_id));
        assert_eq!(device_map.get(&old_id).unwrap().discovery_time, t0_discovered);

        assert!(device_map.contains_key(&new_id));
        assert_eq!(device_map.get(&new_id).unwrap().discovery_time, t0_discovered);
    }
}

#[tokio::test]
async fn test_dedupe_links_temp_id_and_public_id_advertisements() {
    init_logging();
    // ARRANGE
    let test_identity_handle_1 = IdentityHandle::new_with_domain(
        1,
        VisibilityScope::Contacts,
        identity_manager::types::CredentialDomain::Temporary,
        false,
    );
    let test_broadcast_session_id = identity_manager::types::BroadcastSessionId::new([1; 5]);

    // TempId advertisement (representing V2 encrypted fixed format)
    let mut temp_scan = new_scan_result(ScanMedium::Ble);
    temp_scan.advertising_content = vec![1].into();
    let temp_id = DeviceUniqueId::TempId(TempDeviceId::new([100u8; 16]));
    let mut service_info_temp = HashMap::new();
    let _ = service_info_temp.insert(ServiceId::new(8), None);

    let temp_decoded = DecodingResult::Decoded {
        device_unique_id: temp_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("temp_name".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: service_info_temp,
        identity_handle: Some(test_identity_handle_1.clone()),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Encrypted advertisement returning Public ID (representing V2 encrypted extended format)
    let mut encrypted_scan = new_scan_result(ScanMedium::Ble);
    encrypted_scan.advertising_content = vec![2].into();
    let public_id = DeviceUniqueId::Public(test_broadcast_session_id);
    let mut service_info_encrypted = HashMap::new();
    let _ = service_info_encrypted.insert(ServiceId::new(9), None);

    let encrypted_decoded = DecodingResult::Decoded {
        device_unique_id: public_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: new_decoded_info("encrypted_name".to_string()),
        connectivity_config: ConnectivityConfig::default(),
        service_info: service_info_encrypted,
        identity_handle: Some(test_identity_handle_1.clone()),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();

    let returned_temp = temp_decoded.clone();
    let temp_content = temp_scan.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *temp_content)
        .returning(move |_| Ok(returned_temp.clone()));

    let returned_encrypted = encrypted_decoded.clone();
    let encrypted_content = encrypted_scan.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *encrypted_content)
        .returning(move |_| Ok(returned_encrypted.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT & ASSERT (1. Discover TempId device)
    assert!(tracker.device_info_discovered(ScanId(1), temp_scan).is_none());
    rx.changed().await.unwrap();
    assert_eq!(rx.borrow().len(), 1);
    assert!(rx.borrow().contains_key(&temp_id));

    // ACT & ASSERT (2. Discover Encrypted device with same temp handle)
    assert!(tracker.device_info_discovered(ScanId(2), encrypted_scan).is_none());
    rx.changed().await.unwrap();

    // Assert that there is still only one device, but now under the public ID (after deduplication), with merged properties.
    let device_map = rx.borrow();
    assert_eq!(device_map.len(), 1);
    assert!(device_map.contains_key(&public_id));
    let device_info = device_map.get(&public_id).unwrap();
    let properties = device_info.device_properties.as_ref().unwrap();
    // Should have services from both
    assert_eq!(properties.service_id_specific_info_mapping.len(), 2);
    assert!(properties.service_id_specific_info_mapping.contains_key(&ServiceId::new(8)));
    assert!(properties.service_id_specific_info_mapping.contains_key(&ServiceId::new(9)));
}

#[tokio::test]
async fn test_merge_device_properties_fallback_ignores_placeholder() {
    init_logging();
    // ARRANGE
    let test_identity_handle_1 = IdentityHandle::new_with_domain(
        1,
        VisibilityScope::Contacts,
        identity_manager::types::CredentialDomain::Temporary,
        false,
    );
    let test_broadcast_session_id = identity_manager::types::BroadcastSessionId::new([1; 5]);
    let device_id = DeviceUniqueId::Public(test_broadcast_session_id);

    // Advertisement 1: Temp credential (placeholder name, not truncated)
    let mut scan_1 = new_scan_result(ScanMedium::Ble);
    scan_1.advertising_content = vec![1].into();
    let decoded_1 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Contacts,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new(TEMP_CREDENTIAL_DEFAULT_DEVICE_NAME.to_string(), false),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: Some(test_identity_handle_1),
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Advertisement 2: Public (truncated real name)
    let mut scan_2 = new_scan_result(ScanMedium::Ble);
    scan_2.advertising_content = vec![2].into();
    let decoded_2 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new("Real Nam...".to_string(), true), // Truncated!
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1)
        .returning(move |_| Ok(returned_1.clone()));

    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2)
        .returning(move |_| Ok(returned_2.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT
    assert!(tracker.device_info_discovered(ScanId(1), scan_1).is_none());
    rx.changed().await.unwrap();
    assert!(tracker.device_info_discovered(ScanId(2), scan_2).is_none());
    rx.changed().await.unwrap();

    // ASSERT
    let device_map = rx.borrow();
    assert_eq!(device_map.len(), 1);
    let device_info = device_map.get(&device_id).unwrap();
    let properties = device_info.device_properties.as_ref().unwrap();

    // The merged properties should use the truncated real name, not the placeholder
    assert_eq!(properties.device_name, "Real Nam...");
    assert!(properties.is_device_name_truncated);
}

#[tokio::test]
async fn test_name_preservation_full_to_truncated() {
    init_logging();
    let device_id =
        DeviceUniqueId::Public(identity_manager::types::BroadcastSessionId::new([1; 5]));

    // 1. Advertisement 1: Full Name ("Sarah's Phone", not truncated)
    let mut scan_1 = new_scan_result(ScanMedium::Mdns);
    scan_1.advertising_content = vec![1].into();
    let decoded_1 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new("Sarah's Phone".to_string(), false),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // 2. Advertisement 2: Truncated Name ("Sarah's Ph...", truncated)
    let mut scan_2 = new_scan_result(ScanMedium::Ble);
    scan_2.advertising_content = vec![2].into();
    let decoded_2 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new("Sarah's Ph...".to_string(), true),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1)
        .returning(move |_| Ok(returned_1.clone()));

    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2)
        .returning(move |_| Ok(returned_2.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    assert!(tracker.device_info_discovered(ScanId(1), scan_1).is_none());
    assert_eq!(
        rx.borrow().get(&device_id).unwrap().device_properties.as_ref().unwrap().device_name,
        "Sarah's Phone"
    );

    assert!(tracker.device_info_discovered(ScanId(2), scan_2).is_none());
    assert_eq!(
        rx.borrow().get(&device_id).unwrap().device_properties.as_ref().unwrap().device_name,
        "Sarah's Phone"
    );

    // Lose Advertisement 1 (Full). Only truncated advertisement remains.
    tracker.device_info_lost(ScanId(1));
    // Name must still be "Sarah's Phone" due to preservation
    assert_eq!(
        rx.borrow().get(&device_id).unwrap().device_properties.as_ref().unwrap().device_name,
        "Sarah's Phone"
    );
}

#[tokio::test]
async fn test_name_preservation_does_not_mix_different_ids() {
    init_logging();
    let device_a = DeviceUniqueId::Public(identity_manager::types::BroadcastSessionId::new([1; 5]));
    let device_b = DeviceUniqueId::Public(identity_manager::types::BroadcastSessionId::new([2; 5]));

    // Advertisement 1 (Device A): Full Name ("Sarah's Phone", not truncated)
    let mut scan_a = new_scan_result(ScanMedium::Ble);
    scan_a.advertising_content = vec![1].into();
    let decoded_a = DecodingResult::Decoded {
        device_unique_id: device_a.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new("Sarah's Phone".to_string(), false),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Advertisement 2 (Device B): Similar but Truncated Name ("Sarah's Ph...", truncated)
    let mut scan_b = new_scan_result(ScanMedium::Ble);
    scan_b.advertising_content = vec![2].into();
    let decoded_b = DecodingResult::Decoded {
        device_unique_id: device_b.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new("Sarah's Ph...".to_string(), true),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let returned_a = decoded_a.clone();
    let content_a = scan_a.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_a)
        .returning(move |_| Ok(returned_a.clone()));

    let returned_b = decoded_b.clone();
    let content_b = scan_b.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_b)
        .returning(move |_| Ok(returned_b.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    assert!(tracker.device_info_discovered(ScanId(1), scan_a).is_none());
    assert!(tracker.device_info_discovered(ScanId(2), scan_b).is_none());

    let map = rx.borrow();
    // Device A has "Sarah's Phone"
    assert_eq!(
        map.get(&device_a).unwrap().device_properties.as_ref().unwrap().device_name,
        "Sarah's Phone"
    );
    // Device B MUST NOT inherit Device A's name and should remain truncated
    assert_eq!(
        map.get(&device_b).unwrap().device_properties.as_ref().unwrap().device_name,
        "Sarah's Ph..."
    );
    assert!(
        map.get(&device_b).unwrap().device_properties.as_ref().unwrap().is_device_name_truncated
    );
}

#[tokio::test]
async fn test_name_preservation_ignores_placeholder() {
    init_logging();
    let device_id =
        DeviceUniqueId::Public(identity_manager::types::BroadcastSessionId::new([1; 5]));

    let mut scan_1 = new_scan_result(ScanMedium::Mdns);
    scan_1.advertising_content = vec![1].into();
    let decoded_1 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new(TEMP_CREDENTIAL_DEFAULT_DEVICE_NAME.to_string(), false),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut scan_2 = new_scan_result(ScanMedium::Ble);
    scan_2.advertising_content = vec![2].into();
    let decoded_2 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new("Sarah's Ph...".to_string(), true),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1)
        .returning(move |_| Ok(returned_1.clone()));

    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2)
        .returning(move |_| Ok(returned_2.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    assert!(tracker.device_info_discovered(ScanId(1), scan_1).is_none());

    assert!(tracker.device_info_discovered(ScanId(2), scan_2).is_none());
    // Placeholder should be overridden by real truncated name
    assert_eq!(
        rx.borrow().get(&device_id).unwrap().device_properties.as_ref().unwrap().device_name,
        "Sarah's Ph..."
    );

    tracker.device_info_lost(ScanId(2));
    // Reverts to placeholder once the real name advertisement is lost
    assert_eq!(
        rx.borrow().get(&device_id).unwrap().device_properties.as_ref().unwrap().device_name,
        TEMP_CREDENTIAL_DEFAULT_DEVICE_NAME
    );
}

#[tokio::test]
async fn test_name_updates_on_new_full_name() {
    init_logging();
    let device_id =
        DeviceUniqueId::Public(identity_manager::types::BroadcastSessionId::new([1; 5]));

    let mut scan_1 = new_scan_result(ScanMedium::Ble);
    scan_1.advertising_content = vec![1].into();
    let decoded_1 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new("Sarah's Phone".to_string(), false),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut scan_2 = new_scan_result(ScanMedium::Ble);
    scan_2.advertising_content = vec![2].into();
    let decoded_2 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new("John's Phone".to_string(), false),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1)
        .returning(move |_| Ok(returned_1.clone()));

    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2)
        .returning(move |_| Ok(returned_2.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    assert!(tracker.device_info_discovered(ScanId(1), scan_1).is_none());

    assert!(tracker.device_info_discovered(ScanId(2), scan_2).is_none());
    assert_eq!(
        rx.borrow().get(&device_id).unwrap().device_properties.as_ref().unwrap().device_name,
        "John's Phone"
    );
}

#[tokio::test]
async fn test_name_updates_on_new_truncated_name() {
    init_logging();
    let device_id =
        DeviceUniqueId::Public(identity_manager::types::BroadcastSessionId::new([1; 5]));

    let mut scan_1 = new_scan_result(ScanMedium::Ble);
    scan_1.advertising_content = vec![1].into();
    let decoded_1 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new("Sarah's Ph...".to_string(), true),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut scan_2 = new_scan_result(ScanMedium::Ble);
    scan_2.advertising_content = vec![2].into();
    let decoded_2 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        visibility_scope: VisibilityScope::Everyone,
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new("John's Pho...".to_string(), true),
            device_image_url: None,
            device_type: DeviceType::Phone,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let mut mock_codec = MockCodec::new();
    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1)
        .returning(move |_| Ok(returned_1.clone()));

    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2)
        .returning(move |_| Ok(returned_2.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    assert!(tracker.device_info_discovered(ScanId(1), scan_1).is_none());

    assert!(tracker.device_info_discovered(ScanId(2), scan_2).is_none());
    assert_eq!(
        rx.borrow().get(&device_id).unwrap().device_properties.as_ref().unwrap().device_name,
        "John's Pho..."
    );
}

#[test]
fn test_truncated_then_full_identity_merge() {
    let stable_id = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(stable_id);
    let long_name = "Sarah's Phone";
    let truncated_name = "Sarah's Ph...";

    let mut mock_codec = MockCodec::new();

    // Scan 1: Legacy advertisement (truncated name)
    let mut scan_1 = new_scan_result(ScanMedium::Ble);
    scan_1.advertising_content = Arc::new(vec![1, 2, 3]);

    let decoded_1 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new(truncated_name.to_string(), true),
            device_type: DeviceType::Phone,
            device_image_url: None,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: Some(IdentityHandle::new(
            1,
            ProviderName::default(),
            VisibilityScope::Contacts,
        )),
        visibility_scope: VisibilityScope::Contacts,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Scan 2: Extended advertisement (full name)
    let mut scan_2 = new_scan_result(ScanMedium::Ble);
    scan_2.advertising_content = Arc::new(vec![4, 5, 6]);

    let decoded_2 = DecodingResult::Decoded {
        device_unique_id: device_id.clone(),
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new(long_name.to_string(), false),
            device_type: DeviceType::Phone,
            device_image_url: None,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: Some(IdentityHandle::new(
            1,
            ProviderName::default(),
            VisibilityScope::Contacts,
        )),
        visibility_scope: VisibilityScope::Contacts,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1)
        .returning(move |_| Ok(returned_1.clone()));

    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2)
        .returning(move |_| Ok(returned_2.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    // Discover legacy (truncated) first
    assert!(tracker.device_info_discovered(ScanId(2), scan_1).is_none());
    assert_eq!(
        rx.borrow().get(&device_id).unwrap().device_properties.as_ref().unwrap().device_name,
        truncated_name
    );

    // Discover extended (full) second
    assert!(tracker.device_info_discovered(ScanId(1), scan_2).is_none());
    // It should update to full name
    assert_eq!(
        rx.borrow().get(&device_id).unwrap().device_properties.as_ref().unwrap().device_name,
        long_name
    );
}

#[test]
fn test_mixed_identity_truncated_and_public_full_merge() {
    let stable_id = StableDeviceId::new(1u128.to_be_bytes());
    let stable_device_unique_id = DeviceUniqueId::Stable(stable_id);
    let session_id = identity_manager::types::BroadcastSessionId::new([1; 5]);
    let public_device_unique_id = DeviceUniqueId::Public(session_id);
    let long_name = "Sarah's Phone";
    let truncated_name = "Sarah's Ph...";

    let mut mock_codec = MockCodec::new();

    // Scan 1: BLE Legacy advertisement (Contacts/Identity, truncated name)
    let mut scan_1 = new_scan_result(ScanMedium::Ble);
    scan_1.advertising_content = Arc::new(vec![1, 2, 3]);

    let decoded_1 = DecodingResult::Decoded {
        device_unique_id: stable_device_unique_id.clone(),
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new(truncated_name.to_string(), true),
            device_type: DeviceType::Phone,
            device_image_url: None,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: Some(IdentityHandle::new(
            1,
            ProviderName::default(),
            VisibilityScope::Contacts,
        )),
        visibility_scope: VisibilityScope::Contacts,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    // Scan 2: MDNS Extended advertisement (Everyone/Public, full name)
    let mut scan_2 = new_scan_result(ScanMedium::Mdns);
    scan_2.advertising_content = Arc::new(vec![4, 5, 6]);

    let decoded_2 = DecodingResult::Decoded {
        device_unique_id: public_device_unique_id.clone(),
        decoded_device_info: DecodedDeviceInfo {
            device_name: DeviceName::new(long_name.to_string(), false),
            device_type: DeviceType::Phone,
            device_image_url: None,
        },
        connectivity_config: ConnectivityConfig::default(),
        service_info: HashMap::new(),
        identity_handle: None,
        visibility_scope: VisibilityScope::Everyone,
        lost_visibilities: HashSet::new(),
        has_undecrypted_sections: false,
    };

    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_1)
        .returning(move |_| Ok(returned_1.clone()));

    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_2)
        .returning(move |_| Ok(returned_2.clone()));

    // Deduplication mock setup
    let stable_id_val = stable_id;
    let _ = mock_codec
        .expect_is_the_same_device()
        .withf(move |&id, &sid| id == stable_id_val && sid == session_id)
        .returning(move |_, _| true);

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    // Discover legacy (truncated) first
    assert!(tracker.device_info_discovered(ScanId(1), scan_1).is_none());
    assert_eq!(
        rx.borrow()
            .get(&stable_device_unique_id)
            .unwrap()
            .device_properties
            .as_ref()
            .unwrap()
            .device_name,
        truncated_name
    );

    // Discover extended (full) second (on Mdns, so they coexist)
    assert!(tracker.device_info_discovered(ScanId(2), scan_2).is_none());

    // They should deduplicate to stable_device_unique_id
    assert!(rx.borrow().contains_key(&stable_device_unique_id));

    // It should update to full name
    assert_eq!(
        rx.borrow()
            .get(&stable_device_unique_id)
            .unwrap()
            .device_properties
            .as_ref()
            .unwrap()
            .device_name,
        long_name
    );
}
