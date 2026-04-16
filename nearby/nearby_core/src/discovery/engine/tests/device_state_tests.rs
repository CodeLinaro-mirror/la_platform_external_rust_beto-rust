// Copyright 2024 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::discovery::engine::device_state::DeviceStateTracker;
use crate::discovery::fast_init_adv::DiscoveryType;
use crate::medium::{
    ConnectionInfo, ContentTypeHint, ScanId, ScanMedium, ScanResult, ScannedConnectionInfo,
};
use crate::DataElement;
use ble::api::BleResult as BleApiResult;
use common::data_elements::{CoreDataElement, ServiceId};
use identity_codec::api::MockCodec;
use identity_codec::types::{DecodedDeviceInfo, DecodedResult, DeviceUniqueId};
use identity_common::definitions::{FormFactor, ProviderName, VisibilityLevel, VisibilityScope};
use identity_manager::types::{BroadcastSessionId, IdentityHandle, StableDeviceId};

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

// Test factory for ScanResult
fn new_scan_result(medium: ScanMedium, scanned_info: Option<ScannedConnectionInfo>) -> ScanResult {
    ScanResult {
        medium,
        scanned_connection_info: scanned_info,
        advertising_content: Default::default(),
        content_type_hint: ContentTypeHint::Up,
    }
}

// Test factory for DecodedDeviceInfo
fn new_decoded_info(
    visibility: VisibilityScope,
    identity_handle: Option<IdentityHandle>,
    device_name: String,
    service_ids: Vec<ServiceId>,
) -> DecodedDeviceInfo {
    DecodedDeviceInfo {
        visibility_scope: visibility,
        identity_handle,
        device_name,
        is_name_truncated: false,
        device_image_url: None,
        form_factor: FormFactor::Phone,
        data_elements: vec![CoreDataElement::ServiceIds(service_ids.to_vec())],
    }
}

// Test factory for DecodedResult::V1
fn new_decoded_result_v1(
    device_id: DeviceUniqueId,
    infos: Vec<DecodedDeviceInfo>,
) -> DecodedResult {
    DecodedResult::V1 {
        device_unique_id: device_id,
        decoded_info_list: infos,
        invalid_sections_count: 0,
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
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityLevel::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());

    let mut scan_result = new_scan_result(ScanMedium::Ble, None);
    scan_result.advertising_content = vec![1].into(); // Unique content for mocking
    let decoded_info = new_decoded_info(
        VisibilityScope::SelfScope { provider: Some("test".to_string()) },
        Some(test_identity_handle_1),
        "test_device".to_string(),
        vec![ServiceId::from(8)],
    );
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let decoded_result = new_decoded_result_v1(device_id.clone(), vec![decoded_info]);

    let mut mock_codec = MockCodec::new();
    let returned_decoded_result = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |content, _| content == *content_to_compare)
        .returning(move |_, _| Ok(returned_decoded_result.clone()));
    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();
    assert!(rx.borrow_and_update().is_empty());

    // ACT
    let result = tracker.device_info_discovered(ScanId(1), scan_result);

    // ASSERT
    assert!(result.is_none()); // Standard adv should not return control data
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
fn test_discover_control_advertisement() {
    // ARRANGE
    let mut scan_result = new_scan_result(ScanMedium::Ble, None);
    scan_result.advertising_content = vec![0xCA, 0xFE].into(); // some unique content

    let control_data_elements = vec![CoreDataElement::DiscoveryType(DiscoveryType::Ambient)];
    let decoded_result = DecodedResult::Control { data_elements: control_data_elements.clone() };

    let mut mock_codec = MockCodec::new();
    let returned_decoded_result = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |content, _| content == *content_to_compare)
        .returning(move |_, _| Ok(returned_decoded_result.clone()));
    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let rx = tracker.subscribe();

    // ACT
    let result = tracker.device_info_discovered(ScanId(1), scan_result);

    // ASSERT
    // The tracker should return the control data elements
    assert_eq!(result, Some(control_data_elements));

    // The device state should not change
    assert!(rx.borrow().is_empty());
}

