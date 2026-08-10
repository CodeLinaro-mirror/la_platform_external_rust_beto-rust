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

use crate::api::{AuthenticationResult, OptimizationProfile, ServiceId, SessionConfig};
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::medium::{ConnectionInfo, MockMediumManager, MockPhysicalSocket};
use crate::session::data_link::ClientSideLinkResult;
use crate::session::data_link::{
    ClientSocket, ConnectionConstraints, ConnectionPath, MockDataLinkFactory, MockDeviceDataLink,
    MockMediumMigrationInitiator, MockMediumMigrationResponder,
};
use crate::session::session_manager::SessionManagerImpl;
use crate::session::transport::{
    ClientPeerTransport, MockClientPeerTransport, MockServerPeerTransport, MockTransportFactory,
    ServerPeerTransport,
};
use crate::session::SessionManager;
use identity_manager::types::StableDeviceId;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

struct TestHarness {
    session_manager: SessionManagerImpl,
    #[allow(dead_code)]
    connection_info_tx: watch::Sender<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
}

fn setup(
    mut data_link_factory: MockDataLinkFactory,
    transport_factory: MockTransportFactory,
) -> TestHarness {
    data_link_factory
        .expect_take_incoming_connection_receiver()
        .returning(|| Some(mpsc::channel(1).1));
    let medium_manager = Arc::new(MockMediumManager::new());
    let (connection_info_tx, connection_info_rx) = watch::channel(HashMap::new());

    let session_manager = SessionManagerImpl::new_with_factory(
        Box::new(data_link_factory),
        Box::new(transport_factory),
        medium_manager,
        connection_info_rx,
    );

    TestHarness { session_manager, connection_info_tx }
}

fn mock_socket() -> MockPhysicalSocket {
    let mut mock_socket = MockPhysicalSocket::new();
    mock_socket.expect_medium().returning(|| crate::medium::ConnectionMedium::BleL2cap);
    mock_socket
}

async fn send_data_link_result(
    tx: &Arc<tokio::sync::Mutex<mpsc::Sender<ClientSideLinkResult>>>,
    request_id: u64,
) {
    let socket = mock_socket();
    let (update, _) = ConnectionPath::new(1, ClientSocket::Custom(Arc::new(socket)));
    let _ = tx
        .lock()
        .await
        .send(ClientSideLinkResult { request_id, client_side_link: Some(update), error: None })
        .await;
}

fn mock_device_dl_base(
) -> (MockDeviceDataLink, Arc<tokio::sync::Mutex<mpsc::Sender<ClientSideLinkResult>>>) {
    let mut mock_device_dl = MockDeviceDataLink::new();
    let (tx, rx) = mpsc::channel(1);
    let mut rx_opt = Some(rx);
    mock_device_dl.expect_take_client_side_link_update_receiver().returning(move || rx_opt.take());
    mock_device_dl.expect_disconnect().returning(|| Box::pin(async move {}));
    let tx = Arc::new(tokio::sync::Mutex::new(tx));
    (mock_device_dl, tx)
}

fn expect_constraint(
    mock_device_dl: &mut MockDeviceDataLink,
    tx: Arc<tokio::sync::Mutex<mpsc::Sender<ClientSideLinkResult>>>,
    constraint: ConnectionConstraints,
    times: Option<usize>,
) {
    let mut exp = mock_device_dl.expect_update_connection_constraints();
    exp = exp.with(mockall::predicate::always(), mockall::predicate::eq(constraint));
    if let Some(n) = times {
        exp = exp.times(n);
    }
    exp.returning(move |request_id, _| {
        let tx_inner = tx.clone();
        tokio::spawn(async move {
            send_data_link_result(&tx_inner, request_id).await;
        });
        Box::pin(async move {})
    });
}

fn expect_constraint_none(
    mock_device_dl: &mut MockDeviceDataLink,
    tx: Arc<tokio::sync::Mutex<mpsc::Sender<ClientSideLinkResult>>>,
    constraint: ConnectionConstraints,
    times: Option<usize>,
) {
    let mut exp = mock_device_dl.expect_update_connection_constraints();
    exp = exp.with(mockall::predicate::always(), mockall::predicate::eq(constraint));
    if let Some(n) = times {
        exp = exp.times(n);
    }
    exp.returning(move |request_id, _| {
        let tx_inner = tx.clone();
        tokio::spawn(async move {
            let _ = tx_inner
                .lock()
                .await
                .send(ClientSideLinkResult { request_id, client_side_link: None, error: None })
                .await;
        });
        Box::pin(async move {})
    });
}

