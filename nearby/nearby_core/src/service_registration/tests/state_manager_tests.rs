// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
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

use crate::api::{ServiceId, VisibilityScope};
use crate::medium::{
    BroadcastMedium, BroadcastPriority, ConnectionServerId, ConnectionServerInfo,
    ConnectionServerType, MockMediumManager,
};
use crate::service_registration::engine::{BroadcastEngineStateManager, EngineActionV2};
use crate::service_registration::server_config::server_id;
use crate::service_registration::state_manager::StateManagerV2;
use crate::service_registration::wakeup_scan::WakeupScanState;
use crate::service_registration::ServiceInfo;
use crate::service_registration::TemporaryCredentialInfo;
use crate::system_state::ScreenState;
use identity_codec::api::{CredentialScope, MockCodec, SectionEncoding};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[test]
fn test_active_service_ids_notified_to_codec() {
    let mut mock_codec = MockCodec::new();
    let mut mock_medium = MockMediumManager::new();

    mock_medium.expect_supported_connection_server_types().return_const(vec![]);
    mock_medium.expect_supported_broadcast_mediums().return_const(vec![]);
    mock_medium.expect_is_wifi_aware_supported().return_const(false);

    let sid = ServiceId::from_u128(1);
    let expected_ids = HashSet::from([sid]);

    // Expect the codec to be notified of the active service ID.
    // First call (from on_screen_state_changed) with empty set.
    mock_codec
        .expect_set_active_service_ids()
        .with(mockall::predicate::eq(HashSet::new()))
        .return_const(())
        .once();
    // Second call (from update_requests) with expected IDs.
    mock_codec
        .expect_set_active_service_ids()
        .with(mockall::predicate::eq(expected_ids))
        .return_const(())
        .once();

    let mut sm = StateManagerV2::new(Arc::new(mock_codec), Arc::new(mock_medium));
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    let mut requests = HashMap::new();
    let _ = requests.insert(
        VisibilityScope::Everyone,
        vec![ServiceInfo { service_id: sid, service_specific_info: None }],
    );

    let _ = sm.update_broadcast_requests(requests, HashMap::new()).unwrap();
}

#[test]
fn test_screen_on_obeys_requests() {
    let mut mock_codec = MockCodec::new();
    let mut mock_medium = MockMediumManager::new();

    mock_medium
        .expect_supported_connection_server_types()
        .return_const(vec![ConnectionServerType::L2cap]);
    mock_medium
        .expect_supported_broadcast_mediums()
        .return_const(vec![BroadcastMedium::BleExtended]);
    mock_medium.expect_is_wifi_aware_supported().return_const(false);

    // Identity codec expectations for encoding
    mock_codec.expect_set_active_service_ids().returning(|_| ());
    mock_codec.expect_encode().returning(|_, _, _| {
        Ok(identity_codec::types::AdvertisementServiceData {
            data: vec![1, 2, 3],
            failed_sections: None,
        })
    });

    let mut sm = StateManagerV2::new(Arc::new(mock_codec), Arc::new(mock_medium));
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    // Screen is now on
    let mut requests = HashMap::new();
    let sid = ServiceId::from_u128(1);
    let _ = requests.insert(
        VisibilityScope::Everyone,
        vec![ServiceInfo { service_id: sid, service_specific_info: None }],
    );

    // First call should request connection servers
    let action = sm.update_broadcast_requests(requests, HashMap::new()).unwrap().unwrap();
    assert!(matches!(action, EngineActionV2::UpdateConnectionServer { .. }));

    // Mock server info update
    let mut server_info = HashMap::new();
    let id = server_id(ConnectionServerType::L2cap);
    let _ = server_info.insert(id, ConnectionServerInfo::L2cap { psm: 123 });
    let action = sm.on_server_info_changed(server_info).unwrap().unwrap();

    match action {
        EngineActionV2::UpdateBroadcast { priority, requests, .. } => {
            assert_eq!(priority, BroadcastPriority::Low);
            assert_eq!(requests.len(), 1);
            assert_eq!(requests.first().unwrap().medium, BroadcastMedium::BleExtended);
        }
        _ => panic!("Expected UpdateBroadcast"),
    }
}