#[tokio::test]
async fn test_lose_discovered_device() {
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityLevel::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());

    let mut scan_result = new_scan_result(ScanMedium::Ble, None);
    scan_result.advertising_content = vec![1].into();
    let decoded_info = new_decoded_info(
        VisibilityScope::SelfScope { provider: Some("test".to_string()) },
        Some(test_identity_handle_1),
        "test_device".to_string(),
        vec![ServiceId::from(8)],
    );
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let decoded_result = new_decoded_result_v1(device_id.clone(), vec![decoded_info]);

    let mut mock_codec = MockCodec::new();
    mock_codec.expect_is_the_same_device().returning(|_, _| false);
    let returned_decoded_result = decoded_result.clone();
    let content_to_compare = scan_result.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |content, _| content == *content_to_compare)
        .returning(move |_, _| Ok(returned_decoded_result.clone()));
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
    // ARRANGE
    let device_id = DeviceUniqueId::Public(BroadcastSessionId::new([1, 2, 3, 4, 5]));

    // Public advertisement 1
    let mut public_scan_result = new_scan_result(ScanMedium::Ble, None);
    public_scan_result.advertising_content = vec![1].into();
    let public_info = new_decoded_info(
        VisibilityScope::Public,
        None,
        "public 1".to_string(),
        vec![ServiceId::from(9)],
    );
    let public_decoded_result = new_decoded_result_v1(device_id.clone(), vec![public_info]);

    // Public advertisement 2
    let mut instant_on_lost_scan_result = new_scan_result(ScanMedium::Ble, None);
    instant_on_lost_scan_result.advertising_content = vec![2].into();
    let instant_on_lost_info =
        new_decoded_info(VisibilityScope::Public, None, "public 1".to_string(), vec![]);
    let instant_on_lost_decoded_result =
        new_decoded_result_v1(device_id.clone(), vec![instant_on_lost_info]);

    let mut mock_codec = MockCodec::new();
    let returned_public = public_decoded_result.clone();
    let public_content = public_scan_result.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |content, _| content == *public_content)
        .returning(move |_, _| Ok(returned_public.clone()));
    let returned_instant_on_lost = instant_on_lost_decoded_result.clone();
    let instant_on_lost_content = instant_on_lost_scan_result.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |content, _| content == *instant_on_lost_content)
        .returning(move |_, _| Ok(returned_instant_on_lost.clone()));
    let mock_codec = Arc::new(mock_codec);
    let mut tracker = DeviceStateTracker::new(mock_codec);
    let mut rx = tracker.subscribe();

    // ACT & ASSERT (Discover public adv)
    assert!(tracker.device_info_discovered(ScanId(1), public_scan_result).is_none());
    rx.changed().await.unwrap();
    assert_eq!(rx.borrow().len(), 1);
    assert_eq!(tracker.get_device_id(ScanId(1)), Some(device_id.clone()));

    // ACT & ASSERT (Discover instant on-lost adv for the same device,
    // which should instantly replace the previous one)
    assert!(tracker.device_info_discovered(ScanId(2), instant_on_lost_scan_result).is_none());
    rx.changed().await.unwrap();

    // The map should be empty now since instant on-lost adv doesn't contain any services.
    let device_map = rx.borrow();
    assert!(device_map.is_empty());
}