fn mock_client_peer_transport(update_times: Option<usize>) -> MockClientPeerTransport {
    let mut mock_transport = MockClientPeerTransport::new();
    let has_client = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let has_client_clone = has_client.clone();
    mock_transport.expect_active_client_available().returning(move || {
        let val = has_client_clone.load(std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move { val })
    });

    let has_client_clone3 = has_client.clone();
    mock_transport.expect_take_active_client_and_disconnect().returning(move || {
        has_client_clone3.store(false, std::sync::atomic::Ordering::SeqCst);
        None
    });
    mock_transport.expect_close_client_session().returning(|_, _| Box::pin(async move { Ok(()) }));
    mock_transport.expect_create_and_authenticate_client_session().returning(|_, _, _, _| {
        Box::pin(async move {
            Ok(crate::session::transport::SessionAuthenticationResult::Authenticated)
        })
    });
    let mut exp = mock_transport.expect_update_with_new_socket();
    if let Some(n) = update_times {
        exp = exp.times(n);
    }
    let has_client_clone2 = has_client.clone();
    exp.returning(move |client_link| {
        if client_link.is_some() {
            has_client_clone2.store(true, std::sync::atomic::Ordering::SeqCst);
        } else {
            has_client_clone2.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        Box::pin(async move { Ok(()) })
    });
    mock_transport
        .expect_take_migration_initiator()
        .returning(|| Some(Box::new(MockMediumMigrationInitiator::new())));
    mock_transport.expect_set_identity_handle().returning(|_| Box::pin(async move {}));
    mock_transport
}

fn mock_server_peer_transport() -> MockServerPeerTransport {
    let mut mock_transport = MockServerPeerTransport::new();
    mock_transport
        .expect_take_migration_responder()
        .returning(|| Some(Box::new(MockMediumMigrationResponder::new())));
    mock_transport.expect_take_incoming_server_session_rx().returning(|| None);
    mock_transport.expect_has_active_peer_connection().returning(|| false);
    mock_transport
}

fn mock_transport_factory(
    create_times: Option<usize>,
    update_times: Option<usize>,
) -> MockTransportFactory {
    let mut mock_transport_factory = MockTransportFactory::new();
    mock_transport_factory.expect_take_server_shutdown_receiver().returning(|| None);
    mock_transport_factory.expect_has_active_servers().returning(|| false);
    mock_transport_factory
        .expect_take_incoming_peer_connection_receiver()
        .returning(|| Some(tokio::sync::mpsc::channel(1).1));
    let mut expectation = mock_transport_factory.expect_create_peer_transport_client();
    if let Some(n) = create_times {
        expectation = expectation.times(n);
    }
    expectation.returning(move |_, _| {
        let transport_box: Box<dyn ClientPeerTransport> =
            Box::new(mock_client_peer_transport(update_times));
        transport_box
    });
    mock_transport_factory.expect_create_peer_transport_server().returning(move |_, _| {
        let transport_box: Box<dyn ServerPeerTransport> = Box::new(mock_server_peer_transport());
        transport_box
    });
    mock_transport_factory
}

/// Tests that creating a small message session (which requires low bandwidth) succeeds.
///
/// **What it tests:**
/// - Outgoing data link creation with `LowBandwidth` constraints.
/// - L4 Client transport setup using `create_peer_transport_client` over the bootstrapped link.
/// - Successful authentication and creation of a small message session.
///
/// **Expected outcome:**
/// - A small message session is established and returned as `AuthenticationResult::Authenticated`.
#[tokio::test]
async fn test_create_small_message_session_success() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([1; 16]));
    let service_id = ServiceId::from(uuid::Uuid::from_u128(1));

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        expect_constraint(&mut mock_device_dl, tx, ConnectionConstraints::LowBandwidth, Some(1));
        Box::new(mock_device_dl)
    });

    let mock_transport_factory = mock_transport_factory(Some(1), Some(2));

    let harness = setup(mock_dl_factory, mock_transport_factory);

    let result = harness
        .session_manager
        .create_session(
            service_id,
            device_id,
            None,
            OptimizationProfile::SmallMessage,
            SessionConfig::default(),
            CancellationToken::new(),
        )
        .await;

    assert!(result.is_ok());
    let auth_res = result.unwrap();
    assert!(matches!(auth_res, AuthenticationResult::Authenticated { .. }));
}

/// Tests that creating a high bandwidth session (which requires high bandwidth optimization) succeeds.
///
/// **What it tests:**
/// - Bootstrap update sequence (from `LowBandwidth` to `HighBandwidth` constraints).
/// - Aggregation of `HighBandwidth` connection constraints.
/// - Creation of high-bandwidth transport over physical mediums.
///
/// **Expected outcome:**
/// - A high bandwidth session is established and returned as `AuthenticationResult::Authenticated`.
#[tokio::test]
async fn test_create_high_bandwidth_session_success() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([2; 16]));
    let service_id = ServiceId::from(uuid::Uuid::from_u128(2));
    let optimization_profile = OptimizationProfile::BulkTransfer;
    let expected_high_constraint = ConnectionConstraints::HighBandwidth {
        optimization_profile,
        expect_concurrent_sessions: true,
    };

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        expect_constraint(&mut mock_device_dl, tx, expected_high_constraint, Some(1));
        Box::new(mock_device_dl)
    });

    let mock_transport_factory = mock_transport_factory(Some(1), Some(2));

    let harness = setup(mock_dl_factory, mock_transport_factory);

    let result = harness
        .session_manager
        .create_session(
            service_id,
            device_id,
            None,
            optimization_profile,
            SessionConfig::new(true, None, None),
            CancellationToken::new(),
        )
        .await;

    assert!(result.is_ok());
    let auth_res = result.unwrap();
    assert!(matches!(auth_res, AuthenticationResult::Authenticated { .. }));
}