#[test]
fn test_screen_off_no_adv_unless_private_wakeup() {
    let mut mock_codec = MockCodec::new();
    let mut mock_medium = MockMediumManager::new();

    mock_medium
        .expect_supported_connection_server_types()
        .return_const(vec![ConnectionServerType::L2cap]);
    mock_medium.expect_supported_broadcast_mediums().return_const(vec![BroadcastMedium::BleLegacy]);
    mock_medium.expect_is_wifi_aware_supported().return_const(false);

    mock_codec.expect_set_active_service_ids().returning(|_| ());
    mock_codec.expect_encode().returning(|_, _, _| {
        Ok(identity_codec::types::AdvertisementServiceData { data: vec![1], failed_sections: None })
    });

    let mut sm = StateManagerV2::new(Arc::new(mock_codec), Arc::new(mock_medium));
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    // Set some requests
    let mut requests = HashMap::new();
    let _ = requests.insert(
        VisibilityScope::Everyone,
        vec![ServiceInfo { service_id: ServiceId::from_u128(1), service_specific_info: None }],
    );

    // Initial server setup
    let action = sm.update_broadcast_requests(requests, HashMap::new()).unwrap().unwrap();
    assert!(matches!(action, EngineActionV2::UpdateConnectionServer { .. }));
    let mut server_info = HashMap::new();
    let id = server_id(ConnectionServerType::L2cap);
    let _ = server_info.insert(id, ConnectionServerInfo::L2cap { psm: 123 });
    let _ = sm.on_server_info_changed(server_info).unwrap();

    // Screen Off
    let action = sm.on_screen_state_changed(ScreenState::Off).unwrap().unwrap();

    // Should stop connection servers first (UpdateConnectionServer with empty map)
    assert!(matches!(action, EngineActionV2::UpdateConnectionServer { .. }));

    // Then stop broadcasts (might have OnLost)
    let action = sm.on_server_info_changed(HashMap::new()).unwrap().unwrap();
    let seq_num = match action {
        EngineActionV2::UpdateBroadcast { requests, instant_on_lost_seq_num, .. } => {
            // If requests not empty, they should be OnLost
            if !requests.is_empty() {
                assert!(instant_on_lost_seq_num.is_some());
            }
            instant_on_lost_seq_num
        }
        _ => panic!("Expected UpdateBroadcast"),
    };

    // If we had OnLost, stop it and verify it's finally empty
    if let Some(seq) = seq_num {
        let action = sm.on_stop_instant_on_lost_adv(seq).unwrap().unwrap();
        match action {
            EngineActionV2::UpdateBroadcast { requests, .. } => {
                assert!(requests.is_empty());
            }
            _ => panic!("Expected UpdateBroadcast"),
        }
    }
}

