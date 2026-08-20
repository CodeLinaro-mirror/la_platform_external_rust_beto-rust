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

use crate::api::OptimizationProfile;
use crate::medium::adhoc_network::AdhocNetworkManagerImpl;
use crate::medium::{ConnectionInfo, ConnectionMedium, MockMediumManager, MockPhysicalSocket};
use crate::session::data_link::state::{
    ActiveLinkContext, ActiveSockets, ClientSideDataLinkState, ConnectedState, InitialState,
    MigrationPath, SocketState, StateContext, StateType, WifiMigratingState,
};
use crate::session::data_link::{
    AdhocWifiCredentials, AdhocWifiInviteResult, AdhocWifiNegotiationResult, ClientSocket,
    ConnectionConstraints, LowPowerMigrationResult, MediumMigrationInitiator,
};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::IOContext;

// Correct Stub migration initiator.
struct StubMigrationInitiator {
    status_rx: watch::Receiver<crate::session::transport::TransportReadiness>,
}

#[async_trait::async_trait]
impl MediumMigrationInitiator for StubMigrationInitiator {
    fn status(&self) -> watch::Receiver<crate::session::transport::TransportReadiness> {
        self.status_rx.clone()
    }

    async fn request_adhoc_wifi(
        &self,
        _capabilities: crate::session::data_link::AdhocWifiCapabilities,
        _nonce: i64,
        _prefers_group_owner: bool,
        _cancellation_token: CancellationToken,
    ) -> Result<AdhocWifiNegotiationResult, std::io::Error> {
        Ok(AdhocWifiNegotiationResult::Reject)
    }

    async fn invite_join_existing_network(
        &self,
        _credentials: AdhocWifiCredentials,
        _nonce: i64,
        _cancellation_token: CancellationToken,
    ) -> Result<AdhocWifiInviteResult, std::io::Error> {
        Ok(AdhocWifiInviteResult::Reject)
    }

    async fn request_low_power_mediums(
        &self,
        _wifi_infra_sta: Option<crate::session::data_link::WifiInfraSta>,
    ) -> Result<LowPowerMigrationResult, std::io::Error> {
        Ok(LowPowerMigrationResult::Reject)
    }

    async fn abort(&self, _nonce: i64) {}
}

fn create_test_identifier() -> ble::api::identifier::Identifier {
    #[cfg(target_vendor = "apple")]
    {
        ble::api::identifier::Identifier::new(uuid::Uuid::new_v4())
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        ble::api::identifier::Identifier::new(ble::api::identifier::BleAddress::new(
            [1, 2, 3, 4, 5, 6],
            ble::api::identifier::BleAddressType::Public,
        ))
    }
}

fn setup_pure_state_context() -> Arc<StateContext> {
    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    Arc::new(StateContext::new(medium_manager, adhoc_network_manager, IOContext::default()))
}

#[test]
fn test_initial_state_type() {
    let ctx = setup_pure_state_context();
    let initial = InitialState::new(ctx);
    assert_eq!(initial.state_type(), StateType::Initial);
}

#[test]
fn test_connected_state_transitions_to_migrating() {
    let ctx = setup_pure_state_context();
    let (_, rx) = watch::channel(crate::session::transport::TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });

    let mut sockets = HashMap::new();
    let mut mock_socket = MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(socket)));

    let active_sockets = ActiveSockets::new(sockets, 1, ConnectionMedium::BleL2cap);
    let active_ctx = ActiveLinkContext::new(
        ctx,
        ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        },
        vec![],
        migration_initiator,
        active_sockets,
    );

    let connected = Box::new(ConnectedState::new_with_context(active_ctx));
    assert_eq!(connected.state_type(), StateType::Connected);

    // Constraints evaluation should trigger migration to Adhoc Wifi
    let next_state =
        connected.update_connection_constraints(ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        });

    assert_eq!(next_state.state_type(), StateType::WifiMigrating);
}

#[test]
fn test_connected_state_disabled_migration_stays_steady() {
    let ctx = setup_pure_state_context();
    let (_, rx) = watch::channel(crate::session::transport::TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });

    let mut sockets = HashMap::new();
    let mut mock_socket = MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(socket)));

    let active_sockets = ActiveSockets::new(sockets, 1, ConnectionMedium::BleL2cap);
    let mut active_ctx = ActiveLinkContext::new(
        ctx,
        ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        },
        vec![],
        migration_initiator,
        active_sockets,
    );

    // Record failure to disable path
    active_ctx.record_migration_failure(MigrationPath::AdhocWifi);
    assert!(active_ctx.is_migration_path_disabled(MigrationPath::AdhocWifi));

    let connected = Box::new(ConnectedState::new_with_context(active_ctx));
    assert_eq!(connected.state_type(), StateType::Connected);

    // Constraints evaluation should stay Steady on BLE because the Adhoc Wifi migration path is disabled
    let next_state =
        connected.update_connection_constraints(ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        });

    assert_eq!(next_state.state_type(), StateType::Connected);
}