/// Tests that multiple client sessions created for the *same* remote device reuse the same physical connection.
///
/// **What it tests:**
/// - Creation of a small message session first, followed by a high bandwidth session for the same device.
/// - That `DataLinkFactory::new_outgoing` and `TransportFactory::create_peer_transport_client` are only called *once* due to sharing.
///
/// **Expected outcome:**
/// - Both sessions are created successfully, reusing the underlying transport and data link layers.
#[tokio::test]
async fn test_session_reuse() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([3; 16]));
    let service_id1 = ServiceId::from(uuid::Uuid::from_u128(3));
    let service_id2 = ServiceId::from(uuid::Uuid::from_u128(4));
    let optimization_profile = OptimizationProfile::BulkTransfer;
    let expected_high_constraint = ConnectionConstraints::HighBandwidth {
        optimization_profile,
        expect_concurrent_sessions: true,
    };

    let mut mock_dl_factory = MockDataLinkFactory::default();
    // We expect new_outgoing to be called exactly ONCE despite creating two sessions for the same device.
    mock_dl_factory.expect_create().times(1).returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        expect_constraint(&mut mock_device_dl, tx, expected_high_constraint, Some(1));
        Box::new(mock_device_dl)
    });

    // We expect create_peer_transport_client to be called exactly ONCE, and update_with_new_socket 2 times.
    let mock_transport_factory = mock_transport_factory(Some(1), Some(3));

    let harness = setup(mock_dl_factory, mock_transport_factory);

    let result1 = harness
        .session_manager
        .create_session(
            service_id1,
            device_id.clone(),
            None,
            OptimizationProfile::SmallMessage,
            SessionConfig::default(),
            CancellationToken::new(),
        )
        .await;
    assert!(result1.is_ok());

    let result2 = harness
        .session_manager
        .create_session(
            service_id2,
            device_id,
            None,
            optimization_profile,
            SessionConfig::new(true, None, None),
            CancellationToken::new(),
        )
        .await;
    assert!(result2.is_ok());
}

/// Tests that the session manager cleans up physical links and transports via RAII when all active sessions are dropped.
///
/// **What it tests:**
/// - Creating a small message session and a high bandwidth session for the same device (making 2 active sessions).
/// - Dropping the first session (1 session remains active, transport remains active).
/// - Dropping the second session (0 sessions remain active, triggers async disconnect of data link and clears client transport).
///
/// **Expected outcome:**
/// - The device session is removed from the active sessions map when the last active session is dropped.
#[tokio::test]
async fn test_session_raii_teardown() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([4; 16]));
    let service_id1 = ServiceId::from(uuid::Uuid::from_u128(4));
    let service_id2 = ServiceId::from(uuid::Uuid::from_u128(5));
    let optimization_profile = OptimizationProfile::BulkTransfer;

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::HighBandwidth {
                optimization_profile,
                expect_concurrent_sessions: true,
            },
            Some(1),
        );
        expect_constraint(
            &mut mock_device_dl,
            tx,
            ConnectionConstraints::HighBandwidth {
                optimization_profile,
                expect_concurrent_sessions: true,
            },
            Some(1),
        );
        Box::new(mock_device_dl)
    });

    let mock_transport_factory = mock_transport_factory(Some(1), Some(4));

    let harness = setup(mock_dl_factory, mock_transport_factory);

    let res1 = harness
        .session_manager
        .create_session(
            service_id1,
            device_id.clone(),
            None,
            OptimizationProfile::SmallMessage,
            SessionConfig::default(),
            CancellationToken::new(),
        )
        .await;
    assert!(res1.is_ok());
    let AuthenticationResult::Authenticated { session: session1, .. } = res1.unwrap() else {
        panic!("Expected Authenticated");
    };

    let res2 = harness
        .session_manager
        .create_session(
            service_id2,
            device_id.clone(),
            None,
            optimization_profile,
            SessionConfig::new(true, None, None),
            CancellationToken::new(),
        )
        .await;
    assert!(res2.is_ok());
    let AuthenticationResult::Authenticated { session: session2, .. } = res2.unwrap() else {
        panic!("Expected Authenticated");
    };

    // Verify device session is present in active_device_sessions
    assert!(harness.session_manager.is_device_session_active(&device_id));

    // Dropping session1 triggers RAII teardown of session1 but device session remains active
    drop(session1);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(harness.session_manager.is_device_session_active(&device_id));

    // Dropping session2 triggers RAII teardown of session2 and removes device session
    drop(session2);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!harness.session_manager.is_device_session_active(&device_id));
}