#[test]
fn test_private_wakeup_detected_during_screen_off() {
    let mut mock_codec = MockCodec::new();
    let mut mock_medium = MockMediumManager::new();

    mock_medium
        .expect_supported_connection_server_types()
        .return_const(vec![ConnectionServerType::L2cap]);
    mock_medium.expect_supported_broadcast_mediums().return_const(vec![BroadcastMedium::BleLegacy]);
    mock_medium.expect_is_wifi_aware_supported().return_const(false);

    mock_codec.expect_set_active_service_ids().returning(|_| ());
    mock_codec.expect_encode().returning(|_, _, _| {
        Ok(identity_codec::types::AdvertisementServiceData { data: vec![1], failed_sections: None })
    });

    let mut sm = StateManagerV2::new(Arc::new(mock_codec), Arc::new(mock_medium));
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    // Request a service at Private scope
    let sid = ServiceId::from_u128(1);
    let mut requests = HashMap::new();
    let _ = requests.insert(
        VisibilityScope::SelfScope,
        vec![ServiceInfo { service_id: sid, service_specific_info: None }],
    );

    // Initial setup
    let action = sm.update_broadcast_requests(requests, HashMap::new()).unwrap().unwrap();
    assert!(matches!(action, EngineActionV2::UpdateConnectionServer { .. }));
    let mut server_info = HashMap::new();
    let id = server_id(ConnectionServerType::L2cap);
    let _ = server_info.insert(id, ConnectionServerInfo::L2cap { psm: 123 });
    let _ = sm.on_server_info_changed(server_info.clone()).unwrap();

    // Screen Off
    let action = sm.on_screen_state_changed(ScreenState::Off).unwrap().unwrap();
    assert!(matches!(action, EngineActionV2::UpdateConnectionServer { .. }));
    let _ = sm.on_server_info_changed(HashMap::new()).unwrap();

    // Detect wakeup for that service at Private scope
    let mut wakeup_state = WakeupScanState::default();
    let _ = wakeup_state
        .service_id_visibility_mapping
        .insert(sid, std::collections::HashSet::from([VisibilityScope::SelfScope]));

    // Should request connection servers again because max_visibility is now Some(Private)
    let action = sm.on_wake_up_state_changed(wakeup_state).unwrap().unwrap();
    assert!(matches!(action, EngineActionV2::UpdateConnectionServer { .. }));

    let action = sm.on_server_info_changed(server_info).unwrap().unwrap();
    match action {
        EngineActionV2::UpdateBroadcast { priority, requests, .. } => {
            assert_eq!(priority, BroadcastPriority::High);
            assert!(!requests.is_empty());
        }
        _ => panic!("Expected UpdateBroadcast"),
    }
}

#[test]
fn test_ssi_in_temp_credentials_advertisement() {
    let mut mock_codec = MockCodec::new();
    let mut mock_medium = MockMediumManager::new();

    mock_medium
        .expect_supported_connection_server_types()
        .return_const(vec![ConnectionServerType::L2cap]);
    mock_medium
        .expect_supported_broadcast_mediums()
        .return_const(vec![BroadcastMedium::BleExtended]); // V1 advertisement format
    mock_medium.expect_is_wifi_aware_supported().return_const(false);

    mock_codec.expect_set_active_service_ids().returning(|_| ());

    let service_id = ServiceId::from_u128(100);
    let ssi = identity_codec::api::ServiceSpecificInfo(vec![9, 8, 7]);
    let ssi_clone = ssi.clone();

    let dummy_handle = identity_manager::types::IdentityHandle::new(
        1,
        unified_protocol_common::ProviderName::default(),
        VisibilityScope::Contacts,
    );
    let dummy_handle_clone = dummy_handle.clone();

    // Verify the arguments passed to encode
    let mut seq = mockall::Sequence::new();
    // First encode call (no temp credentials) on server info changed
    mock_codec.expect_encode().times(1).in_sequence(&mut seq).returning(|_, _, _| {
        Ok(identity_codec::types::AdvertisementServiceData { data: vec![1], failed_sections: None })
    });

    // Second encode call (with temp credentials + SSI) on update_temp_credentials
    mock_codec
        .expect_encode()
        .times(1)
        .in_sequence(&mut seq)
        .withf(move |sections, short_format, _connectivity_config| {
            assert!(!*short_format); // V1 format
            if let Some(SectionEncoding::Normal { service_info_map }) =
                sections.get(&CredentialScope::Temporary(dummy_handle_clone.clone()))
            {
                if let Some(ssi_opt) = service_info_map.get(&service_id) {
                    return ssi_opt.as_ref() == Some(&ssi_clone);
                }
            }
            false
        })
        .returning(|_, _, _| {
            Ok(identity_codec::types::AdvertisementServiceData {
                data: vec![1],
                failed_sections: None,
            })
        });

    let mut sm = StateManagerV2::new(Arc::new(mock_codec), Arc::new(mock_medium));
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    // Setup active service with SSI
    let mut requests = HashMap::new();
    let _ = requests.insert(
        VisibilityScope::SelfScope,
        vec![ServiceInfo { service_id, service_specific_info: Some(ssi.clone()) }],
    );
    let action = sm.update_broadcast_requests(requests.clone(), HashMap::new()).unwrap().unwrap();
    assert!(matches!(action, EngineActionV2::UpdateConnectionServer { .. }));

    // Mock server info to trigger broadcast refresh
    let mut server_info = HashMap::new();
    let id = server_id(ConnectionServerType::L2cap);
    let _ = server_info.insert(id, ConnectionServerInfo::L2cap { psm: 123 });
    let _ = sm.on_server_info_changed(server_info).unwrap();

    // Trigger update_broadcast_requests
    let mut temp_creds = HashMap::new();
    let _ = temp_creds.insert(
        service_id,
        TemporaryCredentialInfo { handles: vec![dummy_handle], service_specific_info: Some(ssi) },
    );
    let _ = sm.update_broadcast_requests(requests, temp_creds).unwrap();
}