#[tokio::test]
async fn test_dedupe_links_public_and_private_advertisements() {
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityLevel::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let test_broadcast_session_id = BroadcastSessionId::new([1; 5]);

    // Private advertisement
    let mut private_scan = new_scan_result(ScanMedium::Ble, None);
    private_scan.advertising_content = vec![1].into();
    let private_info = new_decoded_info(
        VisibilityScope::SelfScope { provider: Some("test".to_string()) },
        Some(test_identity_handle_1),
        "private_name".to_string(),
        vec![ServiceId::from(8)],
    );
    let stable_id = DeviceUniqueId::Stable(test_stable_id_1);
    let private_decoded = new_decoded_result_v1(stable_id.clone(), vec![private_info]);

    // Public advertisement
    let mut public_scan = new_scan_result(ScanMedium::Ble, None);
    public_scan.advertising_content = vec![2].into();
    let public_info = new_decoded_info(
        VisibilityScope::Public,
        None,
        "public_name".to_string(),
        vec![ServiceId::from(9)],
    );
    let public_id = DeviceUniqueId::Public(test_broadcast_session_id);
    let public_decoded = new_decoded_result_v1(public_id, vec![public_info]);

    let mut mock_codec = MockCodec::new();
    mock_codec
        .expect_is_the_same_device()
        .withf(move |&stable_id, &hint| {
            stable_id == test_stable_id_1 && hint == test_broadcast_session_id
        })
        .returning(|_, _| true);
    let returned_private = private_decoded.clone();
    let private_content = private_scan.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |content, _| content == *private_content)
        .returning(move |_, _| Ok(returned_private.clone()));
    let returned_public = public_decoded.clone();
    let public_content = public_scan.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |content, _| content == *public_content)
        .returning(move |_, _| Ok(returned_public.clone()));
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
    assert_eq!(properties.service_id_de_capability_mapping.len(), 2);
    assert!(properties.service_id_de_capability_mapping.contains_key(&ServiceId::from(8)));
    assert!(properties.service_id_de_capability_mapping.contains_key(&ServiceId::from(9)));
}

#[tokio::test]
async fn test_merge_properties_from_multiple_advertisements() {
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityLevel::SelfScope);
    let test_identity_handle_2 =
        IdentityHandle::new(2, ProviderName::default(), VisibilityLevel::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);

    // Adv 1: BLE GATT, Active Unlock
    let ble_gatt_id = BleApiResult::get_default().identifier;
    let mut scan_1 = new_scan_result(
        ScanMedium::Ble,
        Some(ScannedConnectionInfo::Ble { identifier: ble_gatt_id }),
    );
    scan_1.advertising_content = vec![1].into();
    let info_1 = new_decoded_info(
        VisibilityScope::SelfScope { provider: Some("test".to_string()) },
        Some(test_identity_handle_1),
        "device".to_string(),
        vec![ServiceId::from(8)],
    );
    let decoded_1 = new_decoded_result_v1(device_id.clone(), vec![info_1]);

    // Adv 2: IP, QuickShare, different visibility scope
    let mut scan_2 = new_scan_result(
        ScanMedium::Mdns,
        Some(ScannedConnectionInfo::MdnsUdp {
            ip_addr: IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
            port: 8080,
        }),
    );
    scan_2.advertising_content = vec![2].into();
    let info_2 = new_decoded_info(
        VisibilityScope::SelfScope { provider: Some("test2".to_string()) },
        Some(test_identity_handle_2),
        "device".to_string(),
        vec![ServiceId::from(9)],
    );
    let decoded_2 = new_decoded_result_v1(device_id.clone(), vec![info_2]);

    let mut mock_codec = MockCodec::new();
    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |content, _| content == *content_1)
        .returning(move |_, _| Ok(returned_1.clone()));
    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |content, _| content == *content_2)
        .returning(move |_, _| Ok(returned_2.clone()));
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
    assert_eq!(props.service_id_de_capability_mapping.len(), 2);
    assert!(props.service_id_de_capability_mapping.contains_key(&ServiceId::from(8)));
    assert!(props.service_id_de_capability_mapping.contains_key(&ServiceId::from(9)));
    assert_eq!(props.identity_handle_map.len(), 2); // Both identity handles should be present
}