/// Tests that connection constraints are properly aggregated and updated as sessions are created or closed.
///
/// **What it tests:**
/// - Transition sequence of constraints:
///   1. `LowBandwidth` constraint is set when the first small message session is created.
///   2. Constraint is upgraded to `HighBandwidth` when a concurrent high-bandwidth session is added.
///   3. Constraint is downgraded back to `LowBandwidth` when the high-bandwidth session is dropped.
///
/// **Expected outcome:**
/// - The mock L2 data link receives the expected sequence of constraint updates (`LowBandwidth` -> `HighBandwidth` -> `LowBandwidth`).
#[tokio::test]
async fn test_update_constraint_triggers() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([7; 16]));
    let service_id1 = ServiceId::from(uuid::Uuid::from_u128(10));
    let service_id2 = ServiceId::from(uuid::Uuid::from_u128(11));
    let optimization_profile = OptimizationProfile::BulkTransfer;
    let expected_high_constraint = ConnectionConstraints::HighBandwidth {
        optimization_profile,
        expect_concurrent_sessions: true,
    };

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().times(1).returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            Some(2),
        );
        expect_constraint(&mut mock_device_dl, tx.clone(), expected_high_constraint, Some(1));
        expect_constraint(&mut mock_device_dl, tx, ConnectionConstraints::LowBandwidth, Some(1));
        Box::new(mock_device_dl)
    });

    let mock_transport_factory = mock_transport_factory(Some(1), Some(4));

    let harness = setup(mock_dl_factory, mock_transport_factory);

    // 1. Create small message session (LowBandwidth)
    let res1 = harness
        .session_manager
        .create_session(
            service_id1,
            device_id.clone(),
            None,
            OptimizationProfile::SmallMessage,
            SessionConfig::default(),
            CancellationToken::new(),
        )
        .await;
    assert!(res1.is_ok());
    let _session1 = res1.unwrap();

    // 2. Create high bandwidth session (upgrades to HighBandwidth)
    let res2 = harness
        .session_manager
        .create_session(
            service_id2,
            device_id.clone(),
            None,
            optimization_profile,
            SessionConfig::new(true, None, None),
            CancellationToken::new(),
        )
        .await;
    let AuthenticationResult::Authenticated { session: session2, .. } = res2.unwrap() else {
        panic!("Expected Authenticated");
    };

    // 3. Drop high bandwidth session (downgrades to LowBandwidth)
    drop(session2);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
}

/// Tests that concurrent attempts to create sessions for the *same* remote device are serialized cleanly.
///
/// **What it tests:**
/// - Spawning two concurrent tasks to create a small message session and a high bandwidth session respectively for the same device.
/// - Thread-safety and synchronization of internal locks during concurrent bootstrapping.
///
/// **Expected outcome:**
/// - Both concurrent sessions are created successfully without panic or race conditions.
#[tokio::test]
async fn test_concurrent_session_creation_same_device() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([8; 16]));
    let service_id1 = ServiceId::from(uuid::Uuid::from_u128(10));
    let service_id2 = ServiceId::from(uuid::Uuid::from_u128(11));
    let optimization_profile = OptimizationProfile::BulkTransfer;
    let expected_high_constraint = ConnectionConstraints::HighBandwidth {
        optimization_profile,
        expect_concurrent_sessions: true,
    };

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().times(1).returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        // In a concurrent setup, it can be called with LowBandwidth or HighBandwidth depending on how they interleave.
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            None,
        );
        expect_constraint(&mut mock_device_dl, tx, expected_high_constraint, None);
        Box::new(mock_device_dl)
    });

    // We expect create_peer_transport_client to be called exactly ONCE, and update_with_new_socket any number of times.
    let mock_transport_factory = mock_transport_factory(Some(1), None);

    let harness = Arc::new(setup(mock_dl_factory, mock_transport_factory));

    let h1 = harness.clone();
    let d1 = device_id.clone();
    let t1 = tokio::spawn(async move {
        h1.session_manager
            .create_session(
                service_id1,
                d1,
                None,
                OptimizationProfile::SmallMessage,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
    });

    let h2 = harness.clone();
    let d2 = device_id.clone();
    let t2 = tokio::spawn(async move {
        h2.session_manager
            .create_session(
                service_id2,
                d2,
                None,
                optimization_profile,
                SessionConfig::new(true, None, None),
                CancellationToken::new(),
            )
            .await
    });

    let (res1, res2) = tokio::join!(t1, t2);
    assert!(res1.unwrap().is_ok());
    assert!(res2.unwrap().is_ok());
}

