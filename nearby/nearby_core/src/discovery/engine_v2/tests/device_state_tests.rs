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
use crate::discovery::engine_v2::device_state::{DeviceStateTrackerV2, DiscoveredEvent};
use crate::medium::{ContentTypeHint, ScanId, ScanMedium, ScanResult};
use identity_codec::api_v2::{ConnectivityConfig, DecodedDeviceInfo, DecodingResult, MockCodecV2};
use identity_codec::types::DeviceUniqueId;
use identity_manager::types::{IdentityHandle, StableDeviceId};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use unified_protocol_common::{DeviceName, FormFactor, ProviderName, ServiceId, VisibilityScope};

fn new_scan_result(medium: ScanMedium) -> ScanResult {
    ScanResult {
        medium,
        scanned_connection_info: None,
        advertising_content: Default::default(),
        content_type_hint: ContentTypeHint::Up,
    }
}

fn new_decoded_info(device_name: String) -> DecodedDeviceInfo {
    DecodedDeviceInfo {
        device_name: DeviceName::new(device_name, false),
        device_image_url: None,
        form_factor: FormFactor::Phone,
    }
}

#[test]
fn test_new_tracker_is_empty() {
    let mock_codec = Arc::new(MockCodecV2::new());
    let tracker = DeviceStateTrackerV2::new(mock_codec);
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

    let mut mock_codec = MockCodecV2::new();
    let returned_decoded_result = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_to_compare)
        .returning(move |_| Ok(returned_decoded_result.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTrackerV2::new(mock_codec);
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

    let mut mock_codec = MockCodecV2::new();
    let returned_decoded_result = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_to_compare)
        .returning(move |_| Ok(returned_decoded_result.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTrackerV2::new(mock_codec);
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

    let mut mock_codec = MockCodecV2::new();
    let returned_decoded_result = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    let _ = mock_codec
        .expect_decode()
        .withf(move |content| content == *content_to_compare)
        .returning(move |_| Ok(returned_decoded_result.clone()));

    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTrackerV2::new(mock_codec);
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

    let mut mock_codec = MockCodecV2::new();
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
    let mut tracker = DeviceStateTrackerV2::new(mock_codec);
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

    let mut mock_codec = MockCodecV2::new();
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
    let mut tracker = DeviceStateTrackerV2::new(mock_codec);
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

    let mut mock_codec = MockCodecV2::new();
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
    let mut tracker = DeviceStateTrackerV2::new(mock_codec);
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

    let mut mock_codec = MockCodecV2::new();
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
    let mut tracker = DeviceStateTrackerV2::new(mock_codec);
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

    let mut mock_codec = MockCodecV2::new();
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
    let mut tracker = DeviceStateTrackerV2::new(mock_codec);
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

    let mut mock_codec = MockCodecV2::new();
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
    let mut tracker = DeviceStateTrackerV2::new(mock_codec);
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

    let mut mock_codec = MockCodecV2::new();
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
    let mut tracker = DeviceStateTrackerV2::new(mock_codec);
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
