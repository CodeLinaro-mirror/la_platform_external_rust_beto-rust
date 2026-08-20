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

use crate::fakes::{MockReadResult, MockReader, MockWriter};
use crate::medium::manager::{
    MediumManagerImpl, BLE_RESULT_LOST_TIMEOUT_MILLIS, TXT_KEY_BROADCAST_PACKET,
    UP_BLE_SERVICE_DATA_UUID, UP_MDNS_SERVICE_TYPE,
};
use crate::medium::tests::fake_ble_api::{
    FakeAdvertiseHandle, FakeBleApi, FakeL2capConnection, FakeL2capServer, FakeScanHandle,
    FuncCall as BleFuncCall,
};
use crate::medium::tests::fake_mdns_api::{
    FakeMdnsApi, FakeMdnsDiscoveryHandle, FakeMdnsRegistrationHandle, FuncCall as MdnsFuncCall,
};
use crate::medium::tests::fake_wifi_direct_api::FakeWifiDirectMedium;
use crate::medium::tests::fake_wifi_utilities_api::FakeWifiMediumUtilities;
use crate::medium::{
    BroadcastMedium, BroadcastMediumRequest, BroadcastPriority, ConnectionInfo, ConnectionMedium,
    ConnectionServerId, ConnectionServerInfo, ConnectionServerType, ContentTypeHint,
    MediumConnectionRequest, MediumError, MediumManager, MediumScanPriority, PhysicalSocket,
    ScanEvent, ScanMedium, ScannedConnectionInfo,
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ble::api::identifier::Identifier;
#[cfg(not(target_vendor = "apple"))]
use ble::api::identifier::{BleAddress, BleAddressType};
use ble::api::uuids::{BleUuidType, TypedBleUuid};
use ble::api::{AdvertiseError, AdvertisePriority, AdvertiseRequest, ScanPriority};
use identity_codec::api::FixedIdentityHash;
use mdns::api::MdnsDiscoveryEvent;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::IOContext;
use up_adv::header::V0_WAKEUP_FIH_PREFIX;
#[cfg(target_vendor = "apple")]
use uuid::Uuid;
use wifi_direct::WifiDirectMedium;

#[cfg(target_vendor = "apple")]
fn create_ble_identifier() -> Identifier {
    Identifier::new(Uuid::new_v4())
}

#[cfg(not(target_vendor = "apple"))]
fn create_ble_identifier() -> Identifier {
    Identifier::new(BleAddress::new([1, 2, 3, 4, 5, 6], BleAddressType::Random))
}

#[tokio::test(start_paused = true)]
async fn test_broadcast_update() {
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );

    // Start broadcasting.
    let request = BroadcastMediumRequest {
        medium: BroadcastMedium::BleLegacy,
        content: vec![1, 2, 3],
        content_type_hint: ContentTypeHint::Up,
        server_info: None,
    };
    ble_api.set_start_advertise_result(Ok(Box::new(FakeAdvertiseHandle {})));
    manager.update_broadcast(BroadcastPriority::High, vec![request.clone()]).await.unwrap();

    // Verify that `start_advertise` was called with the correct parameters.
    let last_call = ble_api.last_func_call().unwrap();
    let mut expected_adv_req = AdvertiseRequest {
        priority: AdvertisePriority::LowLatency,
        is_extended_adv: false,
        data: HashMap::from([(UP_BLE_SERVICE_DATA_UUID, request.content.clone())]),
        encoding_type: ble::api::EncodingType::Base64,
        is_connectable: false,
    };
    assert_eq!(last_call, BleFuncCall::StartAdvertise { request: expected_adv_req.clone() });

    manager.update_broadcast(BroadcastPriority::High, vec![request.clone()]).await.unwrap();

    // Verify that the unchanged request will be ignored.
    assert!(ble_api.last_func_call().is_none());

    ble_api.set_start_advertise_result(Ok(Box::new(FakeAdvertiseHandle {})));
    manager.update_broadcast(BroadcastPriority::Low, vec![request.clone()]).await.unwrap();

    // Verify that the priority change causes advertising restart.
    let last_call = ble_api.last_func_call().unwrap();
    expected_adv_req.priority = AdvertisePriority::LowPower;
    assert_eq!(last_call, BleFuncCall::StartAdvertise { request: expected_adv_req });

    // Stop broadcasting.
    ble_api.set_start_advertise_result(Ok(Box::new(FakeAdvertiseHandle {})));
    manager.update_broadcast(BroadcastPriority::High, vec![]).await.unwrap();

    // Verify that `start_advertise` was not called again.
    assert!(ble_api.last_func_call().is_none());
}

