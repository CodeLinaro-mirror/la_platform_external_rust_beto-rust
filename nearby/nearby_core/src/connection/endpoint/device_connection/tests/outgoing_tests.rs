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

use crate::connection::endpoint::adhoc_network::AdhocNetworkManager;
use crate::connection::endpoint::device_connection::outgoing::device_link::OutgoingDeviceLinkImpl;
use crate::connection::endpoint::device_connection::outgoing::{
    OutgoingDeviceLink, OutgoingDeviceLinkState,
};
use crate::connection::endpoint::protocol::{
    BwmNegotiationEvent, SignalingChannel, UpgradeCapability, UpgradeCredentials, UpgradeResponse,
};
use crate::connection::endpoint::tests::fakes::{
    FakeCommunicationProtocolImpl, FakeSignalingChannel, SignalingChannelFuncCall,
};
use crate::connection::tests::fakes::FakePhysicalSocket;
use crate::connection::ConnectionError;
use crate::fakes::medium::{FakeMediumManager, FakeNetwork};
use crate::medium::{ConnectionInfo, MediumError, NetworkInfo, NetworkRole, NetworkType};
use crate::{ConnectionConstraints, ConnectionTopologyConstraints};
use ble::api::identifier::Identifier;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, LazyLock};

static TEST_LOCK: LazyLock<AsyncMutex<()>> = LazyLock::new(Default::default);

#[cfg(not(target_vendor = "apple"))]
use ble::api::identifier::{BleAddress, BleAddressType};
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::{timeout, Duration};
use uuid::Uuid;

#[cfg(target_vendor = "apple")]
fn create_ble_identifier() -> Identifier {
    Identifier::new(Uuid::new_v4())
}

#[cfg(not(target_vendor = "apple"))]
fn create_ble_identifier() -> Identifier {
    Identifier::new(BleAddress::new([1, 2, 3, 4, 5, 6], BleAddressType::Random))
}

fn init_logging() {
    let _ = env_logger::builder().is_test(true).try_init();
}

const TEST_TIMEOUT: Duration = Duration::from_secs(10);