/// Tests that concurrent session creations for *different* devices proceed independently and successfully.
///
/// **What it tests:**
/// - Spawning two concurrent tasks to create sessions for two different remote devices.
/// - That separate `DeviceSession` contexts are created and bootstrapped in parallel.
///
/// **Expected outcome:**
/// - Both sessions are established successfully in parallel.
#[tokio::test]
async fn test_concurrent_session_creation_different_devices() {
    let device_id1 = DeviceUniqueId::Stable(StableDeviceId::new([9; 16]));
    let device_id2 = DeviceUniqueId::Stable(StableDeviceId::new([10; 16]));
    let service_id1 = ServiceId::from(uuid::Uuid::from_u128(10));
    let service_id2 = ServiceId::from(uuid::Uuid::from_u128(11));

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().times(2).returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        expect_constraint(&mut mock_device_dl, tx, ConnectionConstraints::LowBandwidth, None);
        Box::new(mock_device_dl)
    });

    // 2 devices, each creates a small message session.
    // Each device transport client is created once, and updated 1 time.
    let mock_transport_factory = mock_transport_factory(Some(2), Some(2));

    let harness = Arc::new(setup(mock_dl_factory, mock_transport_factory));

    let h1 = harness.clone();
    let d1 = device_id1.clone();
    let t1 = tokio::spawn(async move {
        h1.session_manager
            .create_session(
                service_id1,
                d1,
                None,
                OptimizationProfile::SmallMessage,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
    });

    let h2 = harness.clone();
    let d2 = device_id2.clone();
    let t2 = tokio::spawn(async move {
        h2.session_manager
            .create_session(
                service_id2,
                d2,
                None,
                OptimizationProfile::SmallMessage,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
    });

    let (res1, res2) = tokio::join!(t1, t2);
    assert!(res1.unwrap().is_ok());
    assert!(res2.unwrap().is_ok());
}

fn expect_constraint_pending(
    mock_device_dl: &mut MockDeviceDataLink,
    tx: Arc<tokio::sync::Mutex<mpsc::Sender<ClientSideLinkResult>>>,
    constraint: ConnectionConstraints,
    times: Option<usize>,
) {
    let mut exp = mock_device_dl.expect_update_connection_constraints();
    exp = exp.with(mockall::predicate::always(), mockall::predicate::eq(constraint));
    if let Some(n) = times {
        exp = exp.times(n);
    }
    exp.returning(move |_, _| {
        let _tx_holder = tx.clone();
        // Do nothing; never send a result to tx.
        // This keeps the oneshot receiver pending, simulating an ongoing connection attempt.
        Box::pin(async move {})
    });
}

/// Tests that calling create_small_message_session with an already cancelled token fails immediately.
#[tokio::test]
async fn test_create_session_cancelled_fast_path() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([11; 16]));
    let service_id = ServiceId::from(uuid::Uuid::from_u128(12));

    let mock_dl_factory = MockDataLinkFactory::default();
    let mut mock_transport_factory = MockTransportFactory::new();
    mock_transport_factory
        .expect_take_incoming_peer_connection_receiver()
        .returning(|| Some(tokio::sync::mpsc::channel(1).1));
    mock_transport_factory.expect_take_server_shutdown_receiver().returning(|| None);
    mock_transport_factory.expect_has_active_servers().returning(|| false);
    let harness = setup(mock_dl_factory, mock_transport_factory);

    let cancel_token = CancellationToken::new();
    cancel_token.cancel();

    let result = harness
        .session_manager
        .create_session(
            service_id,
            device_id.clone(),
            None,
            OptimizationProfile::SmallMessage,
            SessionConfig::default(),
            cancel_token,
        )
        .await;

    match result {
        Err(crate::session::SessionError::Cancelled) => {}
        _ => panic!("Expected Err(Cancelled), got {:?}", result.is_ok()),
    }
    assert!(!harness.session_manager.is_device_session_active(&device_id));
}

/// Tests that backing out / cancelling a session creation while a connection update is pending
/// correctly yields a Cancelled error and triggers RAII cleanup of the device session.
#[tokio::test]
async fn test_create_session_cancelled_during_connection() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([12; 16]));
    let service_id = ServiceId::from(uuid::Uuid::from_u128(13));

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        expect_constraint_pending(
            &mut mock_device_dl,
            tx,
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        Box::new(mock_device_dl)
    });

    let mock_transport_factory = mock_transport_factory(Some(1), None);
    let harness = setup(mock_dl_factory, mock_transport_factory);

    let cancel_token = CancellationToken::new();
    let cancel_token_clone = cancel_token.clone();

    let h = Arc::new(harness);
    let h_clone = h.clone();
    let d = device_id.clone();

    let session_task = tokio::spawn(async move {
        h_clone
            .session_manager
            .create_session(
                service_id,
                d,
                None,
                OptimizationProfile::SmallMessage,
                SessionConfig::default(),
                cancel_token_clone,
            )
            .await
    });

    // Allow the session task to enter the connection wait state
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // Verify the device session is active in the session manager's map
    assert!(h.session_manager.is_device_session_active(&device_id));

    // Trigger cancellation
    cancel_token.cancel();

    // Await the session creation task
    let result = session_task.await.unwrap();
    match result {
        Err(crate::session::SessionError::Cancelled) => {}
        _ => panic!("Expected Err(Cancelled), got {:?}", result.is_ok()),
    }

    // Allow RAII cleanup a moment to complete
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // Verify that SessionCleanupGuard successfully cleaned up the device session
    assert!(!h.session_manager.is_device_session_active(&device_id));
}