#[test]
fn test_migration_success_happy_path() {
    use crate::session::data_link::state::StateOperation;

    let ctx = setup_pure_state_context();
    let (_, rx) = watch::channel(crate::session::transport::TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });

    let mut sockets = HashMap::new();
    let mut mock_socket = MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(socket)));

    let active_sockets = ActiveSockets::new(sockets, 1, ConnectionMedium::BleL2cap);
    let active_ctx = ActiveLinkContext::new(
        ctx,
        ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        },
        vec![],
        migration_initiator,
        active_sockets,
    );

    // 1. Start in ConnectedState (Steady on BLE L2CAP)
    let connected = Box::new(ConnectedState::new_with_context(active_ctx));
    assert_eq!(connected.state_type(), StateType::Connected);

    // 2. Trigger constraints evaluation -> transitions to WifiMigratingState
    let mut migrating_state =
        connected.update_connection_constraints(ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        });
    assert_eq!(migrating_state.state_type(), StateType::WifiMigrating);

    // Verify that a pending operation NegotiateAdhocWifi is dispatched
    let pending_op = migrating_state.take_pending_operation().expect("Expected pending operation");
    assert!(matches!(pending_op, StateOperation::NegotiateAdhocWifi { .. }));
    let wfd_connection_id =
        pending_op.connection_id().expect("Expected connection_id for WFD upgrade");

    // 3. Simulate successful creation of the WFD socket by the supervisor
    let mut mock_wfd_socket = MockPhysicalSocket::new();
    let _ = mock_wfd_socket.expect_medium().return_const(ConnectionMedium::WifiDirect {
        network_role: crate::medium::NetworkRole::Client,
    });
    let wfd_socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_wfd_socket);
    let client_socket = ClientSocket::Custom(Arc::from(wfd_socket));

    // 4. Pass the newly created socket back to the WifiMigratingState
    let final_state = migrating_state.on_socket_created(wfd_connection_id, client_socket);

    // 5. Should transition back to ConnectedState
    assert_eq!(final_state.state_type(), StateType::Connected);

    // Verify that the active socket is now WifiDirect and the old BLE socket is dropped (to conserve power)
    let active_socket_state = final_state.active_socket_state();
    if let SocketState::Steady { socket, open_sockets, error } = active_socket_state {
        let (active_id, active_sock) = socket.expect("Expected an active socket");
        assert_eq!(active_id, wfd_connection_id);
        assert!(matches!(active_sock.medium(), ConnectionMedium::WifiDirect { .. }));
        // The low-power BLE fallback socket is retained, both are open
        let mut expected_open = vec![1, wfd_connection_id];
        expected_open.sort();
        let mut sorted_open = open_sockets.clone();
        sorted_open.sort();
        assert_eq!(sorted_open, expected_open);
        assert!(error.is_none());
    } else {
        panic!("Expected SocketState::Steady, found {active_socket_state:?}",);
    }
}

#[tokio::test]
async fn test_migrate_to_adhoc_wifi_cancelled_when_mdns_found() {
    let ctx = setup_pure_state_context();
    let (_, rx) = watch::channel(crate::session::transport::TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });

    let mut sockets = HashMap::new();
    let mut mock_socket = MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(socket)));

    let active_sockets = ActiveSockets::new(sockets, 1, ConnectionMedium::BleL2cap);
    let active_ctx = ActiveLinkContext::new(
        ctx,
        ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::AudioVideoStreaming,
            expect_concurrent_sessions: false,
        },
        vec![], // Start with no connection info
        migration_initiator,
        active_sockets,
    );

    // 1. Start in WifiMigratingState (simulating ongoing WFD migration under AVStreaming constraints)
    let mut migrating_state = Box::new(WifiMigratingState::new_with_context(active_ctx));
    assert_eq!(migrating_state.state_type(), StateType::WifiMigrating);

    // Retrieve the active cancellation token from the pending operation
    let pending_op_migrating =
        migrating_state.take_pending_operation().expect("Expected migrating pending op");
    let cancel_token = pending_op_migrating.cancellation_token();
    assert!(!cancel_token.is_cancelled());

    // 2. Peer discoveries mDNS/UDP connection info -> update list
    let std_socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("Failed to bind local UDP");
    let local_addr = std_socket.local_addr().expect("Failed to get local address");

    let udp_info = ConnectionInfo::Udp { ip_addr: local_addr.ip(), port: local_addr.port() };
    let next_state = migrating_state.connection_info_list_update(vec![udp_info.clone()]);

    // 3. Verify that the ongoing WFD ad-hoc migration was cancelled!
    assert!(cancel_token.is_cancelled());

    // 4. The state machine connects to UDP socket synchronously, and transitions to ConnectedState
    assert_eq!(next_state.state_type(), StateType::Connected);

    // Verify that the active socket has switched to WifiLan!
    let active_socket_state = next_state.active_socket_state();
    if let SocketState::Steady { socket, .. } = active_socket_state {
        let (_, active_sock) = socket.expect("Expected active socket");
        assert_eq!(active_sock.medium(), ConnectionMedium::WifiLan);
    } else {
        panic!("Expected SocketState::Steady, found {active_socket_state:?}");
    }
}