#[test]
fn test_temp_credentials_expiration_triggers_on_lost() {
    let mut mock_codec = MockCodec::new();
    let mut mock_medium = MockMediumManager::new();

    mock_medium
        .expect_supported_connection_server_types()
        .return_const(vec![ConnectionServerType::L2cap]);
    mock_medium
        .expect_supported_broadcast_mediums()
        .return_const(vec![BroadcastMedium::BleExtended]); // V1 format
    mock_medium.expect_is_wifi_aware_supported().return_const(false);

    mock_codec.expect_set_active_service_ids().returning(|_| ());

    let service_id = ServiceId::from_u128(100);

    let dummy_handle = identity_manager::types::IdentityHandle::new(
        1,
        unified_protocol_common::ProviderName::default(),
        VisibilityScope::Contacts,
    );
    let dummy_handle_clone = dummy_handle.clone();

    let mut seq = mockall::Sequence::new();

    // 1st encode: server info changed (initial broadcast, no temp credentials)
    mock_codec.expect_encode().times(1).in_sequence(&mut seq).returning(|_, _, _| {
        Ok(identity_codec::types::AdvertisementServiceData { data: vec![1], failed_sections: None })
    });

    // 2nd encode: temp credentials added (active temp credentials)
    mock_codec
        .expect_encode()
        .times(1)
        .in_sequence(&mut seq)
        .withf(move |sections, short_format, _| {
            assert!(!*short_format);
            sections
                .get(&CredentialScope::Temporary(dummy_handle_clone.clone()))
                .is_some_and(|sec| matches!(sec, SectionEncoding::Normal { .. }))
        })
        .returning(|_, _, _| {
            Ok(identity_codec::types::AdvertisementServiceData {
                data: vec![2],
                failed_sections: None,
            })
        });

    // 3rd encode: temp credentials expired/cleared -> triggers OnLost for Contacts!
    mock_codec
        .expect_encode()
        .times(1)
        .in_sequence(&mut seq)
        .withf(move |sections, short_format, _| {
            assert!(!*short_format);
            sections
                .get(&CredentialScope::Identity(VisibilityScope::Contacts))
                .is_some_and(|sec| matches!(sec, SectionEncoding::OnLost))
        })
        .returning(|_, _, _| {
            Ok(identity_codec::types::AdvertisementServiceData {
                data: vec![3],
                failed_sections: None,
            })
        });

    let mut sm = StateManagerV2::new(Arc::new(mock_codec), Arc::new(mock_medium));
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    // Setup active service
    let mut requests = HashMap::new();
    let _ = requests.insert(
        VisibilityScope::SelfScope,
        vec![ServiceInfo { service_id, service_specific_info: None }],
    );
    let _ = sm.update_broadcast_requests(requests.clone(), HashMap::new()).unwrap();

    // Mock server info to trigger broadcast refresh (1st encode)
    let mut server_info = HashMap::new();
    let id = server_id(ConnectionServerType::L2cap);
    let _ = server_info.insert(id, ConnectionServerInfo::L2cap { psm: 123 });
    let _ = sm.on_server_info_changed(server_info).unwrap();

    // Add temp credentials (2nd encode)
    let mut temp_creds = HashMap::new();
    let _ = temp_creds.insert(
        service_id,
        TemporaryCredentialInfo { handles: vec![dummy_handle], service_specific_info: None },
    );
    let action1 = sm.update_broadcast_requests(requests.clone(), temp_creds).unwrap().unwrap();
    // Verify it broadcasts the normal temp credential advertisement
    if let EngineActionV2::UpdateBroadcast { requests, .. } = action1 {
        assert_eq!(requests.len(), 1);
        assert_eq!(requests.first().unwrap().content, vec![2]);
    } else {
        panic!("Expected UpdateBroadcast");
    }

    // Clear temp credentials (expired) -> should trigger 3rd encode with OnLost
    let action2 = sm.update_broadcast_requests(requests, HashMap::new()).unwrap().unwrap();
    // Verify it broadcasts the OnLost advertisement and returns a sequence number
    if let EngineActionV2::UpdateBroadcast { requests, instant_on_lost_seq_num, .. } = action2 {
        assert_eq!(requests.len(), 1);
        assert_eq!(requests.first().unwrap().content, vec![3]); // OnLost packet
        assert!(instant_on_lost_seq_num.is_some());
    } else {
        panic!("Expected UpdateBroadcast");
    }
}