fn expect_constraint_partial_fallback(
    mock_device_dl: &mut MockDeviceDataLink,
    tx: Arc<tokio::sync::Mutex<mpsc::Sender<ClientSideLinkResult>>>,
    constraint: ConnectionConstraints,
    times: Option<usize>,
) {
    let mut exp = mock_device_dl.expect_update_connection_constraints();
    exp = exp.with(mockall::predicate::always(), mockall::predicate::eq(constraint));
    if let Some(n) = times {
        exp = exp.times(n);
    }
    exp.returning(move |request_id, _| {
        let tx_inner = tx.clone();
        tokio::spawn(async move {
            let socket = mock_socket();
            let (update, _) = ConnectionPath::new(1, ClientSocket::Custom(Arc::new(socket)));
            let _ = tx_inner
                .lock()
                .await
                .send(ClientSideLinkResult {
                    request_id,
                    client_side_link: Some(update),
                    error: Some(crate::session::data_link::DataLinkError::ConnectionFailure(
                        "partial fallback".to_string(),
                    )),
                })
                .await;
        });
        Box::pin(async move {})
    });
}

fn expect_constraint_complete_failure(
    mock_device_dl: &mut MockDeviceDataLink,
    tx: Arc<tokio::sync::Mutex<mpsc::Sender<ClientSideLinkResult>>>,
    constraint: ConnectionConstraints,
    times: Option<usize>,
) {
    let mut exp = mock_device_dl.expect_update_connection_constraints();
    exp = exp.with(mockall::predicate::always(), mockall::predicate::eq(constraint));
    if let Some(n) = times {
        exp = exp.times(n);
    }
    exp.returning(move |request_id, _| {
        let tx_inner = tx.clone();
        tokio::spawn(async move {
            let _ = tx_inner
                .lock()
                .await
                .send(ClientSideLinkResult {
                    request_id,
                    client_side_link: None,
                    error: Some(crate::session::data_link::DataLinkError::ConnectionFailure(
                        "complete failure".to_string(),
                    )),
                })
                .await;
        });
        Box::pin(async move {})
    });
}

/// Tests that when a data link update fails with a partial fallback (error is Some, but client_side_link is Some),
/// high bandwidth requests fail while low bandwidth sessions remain active.
#[tokio::test]
async fn test_data_link_partial_fallback() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([13; 16]));
    let service_id1 = ServiceId::from(uuid::Uuid::from_u128(14));
    let service_id2 = ServiceId::from(uuid::Uuid::from_u128(15));
    let optimization_profile = OptimizationProfile::BulkTransfer;
    let expected_high_constraint = ConnectionConstraints::HighBandwidth {
        optimization_profile,
        expect_concurrent_sessions: true,
    };

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().times(1).returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        expect_constraint_partial_fallback(
            &mut mock_device_dl,
            tx.clone(),
            expected_high_constraint,
            Some(1),
        );
        expect_constraint(&mut mock_device_dl, tx, ConnectionConstraints::LowBandwidth, Some(1));
        Box::new(mock_device_dl)
    });

    let mock_transport_factory = mock_transport_factory(Some(1), Some(3));
    let harness = setup(mock_dl_factory, mock_transport_factory);

    let res1 = harness
        .session_manager
        .create_session(
            service_id1,
            device_id.clone(),
            None,
            OptimizationProfile::SmallMessage,
            SessionConfig::default(),
            CancellationToken::new(),
        )
        .await;
    assert!(res1.is_ok());

    let res2 = harness
        .session_manager
        .create_session(
            service_id2,
            device_id.clone(),
            None,
            optimization_profile,
            SessionConfig::new(true, None, None),
            CancellationToken::new(),
        )
        .await;
    match res2 {
        Err(crate::session::SessionError::DataLink(
            crate::session::data_link::DataLinkError::ConnectionFailure(msg),
        )) => {
            assert!(msg.contains("partial fallback"));
        }
        _ => panic!("Expected Err(ConnectionFailure), got {:?}", res2.is_ok()),
    }

    assert!(harness.session_manager.is_device_session_active(&device_id));
}

/// Tests that when a data link update fails completely (error is Some, client_side_link is None),
/// all pending requests fail and the device session is cleaned up.
#[tokio::test]
async fn test_data_link_complete_failure() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([14; 16]));
    let service_id = ServiceId::from(uuid::Uuid::from_u128(16));

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().times(1).returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        expect_constraint_complete_failure(
            &mut mock_device_dl,
            tx,
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        Box::new(mock_device_dl)
    });

    let mock_transport_factory = mock_transport_factory(Some(1), Some(1));
    let harness = setup(mock_dl_factory, mock_transport_factory);

    let res = harness
        .session_manager
        .create_session(
            service_id,
            device_id.clone(),
            None,
            OptimizationProfile::SmallMessage,
            SessionConfig::default(),
            CancellationToken::new(),
        )
        .await;
    match res {
        Err(crate::session::SessionError::DataLink(
            crate::session::data_link::DataLinkError::ConnectionFailure(msg),
        )) => {
            assert!(msg.contains("complete failure"));
        }
        _ => panic!("Expected Err(ConnectionFailure), got {:?}", res.is_ok()),
    }
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!harness.session_manager.is_device_session_active(&device_id));
}

