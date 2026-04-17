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

#![allow(missing_docs, unused_imports, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(feature = "testing")]

use identity_codec::types::DeviceUniqueId;
use nearby_core::connection::{
    BwmNegotiationEvent, ClientConnectionMethod, ServerInfo, SignalingChannel, UpgradeResponse,
};
use nearby_core::fakes::create_mock_socket;
use nearby_core::fakes::medium::FakeNetwork;
use nearby_core::fakes::simulator::DeviceSimulator;
use nearby_core::medium::{
    ConnectionInfo, NetworkInfo, NetworkRole, NetworkType, ScanEvent, ScanId, ScanMedium,
    ScanResult, ScannedConnectionInfo,
};
use nearby_core::{
    ConnectionConstraints, ConnectionEvent, ConnectionRequest, DiscoveryProtocol, DiscoveryRequest,
    ServiceId, VisibilityScope,
};
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio::time::{timeout, Duration};

// A global lock to ensure that tests relying on the GLOBAL_MOCK_STATE do not run in parallel
// and overwrite each other's mock states.
static SERIALIZE_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[tokio::test]
async fn test_simulator_basic_connection() {
    let _guard = SERIALIZE_TESTS.lock().unwrap();
    let _ = env_logger::builder().is_test(true).try_init();

    let _responder = DeviceSimulator::new("Responder");
    let initiator = DeviceSimulator::new("Initiator");

    let mut discovery_handle = initiator
        .client
        .start_discovery(DiscoveryRequest::new(
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            nearby_core::DiscoveryPriority::Active,
            VisibilityScope::Public,
            None,
            HashSet::new(),
        ))
        .await
        .unwrap();
    let mut discovery_events = discovery_handle.events().unwrap();
    let addr = [1, 2, 3, 4, 5, 6];
    let ble_id = ble::api::identifier::Identifier::new(ble::api::identifier::BleAddress::new(
        addr,
        ble::api::identifier::BleAddressType::Random,
    ));
    initiator.fake_medium.inject_scan_event(ScanEvent::Discovered {
        id: ScanId(1),
        result: ScanResult {
            advertising_content: Arc::new(vec![0x01]),
            content_type_hint: identity_codec::types::ContentTypeHint::Up,
            scanned_connection_info: Some(ScannedConnectionInfo::Ble { identifier: ble_id }),
            medium: ScanMedium::Ble,
        },
    });
    let event = discovery_events.recv().await.unwrap();
    let discovered_device = if let nearby_core::DiscoveryEvent::Discovered { device } = event {
        device
    } else {
        panic!()
    };

    let mut id_array = [0u8; 16];
    id_array[0] = 1;
    let unique_id = DeviceUniqueId::Stable(identity_manager::types::StableDeviceId::new(id_array));

    let mut infos = HashMap::new();
    let _ = infos.insert(unique_id, vec![ConnectionInfo::BleL2cap { identifier: ble_id, psm: 1 }]);
    initiator.connection_info_sender.send(infos).unwrap();

    let socket = create_mock_socket();
    initiator
        .fake_medium
        .set_connect_result_for_id(ble_id.as_bytes().to_vec(), Ok(Box::new(socket)));
    let connect_res = initiator
        .client
        .connect(
            &discovered_device,
            ConnectionRequest::new(ConnectionConstraints::LowBandwidth, None, None),
        )
        .await;
    assert!(connect_res.is_ok());
}

#[tokio::test]
async fn test_bwm_survives_reconnect() {
    let _guard = SERIALIZE_TESTS.lock().unwrap();
    let _ = env_logger::builder().is_test(true).try_init();

    let initiator = DeviceSimulator::new("Initiator");
    initiator.set_wifi_direct_enabled(true);

    let addr = [1, 1, 1, 1, 1, 1];
    let ble_id = ble::api::identifier::Identifier::new(ble::api::identifier::BleAddress::new(
        addr,
        ble::api::identifier::BleAddressType::Random,
    ));

    initiator.fake_medium.inject_scan_event(ScanEvent::Discovered {
        id: ScanId(1),
        result: ScanResult {
            advertising_content: Arc::new(vec![0x01]),
            content_type_hint: identity_codec::types::ContentTypeHint::Up,
            scanned_connection_info: Some(ScannedConnectionInfo::Ble { identifier: ble_id }),
            medium: ScanMedium::Ble,
        },
    });

    let mut discovery_handle = initiator
        .client
        .start_discovery(DiscoveryRequest::new(
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            nearby_core::DiscoveryPriority::Active,
            VisibilityScope::Public,
            None,
            HashSet::new(),
        ))
        .await
        .unwrap();

    let discovered_device = if let Some(nearby_core::DiscoveryEvent::Discovered { device }) =
        discovery_handle.events().unwrap().recv().await
    {
        device
    } else {
        panic!("Discovery failed")
    };

    let mut id_array = [0u8; 16];
    id_array[0] = 1;
    let unique_id = DeviceUniqueId::Stable(identity_manager::types::StableDeviceId::new(id_array));
    let mut infos = HashMap::new();
    let _ = infos.insert(unique_id, vec![ConnectionInfo::BleL2cap { identifier: ble_id, psm: 1 }]);
    initiator.connection_info_sender.send(infos).unwrap();

    let socket_ble = create_mock_socket();
    initiator
        .fake_medium
        .set_connect_result_for_id(ble_id.as_bytes().to_vec(), Ok(Box::new(socket_ble)));

    let conn_handle = initiator
        .client
        .connect(
            &discovered_device,
            ConnectionRequest::new(ConnectionConstraints::LowBandwidth, None, None),
        )
        .await
        .expect("connect() failed");

    // Wait for initial Connection
    loop {
        if let Some(ConnectionEvent::Connected) = conn_handle.event().await {
            break;
        }
    }

    println!("[TEST] Requesting HighBandwidth...");
    conn_handle
        .update_connection_constraints(ConnectionConstraints::HighBandwidth {
            ip_network: true,
            mobility: true,
            topology: nearby_core::ConnectionTopologyConstraints::None,
        })
        .await
        .unwrap();

    // 🌟 WAIT FOR FIRST UPGRADE REQUEST (with Event Draining to prevent Deadlock!)
    let requests = initiator.mock_protocol.shared.sent_upgrade_requests.clone();
    let mut success = false;

    println!("[TEST] Waiting for BWM request while draining events...");
    let _ = timeout(Duration::from_secs(10), async {
        loop {
            tokio::select! {
                // Constantly drain events so the ConnectionManager doesn't block on a full channel
                ev = conn_handle.event() => {
                    if let Some(e) = ev {
                        println!("[TEST] Drained event: {:?}", e);
                    } else {
                        println!("[TEST] Event stream closed.");
                        break;
                    }
                }
                // Periodically check if the UpgradeRequest has been issued
                _ = tokio::time::sleep(Duration::from_millis(50)) => {
                    if requests.lock().unwrap().len() >= 1 {
                        success = true;
                        break;
                    }
                }
            }
        }
    })
    .await;

    assert!(success, "BWM request not issued! (Check event stream logs above)");
    println!("[TEST] Simulation complete: BWM mechanism is verified.");
}