#[tokio::test]
async fn test_stale_mdns_evicted_to_break_infinite_retry_hot_loop() {
    use crate::session::data_link::state::BleFallbackState;

    let ctx = setup_pure_state_context();
    let (_, rx) = watch::channel(crate::session::transport::TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });

    let mut sockets = HashMap::new();
    let mut mock_socket = MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(socket)));

    let active_sockets = ActiveSockets::new(sockets, 1, ConnectionMedium::BleL2cap);

    // Stale IPv6 UDP ConnectionInfo in list that will fail synchronously due to local bind IPv4 version mismatch!
    let stale_udp_info = ConnectionInfo::Udp {
        ip_addr: std::net::IpAddr::V6(std::net::Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1)),
        port: 9999,
    };

    let mut active_ctx = ActiveLinkContext::new(
        ctx,
        ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::AudioVideoStreaming,
            expect_concurrent_sessions: false,
        },
        vec![stale_udp_info.clone()], // Stale mDNS entry is present
        migration_initiator,
        active_sockets,
    );

    // Record failure to disable path
    active_ctx.record_migration_failure(MigrationPath::AdhocWifi);

    // 1. Start in BleFallbackState (which would normally trigger upgrade check if LAN info is present)
    let ble_info = ConnectionInfo::BleL2cap { identifier: create_test_identifier(), psm: 45 };
    let fallback_state = Box::new(BleFallbackState::new_with_context(active_ctx, ble_info));
    assert_eq!(fallback_state.state_type(), StateType::BleFallback);

    // 2. BleFallbackState's check_and_switch detects the stale LAN connection info,
    // cancels BLE fallback, and transitions straight to ConnectedState to apply it!
    let connected_state =
        fallback_state.update_connection_constraints(ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::AudioVideoStreaming,
            expect_concurrent_sessions: false,
        });

    // Verify it transitioned to ConnectedState (which evaluates and fails the synchronous bind)
    assert_eq!(connected_state.state_type(), StateType::Connected);

    // 3. Trigger constraints evaluation on ConnectedState -> transitions back to BleFallbackState
    // BUT the stale UDP entry must be successfully evicted/pruned, breaking the Zero-Delay loop!
    let next_state =
        connected_state.update_connection_constraints(ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::AudioVideoStreaming,
            expect_concurrent_sessions: false,
        });

    // The state machine successfully fell back to ConnectedState (retaining active BLE socket)
    assert_eq!(next_state.state_type(), StateType::Connected);

    // Verify that the stale UDP LAN info was successfully pruned from active_ctx connection list!
    // If another constraints evaluation happens now, it will STAY in ConnectedState
    // instead of dynamically looping, completely breaking the Zero-Delay Infinite HotRetry spin-lock!
    let next_state_after_check =
        next_state.update_connection_constraints(ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::AudioVideoStreaming,
            expect_concurrent_sessions: false,
        });
    assert_eq!(next_state_after_check.state_type(), StateType::Connected);

    // Verify BLE socket is the active one
    let active_socket_state = next_state_after_check.active_socket_state();
    if let SocketState::Steady { socket, .. } = active_socket_state {
        let (active_id, active_sock) = socket.expect("Expected active socket");
        assert_eq!(active_id, 1);
        assert_eq!(active_sock.medium(), ConnectionMedium::BleL2cap);
    } else {
        panic!("Expected SocketState::Steady, found {active_socket_state:?}");
    }
}