#[tokio::test(start_paused = true)]
async fn test_broadcast_update_failed() {
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );

    // Test failure to start advertising.
    let request = BroadcastMediumRequest {
        medium: BroadcastMedium::BleLegacy,
        content: vec![1, 2, 3],
        content_type_hint: ContentTypeHint::Up,
        server_info: None,
    };
    ble_api.set_start_advertise_result(Err(AdvertiseError::InternalError("failed".to_string())));
    let result = manager.update_broadcast(BroadcastPriority::High, vec![request.clone()]).await;

    assert!(result.is_err());
}

#[tokio::test(start_paused = true)]
async fn test_broadcast_update_mdns_medium() {
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let _manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api.clone()),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );

    let _mdns_request = BroadcastMediumRequest {
        medium: BroadcastMedium::Mdns,
        content: vec![1, 2, 3],
        content_type_hint: ContentTypeHint::Up,
        server_info: Some(ConnectionServerInfo::Udp { server_port: 1234 }),
    };
    mdns_api.set_start_registration_result(Ok(Box::new(FakeMdnsRegistrationHandle {})));
    // TODO: add test logic after implementation mDNS broadcast.
}

#[tokio::test(start_paused = true)]
async fn test_l2cap_server_start_incoming_connection_then_stop() {
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );
    let psm = 123;
    let (l2cap_server, connection_event_sender) = FakeL2capServer::new(psm);
    ble_api.set_start_l2cap_listening_result(Ok(Box::new(l2cap_server)));

    let server_info_list = manager
        .update_connection_server(HashMap::from([(
            ConnectionServerId(1),
            ConnectionServerType::L2cap,
        )]))
        .await
        .unwrap();

    assert_eq!(ble_api.last_func_call(), Some(BleFuncCall::StartL2capListening));
    assert_eq!(
        server_info_list,
        HashMap::from([(ConnectionServerId(1), ConnectionServerInfo::L2cap { psm })])
    );

    let data = b"hello world".to_vec();

    let mock_reader = MockReader::new(vec![MockReadResult::Data(data.clone())]);
    let mock_writer = MockWriter::new(false, false);

    connection_event_sender
        .send(Box::new(FakeL2capConnection::new(mock_reader, mock_writer)))
        .unwrap();

    // Verify that we receive the incoming socket.
    let mut receiver = manager.active_server_sockets().unwrap();
    let mut active_socket = receiver.recv().await.unwrap();

    let server_socket = active_socket.take_server_socket().unwrap();
    let mut incoming_socket = match server_socket {
        crate::medium::ServerSocket::Custom(mut rx) => rx.recv().await.unwrap(),
        _ => panic!("Expected Custom ServerSocket"),
    };
    assert_eq!(incoming_socket.medium(), ConnectionMedium::BleL2cap);

    let mut buf: Vec<u8> = vec![0; data.len()];

    let size = incoming_socket.reader().0.lock().await.read_exact(&mut buf).await.unwrap();

    assert_eq!(size, data.len());
    assert_eq!(buf, data);

    let server_info_list = manager.update_connection_server(HashMap::new()).await.unwrap();

    assert!(server_info_list.is_empty());
}

#[tokio::test(start_paused = true)]
async fn test_server_active_state_changes_on_stop() {
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );
    let psm = 123;
    let (l2cap_server, _connection_event_sender) = FakeL2capServer::new(psm);
    ble_api.set_start_l2cap_listening_result(Ok(Box::new(l2cap_server)));

    manager
        .update_connection_server(HashMap::from([(
            ConnectionServerId(1),
            ConnectionServerType::L2cap,
        )]))
        .await
        .unwrap();

    // Receive the active socket.
    let mut receiver = manager.active_server_sockets().unwrap();
    let active_socket = receiver.recv().await.unwrap();

    let mut active_state = active_socket.active_state();
    assert!(*active_state.borrow());

    // Stop the server.
    manager.update_connection_server(HashMap::new()).await.unwrap();

    // Verify broadcast state changes to false.
    active_state.changed().await.unwrap();
    assert!(!*active_state.borrow());
}