/// Tests that when a small message session is created while a high bandwidth session is active,
/// a partial fallback (dropping Wi-Fi but keeping BLE) does not victimize the small message session request.
#[tokio::test]
async fn test_data_link_partial_fallback_small_message_immune() {
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([15; 16]));
    let service_id1 = ServiceId::from(uuid::Uuid::from_u128(16));
    let service_id2 = ServiceId::from(uuid::Uuid::from_u128(17));
    let optimization_profile = OptimizationProfile::BulkTransfer;
    let expected_high_constraint = ConnectionConstraints::HighBandwidth {
        optimization_profile,
        expect_concurrent_sessions: true,
    };

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().times(1).returning(move |_, _, _| {
        let (mut mock_device_dl, tx) = mock_device_dl_base();
        // 1. Bootstrap for high bandwidth session
        expect_constraint(
            &mut mock_device_dl,
            tx.clone(),
            ConnectionConstraints::LowBandwidth,
            Some(1),
        );
        // 2. Main update for high bandwidth session
        expect_constraint(&mut mock_device_dl, tx.clone(), expected_high_constraint, Some(1));
        // 3. Update for small message session (fails with partial fallback)
        expect_constraint_partial_fallback(
            &mut mock_device_dl,
            tx,
            expected_high_constraint,
            Some(1),
        );
        Box::new(mock_device_dl)
    });

    let mock_transport_factory = mock_transport_factory(Some(1), Some(3));
    let harness = setup(mock_dl_factory, mock_transport_factory);

    // 1. Create high bandwidth session first
    let res1 = harness
        .session_manager
        .create_session(
            service_id1,
            device_id.clone(),
            None,
            optimization_profile,
            SessionConfig::new(true, None, None),
            CancellationToken::new(),
        )
        .await;
    assert!(res1.is_ok());

    // 2. Create small message session (should succeed despite partial fallback)
    let res2 = harness
        .session_manager
        .create_session(
            service_id2,
            device_id.clone(),
            None,
            OptimizationProfile::SmallMessage,
            SessionConfig::default(),
            CancellationToken::new(),
        )
        .await;
    assert!(res2.is_ok());

    assert!(harness.session_manager.is_device_session_active(&device_id));
}

struct MockPeerConnection {
    peer_info: http3::PeerInfo,
}

#[async_trait::async_trait]
impl http3::v2::PeerConnection for MockPeerConnection {
    fn peer_info(&self) -> &http3::PeerInfo {
        &self.peer_info
    }
    async fn next_event(&self) -> Option<http3::v2::PeerConnectionEvent> {
        std::future::pending().await
    }
    async fn send_control_message(&self, _message: &[u8]) -> Result<(), http3::Http3Error> {
        Ok(())
    }
    async fn export_tls_keying_material(
        &self,
        _length: usize,
        _label: &str,
    ) -> Result<Vec<u8>, http3::Http3Error> {
        Ok(vec![])
    }
}

/// Tests that when an incoming server connection is established via the transport factory,
/// it correctly creates a device session and registers it as active.
///
/// **What it tests:**
/// - Mocks an incoming `PeerConnection` from the `TransportFactory`.
/// - Verifies that `listen_peer_connections` handles this connection by inserting a `DeviceSession` into `active_device_sessions`.
///
/// **Expected outcome:**
/// - The `session_manager` detects the new incoming server connection and correctly maintains its active device session status.
#[tokio::test]
async fn test_server_listening_dispatch() {
    let mut mock_transport_factory = MockTransportFactory::new();

    mock_transport_factory.expect_take_server_shutdown_receiver().returning(|| None);
    mock_transport_factory.expect_has_active_servers().returning(|| true);
    mock_transport_factory.expect_create_peer_transport_client().returning(|_, _| {
        let mut mock_client = crate::session::transport::MockClientPeerTransport::new();
        mock_client.expect_take_active_client_and_disconnect().returning(|| None);
        mock_client
            .expect_take_migration_initiator()
            .returning(|| Some(Box::new(MockMediumMigrationInitiator::new())));
        Box::new(mock_client)
    });
    mock_transport_factory.expect_create_peer_transport_server().returning(|_, _| {
        let mut mock_server = crate::session::transport::MockServerPeerTransport::new();
        mock_server
            .expect_take_migration_responder()
            .returning(|| Some(Box::new(MockMediumMigrationResponder::new())));
        mock_server.expect_take_incoming_server_session_rx().returning(|| None);
        mock_server
            .expect_update_with_new_peer_connection()
            .returning(|_, _| Box::pin(async move { Ok(()) }));
        mock_server.expect_has_active_peer_connection().returning(|| true);
        Box::new(mock_server)
    });

    let peer_connection = Box::new(MockPeerConnection {
        peer_info: http3::PeerInfo {
            connection_id: vec![1],
            addr: std::net::SocketAddr::new(
                std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
                0,
            ),
        },
    });

    let (keep_alive_tx, _keep_alive_rx) = tokio::sync::mpsc::channel(1);
    let wrapper = crate::session::transport::server_transport::PeerConnectionWrapper::new(
        peer_connection,
        keep_alive_tx,
        None,
    );

    let device_unique_id =
        DeviceUniqueId::Public(identity_manager::types::BroadcastSessionId::new([2; 5]));
    let device_unique_id_clone = device_unique_id.clone();

    let (incoming_tx, incoming_rx) = tokio::sync::mpsc::channel(1);
    let _ = incoming_tx.try_send(crate::session::transport::IncomingPeerConnection {
        device_unique_id: device_unique_id.clone(),
        connection: wrapper,
        tls_security_context: Some(crate::session::transport::TlsSecurityContext {}),
    });
    let mut rx_opt = Some(incoming_rx);
    mock_transport_factory
        .expect_take_incoming_peer_connection_receiver()
        .returning(move || rx_opt.take());

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().returning(move |_, _, _| {
        let (mock_device_dl, _) = mock_device_dl_base();
        Box::new(mock_device_dl)
    });

    let harness = setup(mock_dl_factory, mock_transport_factory);

    let _ = harness.session_manager.is_device_session_active(&device_unique_id_clone);

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert!(harness.session_manager.is_device_session_active(&device_unique_id_clone));
}