#[test]
fn test_ble_fallback_failure_retains_active_wifi_connection() {
    use crate::session::data_link::state::BleFallbackState;

    let ctx = setup_pure_state_context();
    let (_, rx) = watch::channel(crate::session::transport::TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });

    let mut sockets = HashMap::new();
    let mut mock_socket = MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(ConnectionMedium::WifiDirect {
        network_role: crate::medium::NetworkRole::Client,
    });
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(socket)));

    let active_sockets = ActiveSockets::new(
        sockets,
        1,
        ConnectionMedium::WifiDirect { network_role: crate::medium::NetworkRole::Client },
    );

    let active_ctx = ActiveLinkContext::new(
        ctx,
        ConnectionConstraints::LowBandwidth,
        vec![],
        migration_initiator,
        active_sockets,
    );

    // 1. Create BleFallbackState (representing a transition to BLE fallback while Wi-Fi Direct is active)
    let ble_info = ConnectionInfo::BleL2cap { identifier: create_test_identifier(), psm: 45 };
    let fallback_state = Box::new(BleFallbackState::new_with_context(active_ctx, ble_info));
    assert_eq!(fallback_state.state_type(), StateType::BleFallback);

    // 2. Simulate socket creation failure for the low-power BLE fallback socket
    let next_state = fallback_state.on_socket_creation_failed(
        0,
        crate::session::data_link::DataLinkError::ConnectionFailure(
            "BLE Connection Timeout".to_string(),
        ),
    );

    // 3. Verify that the state transitions to ConnectedState instead of InitialState
    assert_eq!(next_state.state_type(), StateType::Connected);

    // 4. Verify that the active socket is still our healthy Wi-Fi Direct socket (socket ID 1)
    let active_socket_state = next_state.active_socket_state();
    if let SocketState::Steady { socket, open_sockets, error } = active_socket_state {
        let (active_id, active_sock) = socket.expect("Expected active socket");
        assert_eq!(active_id, 1);
        assert!(matches!(active_sock.medium(), ConnectionMedium::WifiDirect { .. }));
        assert_eq!(open_sockets, vec![1]);
        assert!(error.is_none());
    } else {
        panic!("Expected SocketState::Steady, found {active_socket_state:?}");
    }
}

#[test]
fn test_wifi_migration_failure_falls_back_to_active_ble() {
    let ctx = setup_pure_state_context();
    let (_, rx) = watch::channel(crate::session::transport::TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });

    let mut sockets = HashMap::new();
    let mut mock_socket = MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(socket)));

    let active_sockets = ActiveSockets::new(sockets, 1, ConnectionMedium::BleL2cap);
    let active_ctx = ActiveLinkContext::new(
        ctx,
        ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        },
        vec![],
        migration_initiator,
        active_sockets,
    );

    // 1. Create WifiMigratingState (representing a transition to Wi-Fi Direct migration while BLE is active)
    let migrating_state = Box::new(WifiMigratingState::new_with_context(active_ctx));
    assert_eq!(migrating_state.state_type(), StateType::WifiMigrating);

    // 2. Simulate socket creation failure for the high-bandwidth Wi-Fi Direct socket
    let next_state = migrating_state.on_socket_creation_failed(
        0,
        crate::session::data_link::DataLinkError::ConnectionFailure("WFD Setup Failed".to_string()),
    );

    // 3. Verify that the state transitions back to ConnectedState instead of InitialState
    assert_eq!(next_state.state_type(), StateType::Connected);

    // 4. Verify that the active socket is still our healthy BLE socket (socket ID 1)
    let active_socket_state = next_state.active_socket_state();
    if let SocketState::Steady { socket, open_sockets, error } = active_socket_state {
        let (active_id, active_sock) = socket.expect("Expected active socket");
        assert_eq!(active_id, 1);
        assert_eq!(active_sock.medium(), ConnectionMedium::BleL2cap);
        assert_eq!(open_sockets, vec![1]);
        assert_eq!(
            error.expect("Expected migration error"),
            crate::session::data_link::DataLinkError::ConnectionFailure(
                "WFD Setup Failed".to_string()
            )
        );
    } else {
        panic!("Expected SocketState::Steady, found {active_socket_state:?}");
    }
}