#[test]
fn test_temp_credentials_advertisement_v0() {
    let mut mock_codec = MockCodec::new();
    let mut mock_medium = MockMediumManager::new();

    mock_medium
        .expect_supported_connection_server_types()
        .return_const(vec![ConnectionServerType::L2cap]);
    mock_medium.expect_supported_broadcast_mediums().return_const(vec![BroadcastMedium::BleLegacy]); // V0 advertisement format
    mock_medium.expect_is_wifi_aware_supported().return_const(false);

    mock_codec.expect_set_active_service_ids().returning(|_| ());

    let service_id = ServiceId::from_u128(10); // < 16 for V0

    let dummy_handle = identity_manager::types::IdentityHandle::new(
        1,
        unified_protocol_common::ProviderName::default(),
        VisibilityScope::Contacts,
    );
    let dummy_handle_clone = dummy_handle.clone();

    // Verify the arguments passed to encode
    let mut seq = mockall::Sequence::new();
    // First encode call (no temp credentials) on server info changed -> stable visibility
    mock_codec
        .expect_encode()
        .times(1)
        .in_sequence(&mut seq)
        .withf(|sections, short_format, _| {
            assert!(*short_format); // V0 format
            sections.contains_key(&CredentialScope::Identity(VisibilityScope::SelfScope))
        })
        .returning(|_, _, _| {
            Ok(identity_codec::types::AdvertisementServiceData {
                data: vec![1],
                failed_sections: None,
            })
        });

    // Second step: update_broadcast_requests with temp credentials
    // We expect two encode calls: one for stable visibility, one for temp credential.

    // Stable visibility encode
    mock_codec
        .expect_encode()
        .times(1)
        .in_sequence(&mut seq)
        .withf(|sections, short_format, _| {
            assert!(*short_format);
            sections.contains_key(&CredentialScope::Identity(VisibilityScope::SelfScope))
        })
        .returning(|_, _, _| {
            Ok(identity_codec::types::AdvertisementServiceData {
                data: vec![2],
                failed_sections: None,
            })
        });

    // Temp credential encode
    mock_codec
        .expect_encode()
        .times(1)
        .in_sequence(&mut seq)
        .withf(move |sections, short_format, _| {
            assert!(*short_format);
            if let Some(SectionEncoding::Normal { service_info_map }) =
                sections.get(&CredentialScope::Temporary(dummy_handle_clone.clone()))
            {
                if let Some(ssi_opt) = service_info_map.get(&service_id) {
                    return ssi_opt.is_none(); // V0 should not have SSI
                }
            }
            false
        })
        .returning(|_, _, _| {
            Ok(identity_codec::types::AdvertisementServiceData {
                data: vec![3],
                failed_sections: None,
            })
        });

    let mut sm = StateManagerV2::new(Arc::new(mock_codec), Arc::new(mock_medium));
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    // Setup active service
    let mut requests = HashMap::new();
    let _ = requests.insert(
        VisibilityScope::SelfScope,
        vec![ServiceInfo { service_id, service_specific_info: None }],
    );
    let action = sm.update_broadcast_requests(requests.clone(), HashMap::new()).unwrap().unwrap();
    assert!(matches!(action, EngineActionV2::UpdateConnectionServer { .. }));

    // Mock server info to trigger broadcast refresh (1st encode)
    let mut server_info = HashMap::new();
    let id = server_id(ConnectionServerType::L2cap);
    let _ = server_info.insert(id, ConnectionServerInfo::L2cap { psm: 123 });
    let action = sm.on_server_info_changed(server_info).unwrap().unwrap();

    // Verify it broadcasts stable visibility
    if let EngineActionV2::UpdateBroadcast { requests, .. } = action {
        assert_eq!(requests.len(), 1);
        assert_eq!(requests.first().unwrap().content, vec![1]);
    } else {
        panic!("Expected UpdateBroadcast");
    }

    // Trigger update_broadcast_requests with temp credentials (2nd & 3rd encode)
    let mut temp_creds = HashMap::new();
    let _ = temp_creds.insert(
        service_id,
        TemporaryCredentialInfo { handles: vec![dummy_handle], service_specific_info: None },
    );
    let action = sm.update_broadcast_requests(requests, temp_creds).unwrap().unwrap();

    // Verify it broadcasts both stable visibility and temp credential (2 separate requests)
    if let EngineActionV2::UpdateBroadcast { requests, .. } = action {
        assert_eq!(requests.len(), 2);
        assert_eq!(requests.first().unwrap().content, vec![2]); // stable
        assert_eq!(requests.get(1).unwrap().content, vec![3]); // temp
    } else {
        panic!("Expected UpdateBroadcast");
    }
}