#[tokio::test(start_paused = true)]
async fn test_outgoing_device_link_update_constraints() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    // 1. Verify that if there is no connection info, update_constraints enters Pending state.
    let result = link.update_constraints(ConnectionConstraints::LowBandwidth).await;
    assert_eq!(result, Ok(()));
    assert_eq!(*state_rx.borrow_and_update(), OutgoingDeviceLinkState::None);

    // 2. Sets connection info. This should automatically trigger the pending connection.
    let tcp_info =
        ConnectionInfo::Tcp { ip_addr: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), port: 1234 };
    link.update_connection_info(vec![tcp_info]).await;

    // After update_connection_info, it should have automatically connected because it was Pending
    let current_state = state_rx.borrow_and_update().clone();
    if let OutgoingDeviceLinkState::PhysicalLinkEstablished { medium, .. } = current_state {
        assert_eq!(medium, crate::medium::ConnectionMedium::WifiLan);
    } else {
        panic!("Expected PhysicalLinkEstablished state, got {current_state:?}");
    }

    // 3. Verify subsequent update_constraints also works.
    let result = link.update_constraints(ConnectionConstraints::LowBandwidth).await;
    assert!(result.is_ok());
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_device_link_bind_signaling_channel() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    timeout(TEST_TIMEOUT, async {
        let medium_manager = Arc::new(FakeMediumManager::new());
        let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
            medium_manager.clone(),
            Arc::new(FakeCommunicationProtocolImpl::new()),
        )));
        let migration_lock = Arc::new(AsyncMutex::new(()));

        let mut link = OutgoingDeviceLinkImpl::new(
            medium_manager.clone(),
            adhoc_network_manager,
            migration_lock,
            vec![],
        );

        let mut state_rx = link.state_receiver();

        // 1. Move to PhysicalLinkEstablished
        let tcp_info =
            ConnectionInfo::Tcp { ip_addr: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), port: 1234 };
        link.update_connection_info(vec![tcp_info]).await;
        let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;

        assert!(matches!(
            *state_rx.borrow_and_update(),
            OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }
        ));

        // 2. Bind signaling channel
        let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
            Arc::new(AsyncMutex::new(Box::new(FakeSignalingChannel::new())));
        link.bind_signaling_channel(signaling_channel).await;

        // 3. Verify state is Connected
        let current_state = state_rx.borrow_and_update().clone();
        if let OutgoingDeviceLinkState::Connected { medium, best_effort, .. } = current_state {
            assert_eq!(medium, crate::medium::ConnectionMedium::WifiLan);
            assert!(best_effort);
        } else {
            panic!("Expected Connected state, got {current_state:?}");
        }
    })
    .await
    .expect("Test timed out");
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_device_link_notify_medium_failed() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    // 1. Move to Connected
    let tcp_info =
        ConnectionInfo::Tcp { ip_addr: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), port: 1234 };
    link.update_connection_info(vec![tcp_info]).await;
    let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;
    let fake_signaling_channel = FakeSignalingChannel::new();
    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(fake_signaling_channel.clone())));
    link.bind_signaling_channel(signaling_channel).await;

    assert!(matches!(*state_rx.borrow_and_update(), OutgoingDeviceLinkState::Connected { .. }));

    // 2. Notify medium failed
    link.notify_medium_failed().await;

    // 3. Verify state is still Connected (after reconnection)
    let current_state = state_rx.borrow_and_update().clone();
    if let OutgoingDeviceLinkState::Connected {
        medium, best_effort, client_connection_info, ..
    } = current_state
    {
        assert_eq!(medium, crate::medium::ConnectionMedium::WifiLan);
        assert!(best_effort);

        // 4. Verify that reconnect was called on the signaling channel
        assert_eq!(
            fake_signaling_channel.last_func_call(),
            Some(SignalingChannelFuncCall::Reconnect(
                client_connection_info.to_client_connection_method()
            ))
        );
    } else {
        panic!("Expected Connected state, got {current_state:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_device_link_disconnect() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    // 1. Disconnect from PhysicalLinkEstablished
    let tcp_info =
        ConnectionInfo::Tcp { ip_addr: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), port: 1234 };
    link.update_connection_info(vec![tcp_info]).await;
    let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;

    assert!(matches!(
        *state_rx.borrow_and_update(),
        OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }
    ));

    link.disconnect().await;
    assert_eq!(*state_rx.borrow_and_update(), OutgoingDeviceLinkState::None);

    // 2. Disconnect from Connected
    let tcp_info =
        ConnectionInfo::Tcp { ip_addr: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), port: 1234 };
    link.update_connection_info(vec![tcp_info]).await;
    let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;
    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(FakeSignalingChannel::new())));
    link.bind_signaling_channel(signaling_channel).await;

    assert!(matches!(*state_rx.borrow_and_update(), OutgoingDeviceLinkState::Connected { .. }));

    link.disconnect().await;
    assert_eq!(*state_rx.borrow_and_update(), OutgoingDeviceLinkState::None);
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_device_link_connect_l2cap_success() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    let ble_id = create_ble_identifier();
    let l2cap_info = ConnectionInfo::BleL2cap { identifier: ble_id, psm: 1234 };
    link.update_connection_info(vec![l2cap_info]).await;

    // Set up fake socket for success
    medium_manager.set_connect_result(Ok(Box::new(FakePhysicalSocket::new())));

    let result = link.update_constraints(ConnectionConstraints::LowBandwidth).await;
    assert!(result.is_ok());

    // It should be in Connecting state initially (since BLE connection is async)
    // Wait for PhysicalLinkEstablished
    let mut current_state = state_rx.borrow().clone();
    while !matches!(current_state, OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }) {
        state_rx.changed().await.unwrap();
        current_state = state_rx.borrow().clone();
    }

    if let OutgoingDeviceLinkState::PhysicalLinkEstablished { medium, .. } = current_state {
        assert_eq!(medium, crate::medium::ConnectionMedium::BleL2cap);
    } else {
        panic!("Expected PhysicalLinkEstablished state, got {current_state:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_device_link_connect_l2cap_failed() {
    let _lock = TEST_LOCK.lock().await;
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    let ble_id = create_ble_identifier();
    let l2cap_info = ConnectionInfo::BleL2cap { identifier: ble_id, psm: 1234 };
    link.update_connection_info(vec![l2cap_info.clone()]).await;

    // Set up fake result for failure
    medium_manager.set_connect_result(Err(MediumError::UnsupportedBroadcastMedium));

    let result = link.update_constraints(ConnectionConstraints::LowBandwidth).await;
    assert!(result.is_ok());

    // It should be in Connecting state initially
    // Wait for Failed
    let mut current_state = state_rx.borrow().clone();
    while !matches!(current_state, OutgoingDeviceLinkState::Failed { .. }) {
        state_rx.changed().await.unwrap();
        current_state = state_rx.borrow().clone();
    }

    if let OutgoingDeviceLinkState::Failed { e } = current_state {
        assert_eq!(
            e,
            ConnectionError::ConnectionFailed {
                info: l2cap_info,
                description: MediumError::UnsupportedBroadcastMedium.to_string()
            }
        );
    } else {
        panic!("Expected Failed state, got {current_state:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_device_link_migration_to_wifi_lan() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    // 1. Connect via BLE L2CAP first
    let ble_id = create_ble_identifier();
    let l2cap_info = ConnectionInfo::BleL2cap { identifier: ble_id, psm: 1234 };
    link.update_connection_info(vec![l2cap_info]).await;

    medium_manager.set_connect_result(Ok(Box::new(FakePhysicalSocket::new())));
    let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;

    // Wait for PhysicalLinkEstablished
    let mut current_state = state_rx.borrow().clone();
    while !matches!(current_state, OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }) {
        state_rx.changed().await.unwrap();
        current_state = state_rx.borrow().clone();
    }

    // 2. Bind signaling channel to move to Connected state
    let fake_signaling_channel = FakeSignalingChannel::new();
    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(fake_signaling_channel.clone())));
    link.bind_signaling_channel(signaling_channel).await;

    if let OutgoingDeviceLinkState::Connected { medium, .. } = state_rx.borrow_and_update().clone()
    {
        assert_eq!(medium, crate::medium::ConnectionMedium::BleL2cap);
    } else {
        panic!("Expected Connected state via BLE, got {current_state:?}");
    }

    // 3. Update connection info to include WiFi LAN
    let tcp_info =
        ConnectionInfo::Tcp { ip_addr: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), port: 1234 };
    link.update_connection_info(vec![tcp_info]).await;

    // 4. Verify it migrates to WiFi LAN
    let current_state = state_rx.borrow_and_update().clone();
    if let OutgoingDeviceLinkState::Connected { medium, .. } = current_state {
        assert_eq!(medium, crate::medium::ConnectionMedium::WifiLan);
    } else {
        panic!("Expected Connected state via WiFi LAN, got {current_state:?}");
    }

    // 5. Verify that reconnect was called on the signaling channel
    assert!(matches!(
        fake_signaling_channel.last_func_call(),
        Some(SignalingChannelFuncCall::Reconnect(_))
    ));
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_device_link_migration_to_adhoc_wifi() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    // 1. Connect via BLE L2CAP first
    let ble_id = create_ble_identifier();
    let l2cap_info = ConnectionInfo::BleL2cap { identifier: ble_id, psm: 1234 };
    link.update_connection_info(vec![l2cap_info]).await;

    medium_manager.set_connect_result(Ok(Box::new(FakePhysicalSocket::new())));
    let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;

    // Wait for PhysicalLinkEstablished
    let mut current_state = state_rx.borrow().clone();
    while !matches!(current_state, OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }) {
        state_rx.changed().await.unwrap();
        current_state = state_rx.borrow().clone();
    }

    // 2. Prepare for Migration (Setup event channel BEFORE binding)
    let fake_signaling_channel = FakeSignalingChannel::new();
    let event_sender = fake_signaling_channel.get_event_sender();
    // 3. Bind signaling channel to move to Connected state
    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(fake_signaling_channel.clone())));
    link.bind_signaling_channel(signaling_channel).await;

    if let OutgoingDeviceLinkState::Connected { medium, .. } = state_rx.borrow_and_update().clone()
    {
        assert_eq!(medium, crate::medium::ConnectionMedium::BleL2cap);
    } else {
        panic!("Expected Connected state via BLE, got {current_state:?}");
    }

    // 4. Configure Medium Manager
    let fake_network = FakeNetwork::new(NetworkInfo {
        network_type: NetworkType::WifiDirect,
        network_role: NetworkRole::Host,
        ip_address: IpAddr::V4(Ipv4Addr::new(192, 168, 49, 1)),
    });
    medium_manager.set_host_network_result(Ok(Box::new(fake_network)));
    medium_manager.set_select_optimal_wifi_frequency_result(Ok(2412));
    medium_manager.set_available_wifi_mediums(vec![NetworkType::WifiDirect]);
    medium_manager.set_available_wifi_frequencies(vec![2412]);

    // 5. Trigger Migration
    let _ = link
        .update_constraints(ConnectionConstraints::HighBandwidth {
            ip_network: true,
            mobility: false,
            topology: ConnectionTopologyConstraints::HostRoleRequired,
        })
        .await;

    // 6. Verify negotiation initiated
    let mut request_sent = false;
    for _ in 0..10 {
        if let Some(SignalingChannelFuncCall::SendUpgradeRequest(..)) =
            fake_signaling_channel.last_func_call()
        {
            request_sent = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(request_sent, "SendUpgradeRequest not called");

    // 7. Inject response
    let credentials = UpgradeCredentials::WifiDirect {
        ssid: "DIRECT-test".to_string(),
        password: "password".to_string(),
        frequency: 2412,
    };
    event_sender
        .send(BwmNegotiationEvent::UpgradeResponse {
            response: UpgradeResponse::Client { credentials },
        })
        .await
        .unwrap();

    // 8. Inject MediumJoined (simulating peer joined)
    let peer_addr: SocketAddr = "192.168.49.2:12345".parse().unwrap();
    event_sender.send(BwmNegotiationEvent::MediumJoined { socket_addr: peer_addr }).await.unwrap();

    // 9. Verify reconnection
    let mut reconnected = false;
    for _ in 0..10 {
        if let Some(SignalingChannelFuncCall::Reconnect(_)) =
            fake_signaling_channel.last_func_call()
        {
            reconnected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(reconnected, "Reconnect not called");

    // 10. Verify Final State
    let current_state = state_rx.borrow_and_update().clone();
    if let OutgoingDeviceLinkState::Connected { medium, .. } = current_state {
        if let crate::medium::ConnectionMedium::WifiDirect { network_role } = medium {
            assert_eq!(network_role, NetworkRole::Host);
        } else {
            panic!("Expected WifiDirect medium, got {medium:?}");
        }
    } else {
        panic!("Expected Connected state, got {current_state:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_device_link_migration_to_existing_adhoc_wifi() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    // 1. Create an existing network in the manager (We are already hosting)
    let network_info = NetworkInfo {
        network_type: NetworkType::WifiDirect,
        network_role: NetworkRole::Host,
        ip_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
    };
    let fake_network = Box::new(FakeNetwork::new(network_info));
    medium_manager.set_host_network_result(Ok(fake_network));

    let _existing_handle = AdhocNetworkManager::request_network(
        adhoc_network_manager.clone(),
        crate::connection::endpoint::adhoc_network::NetworkRequest::Host(
            crate::medium::NetworkHostConfig::WifiDirect {
                ssid: "existing_ssid".to_string(),
                password: "existing_password".to_string(),
                frequency: Some(2412),
            },
        ),
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .unwrap();

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    // 2. Connect via BLE L2CAP first
    let ble_id = create_ble_identifier();
    let l2cap_info = ConnectionInfo::BleL2cap { identifier: ble_id, psm: 1234 };
    link.update_connection_info(vec![l2cap_info]).await;

    medium_manager.set_connect_result(Ok(Box::new(FakePhysicalSocket::new())));
    let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;

    // Wait for PhysicalLinkEstablished
    let mut current_state = state_rx.borrow().clone();
    while !matches!(current_state, OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }) {
        state_rx.changed().await.unwrap();
        current_state = state_rx.borrow().clone();
    }

    // 3. Prepare for Migration
    let fake_signaling_channel = FakeSignalingChannel::new();
    let event_sender = fake_signaling_channel.get_event_sender();
    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(fake_signaling_channel.clone())));
    link.bind_signaling_channel(signaling_channel).await;

    if let OutgoingDeviceLinkState::Connected { medium, .. } = state_rx.borrow_and_update().clone()
    {
        assert_eq!(medium, crate::medium::ConnectionMedium::BleL2cap);
    } else {
        panic!("Expected Connected state via BLE, got {current_state:?}");
    }

    medium_manager.set_available_wifi_mediums(vec![NetworkType::WifiDirect]);
    medium_manager.set_available_wifi_frequencies(vec![2412]);

    // 4. Trigger Migration
    let _ = link
        .update_constraints(ConnectionConstraints::HighBandwidth {
            ip_network: true,
            mobility: false,
            topology: ConnectionTopologyConstraints::HostRoleRequired,
        })
        .await;

    // 5. Verify negotiation initiated WITH EXISTING NETWORK CAPABILITY
    let mut request_sent = false;
    for _ in 0..10 {
        if let Some(SignalingChannelFuncCall::SendUpgradeRequest(capability, _nonce)) =
            fake_signaling_channel.last_func_call()
        {
            if let UpgradeCapability::HasExistingNetwork(UpgradeCredentials::WifiDirect {
                ssid,
                password,
                frequency,
            }) = capability
            {
                assert_eq!(ssid, "existing_ssid");
                assert_eq!(password, "existing_password");
                assert_eq!(frequency, 2412);
                request_sent = true;
                break;
            } else {
                panic!("Expected HasExistingNetwork capability, got {capability:?}");
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(request_sent, "SendUpgradeRequest not called with correct existing network capability");

    // 6. Inject response (peer joins our existing network)
    event_sender
        .send(BwmNegotiationEvent::UpgradeResponse { response: UpgradeResponse::Join })
        .await
        .unwrap();

    // 7. Inject MediumJoined (simulating peer joined)
    let peer_addr: SocketAddr = "127.0.0.1:12345".parse().unwrap();
    event_sender.send(BwmNegotiationEvent::MediumJoined { socket_addr: peer_addr }).await.unwrap();

    // 8. Verify reconnection
    let mut reconnected = false;
    for _ in 0..10 {
        if let Some(SignalingChannelFuncCall::Reconnect(_)) =
            fake_signaling_channel.last_func_call()
        {
            reconnected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(reconnected, "Reconnect not called");

    // 9. Verify Final State
    let current_state = state_rx.borrow_and_update().clone();
    if let OutgoingDeviceLinkState::Connected { medium, .. } = current_state {
        if let crate::medium::ConnectionMedium::WifiDirect { network_role } = medium {
            assert_eq!(network_role, NetworkRole::Host);
        } else {
            panic!("Expected WifiDirect medium, got {medium:?}");
        }
    } else {
        panic!("Expected Connected state, got {current_state:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_migration_fails_when_already_client() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    // 1. Create an existing network in the manager where we are a CLIENT
    let network_info = NetworkInfo {
        network_type: NetworkType::WifiDirect,
        network_role: NetworkRole::Client,
        ip_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
    };
    let fake_network = Box::new(FakeNetwork::new(network_info));
    medium_manager.set_join_network_result(Ok(fake_network));

    let _existing_handle = AdhocNetworkManager::request_network(
        adhoc_network_manager.clone(),
        crate::connection::endpoint::adhoc_network::NetworkRequest::Client(
            crate::medium::NetworkClientConfig::WifiDirect {
                ssid: "existing_ssid".to_string(),
                password: "existing_password".to_string(),
                frequency: 2412,
            },
        ),
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .unwrap();

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    // 2. Connect via BLE L2CAP first
    let ble_id = create_ble_identifier();
    let l2cap_info = ConnectionInfo::BleL2cap { identifier: ble_id, psm: 1234 };
    link.update_connection_info(vec![l2cap_info]).await;

    medium_manager.set_connect_result(Ok(Box::new(FakePhysicalSocket::new())));
    let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;

    // Wait for PhysicalLinkEstablished
    let mut current_state = state_rx.borrow().clone();
    while !matches!(current_state, OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }) {
        state_rx.changed().await.unwrap();
        current_state = state_rx.borrow().clone();
    }

    // 3. Bind signaling channel
    let fake_signaling_channel = FakeSignalingChannel::new();
    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(fake_signaling_channel.clone())));
    link.bind_signaling_channel(signaling_channel).await;

    if let OutgoingDeviceLinkState::Connected { medium, .. } = state_rx.borrow_and_update().clone()
    {
        assert_eq!(medium, crate::medium::ConnectionMedium::BleL2cap);
    } else {
        panic!("Expected Connected state via BLE");
    }

    medium_manager.set_available_wifi_mediums(vec![NetworkType::WifiDirect]);
    medium_manager.set_available_wifi_frequencies(vec![2412]);

    // 4. Trigger Migration
    let _ = link
        .update_constraints(ConnectionConstraints::HighBandwidth {
            ip_network: true,
            mobility: false,
            topology: ConnectionTopologyConstraints::HostRoleRequired,
        })
        .await;

    // 5. Verify the migration fails quickly without sending an UpgradeRequest
    // because we cannot host a network while already a client.
    tokio::time::sleep(Duration::from_millis(200)).await;

    // Ensure no UpgradeRequest was sent
    assert!(!matches!(
        fake_signaling_channel.last_func_call(),
        Some(SignalingChannelFuncCall::SendUpgradeRequest(..))
    ));

    // Verify it stays Connected on BLE but best_effort is now true
    let current_state = state_rx.borrow_and_update().clone();
    if let OutgoingDeviceLinkState::Connected { medium, best_effort, .. } = current_state {
        assert_eq!(medium, crate::medium::ConnectionMedium::BleL2cap);
        assert!(best_effort, "Should fallback to best effort after migration aborts");
    } else {
        panic!("Expected Connected state, got {current_state:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_migration_rejected_by_peer() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    // 1. Connect via BLE L2CAP first
    let ble_id = create_ble_identifier();
    let l2cap_info = ConnectionInfo::BleL2cap { identifier: ble_id, psm: 1234 };
    link.update_connection_info(vec![l2cap_info]).await;

    medium_manager.set_connect_result(Ok(Box::new(FakePhysicalSocket::new())));
    let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;

    // Wait for PhysicalLinkEstablished
    let mut current_state = state_rx.borrow().clone();
    while !matches!(current_state, OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }) {
        state_rx.changed().await.unwrap();
        current_state = state_rx.borrow().clone();
    }

    // 2. Bind signaling channel
    let fake_signaling_channel = FakeSignalingChannel::new();
    let event_sender = fake_signaling_channel.get_event_sender();
    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(fake_signaling_channel.clone())));
    link.bind_signaling_channel(signaling_channel).await;

    medium_manager.set_available_wifi_mediums(vec![NetworkType::WifiDirect]);
    medium_manager.set_available_wifi_frequencies(vec![2412]);

    // 3. Trigger Migration
    let _ = link
        .update_constraints(ConnectionConstraints::HighBandwidth {
            ip_network: true,
            mobility: false,
            topology: ConnectionTopologyConstraints::HostRoleRequired,
        })
        .await;

    // 4. Verify negotiation initiated
    let mut request_sent = false;
    for _ in 0..10 {
        if let Some(SignalingChannelFuncCall::SendUpgradeRequest(..)) =
            fake_signaling_channel.last_func_call()
        {
            request_sent = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(request_sent, "SendUpgradeRequest not called");

    // 5. Inject Rejection Response (Peer refuses)
    use crate::connection::endpoint::protocol::BwmRejectReason;
    event_sender
        .send(BwmNegotiationEvent::UpgradeResponse {
            response: UpgradeResponse::Reject(BwmRejectReason::Busy),
        })
        .await
        .unwrap();

    // 6. Verify graceful fallback to original medium
    tokio::time::sleep(Duration::from_millis(200)).await;

    let current_state = state_rx.borrow_and_update().clone();
    if let OutgoingDeviceLinkState::Connected { medium, best_effort, .. } = current_state {
        assert_eq!(medium, crate::medium::ConnectionMedium::BleL2cap, "Should revert to BLE");
        assert!(best_effort, "Should mark as best_effort after rejection");
    } else {
        panic!("Expected Connected state via BLE, got {current_state:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn test_outgoing_migration_direct_connect_failed_graceful_fallback() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    // 1. Connect via BLE L2CAP first
    let ble_id = create_ble_identifier();
    let l2cap_info = ConnectionInfo::BleL2cap { identifier: ble_id, psm: 1234 };
    link.update_connection_info(vec![l2cap_info]).await;

    medium_manager.set_connect_result(Ok(Box::new(FakePhysicalSocket::new())));
    let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;

    // Wait for PhysicalLinkEstablished (BLE)
    let mut current_state = state_rx.borrow().clone();
    while !matches!(current_state, OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }) {
        state_rx.changed().await.unwrap();
        current_state = state_rx.borrow().clone();
    }

    // 2. Bind signaling channel to move to Connected state
    let fake_signaling_channel = FakeSignalingChannel::new();
    let event_sender = fake_signaling_channel.get_event_sender();
    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(fake_signaling_channel.clone())));
    link.bind_signaling_channel(signaling_channel).await;

    // Wait for Connected (BLE)
    while !matches!(
        *state_rx.borrow(),
        OutgoingDeviceLinkState::Connected {
            medium: crate::medium::ConnectionMedium::BleL2cap,
            ..
        }
    ) {
        state_rx.changed().await.unwrap();
    }

    // 3. Migrate to Adhoc WiFi (High Bandwidth)
    let fake_network = FakeNetwork::new(NetworkInfo {
        network_type: NetworkType::WifiDirect,
        network_role: NetworkRole::Host,
        ip_address: IpAddr::V4(Ipv4Addr::new(192, 168, 49, 1)),
    });
    medium_manager.set_host_network_result(Ok(Box::new(fake_network)));
    medium_manager.set_select_optimal_wifi_frequency_result(Ok(2412));
    medium_manager.set_available_wifi_mediums(vec![NetworkType::WifiDirect]);
    medium_manager.set_available_wifi_frequencies(vec![2412]);

    let _ = link
        .update_constraints(ConnectionConstraints::HighBandwidth {
            ip_network: true,
            mobility: false,
            topology: ConnectionTopologyConstraints::HostRoleRequired,
        })
        .await;

    // Wait for SendUpgradeRequest
    let mut request_sent = false;
    for _ in 0..20 {
        if let Some(SignalingChannelFuncCall::SendUpgradeRequest(..)) =
            fake_signaling_channel.last_func_call()
        {
            request_sent = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(request_sent, "SendUpgradeRequest not called");

    // Inject negotiation events to complete migration
    let credentials = UpgradeCredentials::WifiDirect {
        ssid: "DIRECT-test".to_string(),
        password: "password".to_string(),
        frequency: 2412,
    };
    event_sender
        .send(BwmNegotiationEvent::UpgradeResponse {
            response: UpgradeResponse::Client { credentials },
        })
        .await
        .unwrap();
    let peer_addr: SocketAddr = "192.168.49.2:12345".parse().unwrap();
    event_sender.send(BwmNegotiationEvent::MediumJoined { socket_addr: peer_addr }).await.unwrap();

    // Wait for migration to complete (state change to WifiDirect)
    while !matches!(
        *state_rx.borrow(),
        OutgoingDeviceLinkState::Connected {
            medium: crate::medium::ConnectionMedium::WifiDirect { .. },
            ..
        }
    ) {
        state_rx.changed().await.unwrap();
    }

    // 4. Update constraints back to LowBandwidth.
    // This should trigger a migration attempt back to BLE because BLE is preferred for LowBandwidth
    // when we are currently on a high bandwidth medium.

    // Set up the NEXT connect call to FAIL.
    medium_manager.set_connect_result(Err(MediumError::ConnectionFailed("refused".to_string())));

    // Use a gate to ensure we control when the failure happens
    let (tx, rx) = tokio::sync::oneshot::channel();
    medium_manager.set_connect_gate(rx);

    let _ = link.update_constraints(ConnectionConstraints::LowBandwidth).await;

    // Trigger the failure
    let _ = tx.send(());

    // 5. Verify it stays on WifiDirect because BLE failed
    // We wait a bit to ensure the failure task had time to run.
    tokio::time::sleep(Duration::from_millis(200)).await;

    let current_state = state_rx.borrow().clone();
    if let OutgoingDeviceLinkState::Connected { medium, .. } = current_state {
        assert!(
            matches!(medium, crate::medium::ConnectionMedium::WifiDirect { .. }),
            "Should stay on WifiDirect, got {medium:?}"
        );
    } else {
        panic!("Expected Connected state via WifiDirect, got {current_state:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn test_connecting_state_connection_info_update_without_mdns() {
    let _lock = TEST_LOCK.lock().await;
    init_logging();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link = OutgoingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager,
        migration_lock,
        vec![],
    );

    let mut state_rx = link.state_receiver();

    // 1. Initial connection with BLE info.
    let ble_info_1 = ConnectionInfo::BleL2cap { identifier: create_ble_identifier(), psm: 1234 };
    link.update_connection_info(vec![ble_info_1.clone()]).await;

    // Set up a gate so we can pause the connection.
    let (tx, rx) = tokio::sync::oneshot::channel();
    medium_manager.set_connect_gate(rx);
    medium_manager.set_connect_result(Ok(Box::new(FakePhysicalSocket::new())));

    // Start connecting.
    let result = link.update_constraints(ConnectionConstraints::LowBandwidth).await;
    assert_eq!(result, Ok(()));

    // Wait a bit to ensure it's in Connecting state.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(matches!(*state_rx.borrow_and_update(), OutgoingDeviceLinkState::Connecting));

    // 2. TRIGGER THE BUG: Update connection info with MORE BLE info while it's still connecting.
    let ble_info_2 = ConnectionInfo::BleL2cap { identifier: create_ble_identifier(), psm: 5678 };
    link.update_connection_info(vec![ble_info_1.clone(), ble_info_2.clone()]).await;

    // VERIFY stay Connecting.
    let current_state = state_rx.borrow_and_update().clone();
    assert!(
        matches!(current_state, OutgoingDeviceLinkState::Connecting),
        "State should remain Connecting, but got {current_state:?}"
    );

    // Complete the connection.
    let _ = tx.send(());
    // Give some time for the connection task to finish.
    tokio::time::sleep(Duration::from_millis(200)).await;

    // Verify it's now PhysicalLinkEstablished (or Connected).
    let final_state = state_rx.borrow_and_update().clone();
    assert!(
        matches!(
            final_state,
            OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }
                | OutgoingDeviceLinkState::Connected { .. }
        ),
        "Expected Connected state, but got {final_state:?}"
    );
}