#[tokio::test]
async fn test_credential_refresh_removes_invalid_advertisements() {
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityLevel::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());

    let mut scan_result = new_scan_result(ScanMedium::Ble, None);
    scan_result.advertising_content = vec![1].into();
    let decoded_info = new_decoded_info(
        VisibilityScope::SelfScope { provider: Some("test".to_string()) },
        Some(test_identity_handle_1.clone()),
        "test_device".to_string(),
        vec![ServiceId::from(8)],
    );
    let device_id = DeviceUniqueId::Stable(test_stable_id_1);
    let decoded_result = new_decoded_result_v1(device_id.clone(), vec![decoded_info]);

    let mut mock_codec = MockCodec::new();
    // Mock the handle becoming invalid after the refresh.
    mock_codec
        .expect_is_decoded_device_valid()
        .withf(move |handle| handle == &test_identity_handle_1)
        .returning(|_| false);
    let returned_decoded = decoded_result.clone();
    mock_codec.expect_decode_with_visibility().returning(move |_, _| Ok(returned_decoded.clone()));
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
    // ARRANGE
    let test_identity_handle_1 =
        IdentityHandle::new(1, ProviderName::default(), VisibilityLevel::SelfScope);
    let test_stable_id_1 = StableDeviceId::new(1u128.to_be_bytes());
    let test_stable_id_2 = StableDeviceId::new(2u128.to_be_bytes());

    // Private advertisement (will remain valid)
    let mut scan_1 = new_scan_result(ScanMedium::Ble, None);
    scan_1.advertising_content = vec![1].into();
    let info_1 = new_decoded_info(
        VisibilityScope::SelfScope { provider: Some("test".to_string()) },
        Some(test_identity_handle_1.clone()),
        "private_device".to_string(),
        vec![ServiceId::from(8)],
    );
    let id_1 = DeviceUniqueId::Stable(test_stable_id_1);
    let decoded_1 = new_decoded_result_v1(id_1.clone(), vec![info_1]);

    // Public advertisement
    let mut scan_2 = new_scan_result(ScanMedium::Ble, None);
    scan_2.advertising_content = vec![2].into();
    let info_2 = new_decoded_info(
        VisibilityScope::Public,
        None,
        "public_device".to_string(),
        vec![ServiceId::from(9)],
    );
    let id_2 = DeviceUniqueId::Stable(test_stable_id_2);
    let decoded_2 = new_decoded_result_v1(id_2.clone(), vec![info_2]);

    let mut mock_codec = MockCodec::new();
    mock_codec
        .expect_is_decoded_device_valid()
        .withf(move |handle| handle == &test_identity_handle_1)
        .returning(|_| true); // handle remains valid
    let returned_1 = decoded_1.clone();
    let content_1 = scan_1.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |c, _| c == *content_1)
        .returning(move |_, _| Ok(returned_1.clone()));
    let returned_2 = decoded_2.clone();
    let content_2 = scan_2.advertising_content.clone();
    mock_codec
        .expect_decode_with_visibility()
        .withf(move |c, _| c == *content_2)
        .returning(move |_, _| Ok(returned_2.clone()));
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
    // Should be no change, so `changed()` will time out. We just check the final state.
    assert_eq!(rx.borrow().len(), 2);
    assert!(rx.borrow().contains_key(&id_1));
    assert!(rx.borrow().contains_key(&id_2));
}

#[test]
fn test_core_data_element_to_data_element_conversion() {
    assert_eq!(
        DataElement::try_from(&CoreDataElement::BleTxPower(10)).unwrap(),
        DataElement::TxPower(10)
    );
    let cast_id = [1; 32];
    assert_eq!(
        DataElement::try_from(&CoreDataElement::GoogleCastId(cast_id)).unwrap(),
        DataElement::GoogleCastId(cast_id)
    );
    assert_eq!(
        DataElement::try_from(&CoreDataElement::ContextSequenceNumber(5)).unwrap(),
        DataElement::ContextSequenceNumber(5)
    );

    // Internal DEs should not convert
    assert!(DataElement::try_from(&CoreDataElement::ServiceIds(vec![])).is_err());
    assert!(DataElement::try_from(&CoreDataElement::Capabilities(vec![])).is_err());
}