#[test]
fn test_delay_broadcast_update_during_server_update() {
    let mut mock_codec = MockCodec::new();
    let mut mock_medium = MockMediumManager::new();

    mock_medium
        .expect_supported_connection_server_types()
        .return_const(vec![ConnectionServerType::L2cap]);
    mock_medium
        .expect_supported_broadcast_mediums()
        .return_const(vec![BroadcastMedium::BleExtended]);
    mock_medium.expect_is_wifi_aware_supported().return_const(false);

    mock_codec.expect_set_active_service_ids().returning(|_| ());
    mock_codec.expect_encode().returning(|_, _, _| {
        Ok(identity_codec::types::AdvertisementServiceData {
            data: vec![1, 2, 3],
            failed_sections: None,
        })
    });

    let mut sm = StateManagerV2::new(Arc::new(mock_codec), Arc::new(mock_medium));
    let _ = sm.on_screen_state_changed(ScreenState::Unlocked).unwrap();

    let mut requests = HashMap::new();
    let sid = ServiceId::from_u128(1);
    let _ = requests.insert(
        VisibilityScope::Everyone,
        vec![ServiceInfo { service_id: sid, service_specific_info: None }],
    );

    // 1. Initial request triggers server update.
    let action = sm.update_broadcast_requests(requests.clone(), HashMap::new()).unwrap().unwrap();
    assert!(matches!(action, EngineActionV2::UpdateConnectionServer { .. }));

    // 2. While server update is pending, subsequent refresh (e.g. via update_broadcast_requests again)
    // should return None (delaying the broadcast update).
    let action = sm.update_broadcast_requests(requests, HashMap::new()).unwrap();
    assert!(action.is_none());

    // 3. Simulate server update completing.
    let mut server_info = HashMap::new();
    let id = server_id(ConnectionServerType::L2cap);
    let _ = server_info.insert(id, ConnectionServerInfo::L2cap { psm: 123 });
    let action = sm.on_server_info_changed(server_info).unwrap().unwrap();

    // 4. Now it should proceed with the broadcast update.
    match action {
        EngineActionV2::UpdateBroadcast { priority, requests, .. } => {
            assert_eq!(priority, BroadcastPriority::Low);
            assert_eq!(requests.len(), 1);
            assert_eq!(requests.first().unwrap().medium, BroadcastMedium::BleExtended);
        }
        _ => panic!("Expected UpdateBroadcast"),
    }
}