#[tokio::test(start_paused = true)]
async fn test_udp_server_active_state_changes_on_stop() {
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );

    manager
        .update_connection_server(HashMap::from([(
            ConnectionServerId(1),
            ConnectionServerType::Udp(ConnectionMedium::WifiLan),
        )]))
        .await
        .unwrap();

    // Receive the active socket.
    let mut receiver = manager.active_server_sockets().unwrap();
    let active_socket = receiver.recv().await.unwrap();

    let mut active_state = active_socket.active_state();
    assert!(*active_state.borrow());

    // Stop the server.
    manager.update_connection_server(HashMap::new()).await.unwrap();

    // Verify broadcast state changes to false.
    active_state.changed().await.unwrap();
    assert!(!*active_state.borrow());
}

#[tokio::test(start_paused = true)]
async fn test_connect_l2cap_success() {
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );

    let identifier = create_ble_identifier();
    let psm = 123;
    let data = b"hello l2cap".to_vec();

    let mock_reader = MockReader::new(vec![MockReadResult::Data(data.clone())]);
    let mock_writer = MockWriter::new(false, false);
    let fake_l2cap_connection = FakeL2capConnection::new(mock_reader, mock_writer);

    ble_api.set_connect_to_l2cap_server_result(Ok(Box::new(fake_l2cap_connection)));

    let cancellation_token = CancellationToken::new();

    let client_socket = manager
        .connect(MediumConnectionRequest::BleL2cap { identifier, psm }, cancellation_token)
        .await
        .unwrap();
    let socket = client_socket;

    // Verify that `connect_to_l2cap_server` was called.
    assert_eq!(
        ble_api.last_func_call(),
        Some(BleFuncCall::ConnectToL2capServer { identifier, psm })
    );
    assert_eq!(socket.medium(), ConnectionMedium::BleL2cap);

    let mut buf: Vec<u8> = vec![0; data.len()];
    let size = socket.reader().0.lock().await.read_exact(&mut buf).await.unwrap();

    assert_eq!(size, data.len());
    assert_eq!(buf, data);
}