/// Tests that when all active server connections and listeners are closed,
/// the session manager correctly cleans up the corresponding idle device sessions.
///
/// **What it tests:**
/// - Simulates an incoming server peer connection that creates a `DeviceSession`.
/// - Simulates the closing of all active server listening sockets and peer connections (via `has_active_servers` and `shutdown_tx`).
/// - Waits for the garbage collection task to process the shutdown signal.
///
/// **Expected outcome:**
/// - The `DeviceSession` is successfully removed from the active sessions map after the server is fully closed and no active client sessions remain.
#[tokio::test]
async fn test_server_close_device_session_removal() {
    let mut mock_transport_factory = MockTransportFactory::new();

    let (shutdown_tx, shutdown_rx) = tokio::sync::mpsc::channel(1);
    let mut shutdown_rx_opt = Some(shutdown_rx);
    mock_transport_factory
        .expect_take_server_shutdown_receiver()
        .returning(move || shutdown_rx_opt.take());

    let has_servers = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let has_servers_clone = has_servers.clone();
    mock_transport_factory
        .expect_has_active_servers()
        .returning(move || has_servers_clone.load(std::sync::atomic::Ordering::Relaxed));

    mock_transport_factory.expect_create_peer_transport_client().returning(|_, _| {
        let mut mock_client = crate::session::transport::MockClientPeerTransport::new();
        mock_client.expect_take_active_client_and_disconnect().returning(|| None);
        mock_client
            .expect_take_migration_initiator()
            .returning(|| Some(Box::new(MockMediumMigrationInitiator::new())));
        Box::new(mock_client)
    });
    mock_transport_factory.expect_create_peer_transport_server().returning(|_, _| {
        let mut mock_server = crate::session::transport::MockServerPeerTransport::new();
        mock_server
            .expect_take_migration_responder()
            .returning(|| Some(Box::new(MockMediumMigrationResponder::new())));
        mock_server.expect_take_incoming_server_session_rx().returning(|| None);
        mock_server
            .expect_update_with_new_peer_connection()
            .returning(|_, _| Box::pin(async move { Ok(()) }));
        mock_server.expect_has_active_peer_connection().returning(|| false);
        Box::new(mock_server)
    });

    let peer_connection = Box::new(MockPeerConnection {
        peer_info: http3::PeerInfo {
            connection_id: vec![1],
            addr: std::net::SocketAddr::new(
                std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
                0,
            ),
        },
    });

    let (keep_alive_tx, keep_alive_rx) = tokio::sync::mpsc::channel(1);
    let wrapper = crate::session::transport::server_transport::PeerConnectionWrapper::new(
        peer_connection,
        keep_alive_tx,
        None,
    );

    let device_unique_id =
        DeviceUniqueId::Public(identity_manager::types::BroadcastSessionId::new([2; 5]));
    let device_unique_id_clone = device_unique_id.clone();

    let (incoming_tx, incoming_rx) = tokio::sync::mpsc::channel(1);
    let _ = incoming_tx.try_send(crate::session::transport::IncomingPeerConnection {
        device_unique_id: device_unique_id.clone(),
        connection: wrapper,
        tls_security_context: Some(crate::session::transport::TlsSecurityContext {}),
    });
    let mut rx_opt = Some(incoming_rx);
    mock_transport_factory
        .expect_take_incoming_peer_connection_receiver()
        .returning(move || rx_opt.take());

    let mut mock_dl_factory = MockDataLinkFactory::default();
    mock_dl_factory.expect_create().returning(move |_, _, _| {
        let (mock_device_dl, _) = mock_device_dl_base();
        Box::new(mock_device_dl)
    });

    let harness = setup(mock_dl_factory, mock_transport_factory);

    // Wait for the device session to be created from the peer connection
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(harness.session_manager.is_device_session_active(&device_unique_id_clone));

    // Now simulate server closing and peer disconnect
    has_servers.store(false, std::sync::atomic::Ordering::Relaxed);
    drop(keep_alive_rx);
    shutdown_tx.send(()).await.unwrap();

    // Wait for the gc task to process the cleanup signal
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert!(!harness.session_manager.is_device_session_active(&device_unique_id_clone));
}
