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

//! Integration tests for 1:M connection scenarios.

use ble::api::identifier::{BleAddress, Identifier};
use identity_manager::api::MockIdentityManager;
use nearby_core::connection::CommunicationProtocol;
use nearby_core::fakes::create_mock_socket;
use nearby_core::fakes::medium::{FakeMediumManager, FakeNetwork};
use nearby_core::medium::{
    BroadcastingNetwork, NetworkInfo, NetworkRole, NetworkType, ScanEvent, ScanId, ScanMedium,
    ScanResult, ScannedConnectionInfo,
};
use nearby_core::service::BetoCoreService;
use nearby_core::{
    ConnectionConstraints, ConnectionRequest, ConnectionTopologyConstraints, DiscoveryEvent,
    DiscoveryProtocol, DiscoveryRequest, ServiceId, VisibilityScope,
};
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

#[cfg(target_vendor = "apple")]
fn ble_id(_addr: [u8; 6]) -> Identifier {
    Identifier::new(uuid::Uuid::new_v4())
}

#[cfg(not(target_vendor = "apple"))]
fn ble_id(addr: [u8; 6]) -> Identifier {
    Identifier::new(BleAddress::new(addr, ble::api::identifier::BleAddressType::Random))
}

#[tokio::test]
#[allow(clippy::panic, clippy::unwrap_used, clippy::expect_used)]
async fn test_one_to_many_bandwidth_upgrade_reuse() {
    let _ = env_logger::builder().is_test(true).try_init();

    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let temp_dir = tempfile::tempdir().unwrap();
        unified_protocol_common::setup_common_file_paths(
            temp_dir.path().to_path_buf(),
            temp_dir.path().to_path_buf(),
        );

        // 1. Setup Environment
        let fake_medium = Arc::new(FakeMediumManager::new());
        let (_active_tx, active_rx) = mpsc::channel(10);
        fake_medium.set_active_server_sockets_receiver(active_rx);
        let (broad_tx, broad_rx) = mpsc::channel(10);
        fake_medium.set_broadcasting_networks_receiver(broad_rx);

        let mut identity_manager = MockIdentityManager::new();
        let _ = identity_manager.expect_discovery_credentials_changed().returning(move || Ok(()));
        let _ = identity_manager
            .expect_get_private_group_discovery_credential_book()
            .returning(|| Err(identity_manager::errors::CredentialsError::InvalidVisibilityScope));
        let _ = identity_manager.expect_local_device_name().returning(|| "test".to_string());
        let _ = identity_manager
            .expect_local_device_type()
            .returning(|| nearby_core::DeviceType::Phone);
        let _ = identity_manager
            .expect_local_device_id()
            .returning(|| identity_manager::types::StableDeviceId::new([0; 16]));
        let _ = identity_manager
            .expect_local_broadcast_session_id()
            .returning(|| identity_manager::types::BroadcastSessionId::new([0; 5]));

        let identity_manager = Arc::new(identity_manager);
        let service = BetoCoreService::create_service_for_testing(
            fake_medium.clone(),
            identity_manager.clone(),
        );
        let client = service.new_client();

        // 2. Start Discovery
        let mut discovery_handle = client
            .start_discovery(DiscoveryRequest::new(
                DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
                nearby_core::DiscoveryPriority::Active,
                VisibilityScope::Everyone,
                None,
                HashSet::new(),
            ))
            .await
            .unwrap();
        let mut discovery_events = discovery_handle.events().unwrap();

        let addr1 = [1, 1, 1, 1, 1, 1];
        let ble_id1 = ble_id(addr1);
        fake_medium.inject_scan_event(ScanEvent::Discovered {
            id: ScanId(1),
            result: ScanResult {
                advertising_content: Arc::new(vec![0x01]),
                content_type_hint: identity_codec::types::ContentTypeHint::Up,
                scanned_connection_info: Some(ScannedConnectionInfo::Ble { identifier: ble_id1 }),
                medium: ScanMedium::Ble,
            },
        });

        let event = discovery_events.recv().await.unwrap();
        let discovered_a1 =
            if let DiscoveryEvent::Discovered { device } = event { device } else { panic!() };

        let socket1 = create_mock_socket();
        fake_medium.set_connect_result_for_id(ble_id1.as_bytes().to_vec(), Ok(Box::new(socket1)));
        let _handle1 = client
            .connect(
                &discovered_a1,
                ConnectionRequest::new(ConnectionConstraints::LowBandwidth, None, None),
            )
            .await
            .unwrap();

        // 3. Manually simulate that D is now Hosting a WiFi Direct network
        let wifi_direct_info = NetworkInfo {
            network_type: NetworkType::WifiDirect,
            network_role: NetworkRole::Host,
            ip_address: std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 49, 1)),
        };
        let (_, broadcast_state_rx) = watch::channel(true);
        let hosting_event = BroadcastingNetwork {
            network: Box::new(FakeNetwork::new(wifi_direct_info)),
            broadcast_state: broadcast_state_rx,
            communication_protocol: CommunicationProtocol::Unified,
        };
        broad_tx.send(hosting_event).await.unwrap();

        tokio::time::sleep(std::time::Duration::from_millis(200)).await;

        // 4. Discover A2 while D is hosting
        let addr2 = [2, 2, 2, 2, 2, 2];
        let ble_id2 = ble_id(addr2);
        fake_medium.inject_scan_event(ScanEvent::Discovered {
            id: ScanId(2),
            result: ScanResult {
                advertising_content: Arc::new(vec![0x02]),
                content_type_hint: identity_codec::types::ContentTypeHint::Up,
                scanned_connection_info: Some(ScannedConnectionInfo::Ble { identifier: ble_id2 }),
                medium: ScanMedium::Ble,
            },
        });

        let event = discovery_events.recv().await.unwrap();
        let discovered_a2 =
            if let DiscoveryEvent::Discovered { device } = event { device } else { panic!() };

        let socket2 = create_mock_socket();
        fake_medium.set_connect_result_for_id(ble_id2.as_bytes().to_vec(), Ok(Box::new(socket2)));

        // Prepare join result in case Core decides to reuse GO
        let wifi_client_info = NetworkInfo {
            network_type: NetworkType::WifiDirect,
            network_role: NetworkRole::Client,
            ip_address: std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 49, 2)),
        };
        fake_medium.set_join_network_result(Ok(Box::new(FakeNetwork::new(wifi_client_info))));

        let request2 = ConnectionRequest::new(
            ConnectionConstraints::HighBandwidth {
                ip_network: true,
                mobility: false,
                topology: ConnectionTopologyConstraints::None,
            },
            None,
            None,
        );

        let _handle2 =
            client.connect(&discovered_a2, request2).await.expect("Failed to connect A2");

        let _ = temp_dir;
    })
    .await
    .expect("Test timed out");
}