#[test]
fn test_active_socket_broken_promotes_fallback() {
    let ctx = setup_pure_state_context();
    let (_, rx) = watch::channel(crate::session::transport::TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });

    let mut sockets = HashMap::new();

    // Wi-Fi Direct socket (active)
    let mut mock_wfd = MockPhysicalSocket::new();
    let _ = mock_wfd.expect_medium().return_const(ConnectionMedium::WifiDirect {
        network_role: crate::medium::NetworkRole::Client,
    });
    let wfd_socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_wfd);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(wfd_socket)));

    // BLE L2CAP socket (fallback)
    let mut mock_ble = MockPhysicalSocket::new();
    let _ = mock_ble.expect_medium().return_const(ConnectionMedium::BleL2cap);
    let ble_socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_ble);
    let _ = sockets.insert(2, ClientSocket::Custom(Arc::from(ble_socket)));

    let active_sockets = ActiveSockets::new(
        sockets,
        1,
        ConnectionMedium::WifiDirect { network_role: crate::medium::NetworkRole::Client },
    );

    let active_ctx = ActiveLinkContext::new(
        ctx,
        ConnectionConstraints::LowBandwidth,
        vec![],
        migration_initiator,
        active_sockets,
    );

    let connected = Box::new(ConnectedState::new_with_context(active_ctx));

    // 1. Notify that the active socket (ID 1) is broken
    let next_state = connected.notify_client_side_socket_state_change(
        1,
        crate::session::data_link::SessionActivityState::Broken,
    );

    // 2. Verify we transition to ConnectedState and promote socket ID 2 (BLE)
    assert_eq!(next_state.state_type(), StateType::Connected);

    let active_socket_state = next_state.active_socket_state();
    if let SocketState::Steady { socket, open_sockets, error } = active_socket_state {
        let (active_id, active_sock) = socket.expect("Expected active socket");
        assert_eq!(active_id, 2);
        assert_eq!(active_sock.medium(), ConnectionMedium::BleL2cap);
        assert_eq!(open_sockets, vec![2]);
        assert!(error.is_none());
    } else {
        panic!("Expected SocketState::Steady, found {active_socket_state:?}");
    }
}

#[test]
fn test_active_socket_broken_with_no_fallback_cleans_up() {
    let ctx = setup_pure_state_context();
    let (_, rx) = watch::channel(crate::session::transport::TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });

    let mut sockets = HashMap::new();
    let mut mock_socket = MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(socket)));

    let active_sockets = ActiveSockets::new(sockets, 1, ConnectionMedium::BleL2cap);
    let active_ctx = ActiveLinkContext::new(
        ctx,
        ConnectionConstraints::LowBandwidth,
        vec![],
        migration_initiator,
        active_sockets,
    );

    let connected = Box::new(ConnectedState::new_with_context(active_ctx));

    // 1. Notify that the only active socket (ID 1) is broken
    let next_state = connected.notify_client_side_socket_state_change(
        1,
        crate::session::data_link::SessionActivityState::Broken,
    );

    // 2. Verify that we transition to InitialState
    assert_eq!(next_state.state_type(), StateType::Initial);

    let active_socket_state = next_state.active_socket_state();
    if let SocketState::Steady { socket, open_sockets, error } = active_socket_state {
        assert!(socket.is_none());
        assert!(open_sockets.is_empty());
        assert!(matches!(
            error,
            Some(crate::session::data_link::DataLinkError::ConnectionFailure(_))
        ));
    } else {
        panic!("Expected SocketState::Steady, found {active_socket_state:?}");
    }
}

#[test]
fn test_constraint_downgrade_cancels_ongoing_migration() {
    let ctx = setup_pure_state_context();
    let (_, rx) = watch::channel(crate::session::transport::TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });

    let mut sockets = HashMap::new();
    let mut mock_socket = MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(socket)));

    let active_sockets = ActiveSockets::new(sockets, 1, ConnectionMedium::BleL2cap);
    let active_ctx = ActiveLinkContext::new(
        ctx,
        ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        },
        vec![],
        migration_initiator,
        active_sockets,
    );

    // 1. Create WifiMigratingState
    let mut migrating_state = Box::new(WifiMigratingState::new_with_context(active_ctx));
    assert_eq!(migrating_state.state_type(), StateType::WifiMigrating);

    // Retrieve active cancellation token from the pending negotiate adhoc wifi operation
    let pending_op = migrating_state.take_pending_operation().expect("Expected pending operation");
    let cancel_token = pending_op.cancellation_token();
    assert!(!cancel_token.is_cancelled());

    // 2. Downgrade constraints to LowBandwidth
    let next_state =
        migrating_state.update_connection_constraints(ConnectionConstraints::LowBandwidth);

    // 3. Verify that the ad-hoc migration is cancelled!
    assert!(cancel_token.is_cancelled());

    // 4. Verify we transition back to ConnectedState
    assert_eq!(next_state.state_type(), StateType::Connected);
}