#[tokio::test(start_paused = true)]
async fn test_connect_l2cap_cancellation() {
    let _ = env_logger::builder().is_test(true).try_init();
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );

    let identifier = create_ble_identifier();
    let psm = 123;

    ble_api.block_l2cap_connection();

    // Set the fake API to return a pending connection that will never resolve.
    ble_api
        .set_connect_to_l2cap_server_result(Err(ble::api::L2capConnectionError::FailedToConnect));

    let cancellation_token = CancellationToken::new();

    let child_token = cancellation_token.child_token();
    let handle = tokio::spawn(tokio::spawn(async move {
        manager.connect(MediumConnectionRequest::BleL2cap { identifier, psm }, child_token).await
    }));

    // Cancel the operation.
    cancellation_token.cancel();

    // Advance time to allow the spawned task to process the cancellation.
    tokio::time::advance(Duration::from_millis(10)).await;

    ble_api.unblock_l2cap_connection();

    // Expect the connection attempt to fail due to cancellation.
    let result = handle.await.unwrap().unwrap();
    match result {
        Ok(_) => {
            panic!("Should not happen")
        }
        Err(e) => {
            assert_eq!(e, MediumError::OperationCancelled);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn test_scan_discover_update_and_lost() {
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );

    // 1. Start scan
    let (scan_handle_up, scan_event_sender_up) = FakeScanHandle::new();
    ble_api.set_start_scan_result(Ok(Box::new(scan_handle_up)));

    manager.update_scan(MediumScanPriority::Active, [ScanMedium::Ble].into(), None).await.unwrap();

    // Verify `start_scan` was called for UP.
    let call = ble_api.last_func_call().unwrap();

    let (scan_priority, scan_uuid) = match call {
        BleFuncCall::StartScan { request } => (request.scan_priority, request.scan_filter.uuid),
        _ => panic!("Expected StartScan call"),
    };

    assert_eq!(scan_priority, ScanPriority::LowLatency);
    assert_eq!(
        scan_uuid,
        TypedBleUuid { uuid: UP_BLE_SERVICE_DATA_UUID, uuid_type: BleUuidType::ServiceDataUuid }
    );

    // 2. Discover a device
    let identifier = create_ble_identifier();
    let data = vec![4, 5, 6];
    let rssi = -50;
    let ble_result = ble::api::BleResult {
        identifier,
        data: HashMap::from([(UP_BLE_SERVICE_DATA_UUID, data.clone())]),
        tx_power_level: None,
        rssi: Some(rssi),
    };

    scan_event_sender_up.send(ble_result.clone()).unwrap();

    // Verify Discovered event
    let event = manager.scan_event().await.unwrap();
    let scan_id = match event {
        ScanEvent::Discovered { id, result } => {
            assert_eq!(result.advertising_content, Arc::new(data.clone()));
            assert_eq!(result.content_type_hint, ContentTypeHint::Up);
            assert_eq!(result.medium, ScanMedium::Ble);
            assert_eq!(
                result.scanned_connection_info,
                Some(ScannedConnectionInfo::Ble { identifier })
            );
            id
        }
        _ => panic!("Expected Discovered event"),
    };

    // Verify Rssi event
    let event = manager.scan_event().await.unwrap();
    match event {
        ScanEvent::Rssi { id, rssi: event_rssi } => {
            assert_eq!(id, scan_id);
            match event_rssi {
                crate::medium::Rssi::Ble(val) => assert_eq!(val, rssi),
                _ => panic!("Expected Ble Rssi"),
            }
        }
        _ => panic!("Expected Rssi event"),
    };

    // 3. Update advertisement
    let updated_data = vec![7, 8, 9];
    let updated_ble_result = ble::api::BleResult {
        identifier,
        data: HashMap::from([(UP_BLE_SERVICE_DATA_UUID, updated_data.clone())]),
        tx_power_level: None,
        rssi: Some(rssi),
    };
    scan_event_sender_up.send(updated_ble_result).unwrap();

    // Verify a new Discovered event is sent.
    let event = manager.scan_event().await.unwrap();
    match event {
        ScanEvent::Discovered { id, result } => {
            assert_eq!(id, scan_id);
            assert_eq!(result.advertising_content, Arc::new(updated_data.clone()));
        }
        _ => panic!("Expected Discovered event for update"),
    }
    // RSSI event should follow
    let _ = manager.scan_event().await.unwrap();

    // 4. Send same advertisement again, no update expected.
    let updated_ble_result = ble::api::BleResult {
        identifier,
        data: HashMap::from([(UP_BLE_SERVICE_DATA_UUID, updated_data.clone())]),
        tx_power_level: None,
        rssi: Some(rssi),
    };
    scan_event_sender_up.send(updated_ble_result).unwrap();
    // Only RSSI update is expected.
    let event = manager.scan_event().await.unwrap();
    assert!(matches!(event, ScanEvent::Rssi { .. }));
    // There should be no more events.
    assert!(tokio::time::timeout(Duration::from_secs(1), manager.scan_event()).await.is_err());

    // 5. Test Lost event due to timeout
    tokio::time::advance(Duration::from_millis(BLE_RESULT_LOST_TIMEOUT_MILLIS + 10)).await;

    let event = manager.scan_event().await.unwrap();
    match event {
        ScanEvent::Lost { id } => {
            assert_eq!(id, scan_id);
        }
        _ => panic!("Expected Lost event, but got {event:?}"),
    }

    // 6. Test Lost event due to disabling scan
    // Re-discover a device first.
    scan_event_sender_up.send(ble_result).unwrap();
    let _ = manager.scan_event().await.unwrap(); // Discovered
    let _ = manager.scan_event().await.unwrap(); // RSSI

    // Now stop scan
    manager.update_scan(MediumScanPriority::Active, [].into(), None).await.unwrap();

    // Verify Lost event
    let event = manager.scan_event().await.unwrap();
    match event {
        ScanEvent::Lost { id } => {
            assert_eq!(id, scan_id);
        }
        _ => panic!("Expected Lost event, but got {event:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn test_scan_with_fixed_identity_hashes() {
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );

    // Setup fake scan handles to allow scan to start successfully
    let (scan_handle_up, _scan_event_sender_up) = FakeScanHandle::new();
    ble_api.set_start_scan_result(Ok(Box::new(scan_handle_up)));

    // Define mock hashes (3 bytes each)
    let hash1 = FixedIdentityHash([1, 2, 3]);
    let hash2 = FixedIdentityHash([4, 5, 6]);
    let hashes = vec![hash1, hash2];

    // Trigger scan with hashes
    manager
        .update_scan(MediumScanPriority::Active, [ScanMedium::Ble].into(), Some(hashes.clone()))
        .await
        .unwrap();

    // Verify start_scan was called for UP UUID
    let call = ble_api.last_func_call().unwrap();

    // Expected service data: prefix byte followed by hash bytes
    let expected_service_data =
        vec![vec![V0_WAKEUP_FIH_PREFIX, 1, 2, 3], vec![V0_WAKEUP_FIH_PREFIX, 4, 5, 6]];
    // Expected mask: 0xFF for prefix and all hash bytes (1 + 3 = 4 bytes)
    let expected_mask = vec![0xFF; 4];

    match call {
        BleFuncCall::StartScan { request } => {
            assert_eq!(request.scan_priority, ScanPriority::LowLatency);
            let filter = request.scan_filter;
            assert_eq!(filter.uuid.uuid_type, BleUuidType::ServiceDataUuid);
            // Should target UP service data UUID
            assert_eq!(filter.uuid.uuid, UP_BLE_SERVICE_DATA_UUID);
            assert!(filter.allow_extended_adv);
            assert_eq!(filter.service_data, Some(expected_service_data.clone()));
            assert_eq!(filter.service_data_mask, Some(expected_mask.clone()));
        }
        _ => panic!("Expected StartScan call, got {call:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn test_mdns_scan_discover_and_lost_on_disable() {
    let ble_api = Arc::new(FakeBleApi::new());
    let mdns_api = Arc::new(FakeMdnsApi::new());
    let wifidirect_api: Arc<Mutex<dyn WifiDirectMedium>> =
        Arc::new(Mutex::new(FakeWifiDirectMedium::new()));
    let wifi_utilities_api = Arc::new(FakeWifiMediumUtilities::new());
    let manager = MediumManagerImpl::new(
        ble_api.clone(),
        Some(mdns_api.clone()),
        Some(wifidirect_api),
        None, // wifi_aware_api
        Some(wifi_utilities_api),
        None,
        IOContext::default(),
    );

    // 1. Start scan
    let (scan_event_sender_mdns, event_receiver) = tokio::sync::mpsc::unbounded_channel();
    let scan_handle_mdns = FakeMdnsDiscoveryHandle::new(event_receiver);
    mdns_api.set_start_discovery_result(Ok(Box::new(scan_handle_mdns)));

    manager.update_scan(MediumScanPriority::Active, [ScanMedium::Mdns].into(), None).await.unwrap();

    // Verify `start_discovery` was called on FakeMdnsApi.
    let call = mdns_api.last_func_call().unwrap();
    let service_type = match call {
        MdnsFuncCall::StartDiscovery { request } => request.service_type,
        _ => panic!("Expected StartDiscovery call"),
    };
    assert_eq!(service_type, UP_MDNS_SERVICE_TYPE);

    // 2. Discover a device
    let key = mdns::api::MdnsServiceInfoKey {
        service_name: "test-service".to_string(),
        service_type: UP_MDNS_SERVICE_TYPE.to_string(),
    };

    let advertisement = vec![1, 2, 3];
    let b64_adv = URL_SAFE_NO_PAD.encode(&advertisement);
    let result = mdns::api::MdnsResult {
        host_name: "test-host".to_string(),
        host_address: vec!["192.168.1.1".to_string()],
        port: 1234,
        attributes: HashMap::from([
            (TXT_KEY_BROADCAST_PACKET.to_string(), b64_adv.into_bytes()),
            ("port".to_string(), "1234".to_string().into_bytes()),
        ]),
    };

    scan_event_sender_mdns
        .send(MdnsDiscoveryEvent::Discovered { key: key.clone(), result })
        .unwrap();

    // Verify Discovered event
    let event = manager.scan_event().await.unwrap();
    let scan_id = match event {
        ScanEvent::Discovered { id, result } => {
            assert_eq!(result.advertising_content, Arc::new(advertisement));
            assert_eq!(result.content_type_hint, ContentTypeHint::Up);
            assert_eq!(result.medium, ScanMedium::Mdns);
            assert_eq!(
                result.scanned_connection_info,
                Some(ScannedConnectionInfo::MdnsUdp {
                    ip_addr: "192.168.1.1".parse().unwrap(),
                    port: 1234
                })
            );
            id
        }
        _ => panic!("Expected Discovered event, got {event:?}"),
    };

    // 3. Stop scan
    manager.update_scan(MediumScanPriority::Active, [].into(), None).await.unwrap();

    // Verify Lost event (we expect this to fail/timeout if bug is present)
    let event_result = tokio::time::timeout(Duration::from_secs(1), manager.scan_event()).await;
    let event = event_result.expect("Timeout waiting for Lost event").unwrap();
    match event {
        ScanEvent::Lost { id } => {
            assert_eq!(id, scan_id);
        }
        _ => panic!("Expected Lost event, but got {event:?}"),
    }
}
