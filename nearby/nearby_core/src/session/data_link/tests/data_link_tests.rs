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

#![allow(clippy::expect_used, clippy::indexing_slicing)]

use crate::medium::adhoc_network::{AdhocNetworkManager, AdhocNetworkManagerImpl};
use crate::medium::tests::fake_wifi_direct_api::FakeWifiDirectMedium;
use crate::medium::{ConnectionInfo, MockMediumManager};
use crate::session::data_link::link_impl::DataLinkImpl;
use crate::session::data_link::state::{
    ClientSideDataLinkState, DataLinkStateFactory, DefaultStateFactory, SocketState, StateOperation,
};
use crate::session::data_link::{
    AdhocWifiCredentials, AdhocWifiInviteResult, AdhocWifiNegotiationResult, ClientSocket,
    ConnectionConstraints, ConnectionId, DataLinkError, DeviceDataLink, LowPowerMigrationResult,
    MediumMigrationInitiator, MediumMigrationResponder, MigrationResponderEvent,
    SessionActivityState, WifiInfraSta,
};
use crate::session::transport::TransportReadiness;
use async_trait::async_trait;
use identity_manager::types::BroadcastSessionId;
use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;
use unified_protocol_common::IOContext;

#[derive(Debug, Clone, PartialEq)]
pub enum StateTransitionCall {
    UpdateConnectionConstraints {
        constraints: ConnectionConstraints,
    },
    ConnectionInfoListUpdate {
        info_list: Vec<ConnectionInfo>,
    },
    NotifyClientSideSocketStateChange {
        connection_id: ConnectionId,
        state: SessionActivityState,
    },
    #[allow(unused)]
    SetMigrationInitiator,
    Disconnect,
    OnSocketCreated {
        connection_id: ConnectionId,
    },
    OnSocketCreationFailed {
        connection_id: ConnectionId,
        error: DataLinkError,
    },
}

struct TestContext {
    calls: Vec<StateTransitionCall>,
    pending_op: Option<StateOperation>,
    socket_state: SocketState,
}

impl TestContext {
    fn new() -> Self {
        Self { calls: vec![], pending_op: None, socket_state: SocketState::Transient }
    }
}

thread_local! {
    static ACTIVE_CONTEXT: RefCell<Option<Arc<Mutex<TestContext>>>> = const { RefCell::new(None) };
}

struct MockState {
    context: Arc<Mutex<TestContext>>,
}

impl ClientSideDataLinkState for MockState {
    fn state_type(&self) -> crate::session::data_link::state::StateType {
        crate::session::data_link::state::StateType::Initial
    }

    fn update_connection_constraints(
        self: Box<Self>,
        constraints: ConnectionConstraints,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.context
            .lock()
            .expect("Failed to lock")
            .calls
            .push(StateTransitionCall::UpdateConnectionConstraints { constraints });
        self
    }

    fn connection_info_list_update(
        self: Box<Self>,
        info_list: Vec<ConnectionInfo>,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.context
            .lock()
            .expect("Failed to lock")
            .calls
            .push(StateTransitionCall::ConnectionInfoListUpdate { info_list });
        self
    }

    fn notify_client_side_socket_state_change(
        self: Box<Self>,
        connection_id: ConnectionId,
        state: SessionActivityState,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.context
            .lock()
            .expect("Failed to lock")
            .calls
            .push(StateTransitionCall::NotifyClientSideSocketStateChange { connection_id, state });
        self
    }

    fn set_migration_initiator(
        self: Box<Self>,
        _initiator: Arc<dyn MediumMigrationInitiator>,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.context
            .lock()
            .expect("Failed to lock")
            .calls
            .push(StateTransitionCall::SetMigrationInitiator);
        self
    }

    fn disconnect(self: Box<Self>) -> Box<dyn ClientSideDataLinkState> {
        self.context.lock().expect("Failed to lock").calls.push(StateTransitionCall::Disconnect);
        self
    }

    fn on_socket_created(
        self: Box<Self>,
        connection_id: ConnectionId,
        _socket: ClientSocket,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.context
            .lock()
            .expect("Failed to lock")
            .calls
            .push(StateTransitionCall::OnSocketCreated { connection_id });
        self
    }

    fn on_socket_creation_failed(
        self: Box<Self>,
        connection_id: ConnectionId,
        e: DataLinkError,
    ) -> Box<dyn ClientSideDataLinkState> {
        self.context
            .lock()
            .expect("Failed to lock")
            .calls
            .push(StateTransitionCall::OnSocketCreationFailed { connection_id, error: e });
        self
    }

    fn active_socket_state(&self) -> SocketState {
        self.context.lock().expect("Failed to lock").socket_state.clone()
    }

    fn take_pending_operation(&mut self) -> Option<StateOperation> {
        self.context.lock().expect("Failed to lock").pending_op.take()
    }

    fn needs_adhoc_wifi(&self) -> bool {
        false
    }

    fn adhoc_wifi_setup_nonce(&self) -> Option<i64> {
        None
    }
}

struct MockStateFactory;
impl DataLinkStateFactory for MockStateFactory {
    fn create_initial_state(
        _context: Arc<crate::session::data_link::state::StateContext>,
    ) -> Box<dyn ClientSideDataLinkState> {
        let context = ACTIVE_CONTEXT.with(|c| {
            c.borrow()
                .clone()
                .expect("ACTIVE_CONTEXT not set inside MockStateFactory::create_initial_state")
        });
        Box::new(MockState { context })
    }
    fn create_placeholder_state(
        _context: Arc<crate::session::data_link::state::StateContext>,
    ) -> Box<dyn ClientSideDataLinkState> {
        let context = ACTIVE_CONTEXT.with(|c| {
            c.borrow()
                .clone()
                .expect("ACTIVE_CONTEXT not set inside MockStateFactory::create_placeholder_state")
        });
        Box::new(MockState { context })
    }
}

struct MockMediumMigrationResponder {
    #[allow(dead_code)]
    status_rx: watch::Receiver<TransportReadiness>,
    event_rx: Mutex<Option<mpsc::Receiver<MigrationResponderEvent>>>,
}

impl MockMediumMigrationResponder {
    fn new() -> (Self, mpsc::Sender<MigrationResponderEvent>) {
        let (tx, rx) = mpsc::channel(10);
        let (_, status_rx) = watch::channel(TransportReadiness::NotReady);
        (Self { status_rx, event_rx: Mutex::new(Some(rx)) }, tx)
    }
}

#[async_trait]
impl MediumMigrationResponder for MockMediumMigrationResponder {
    fn status(&self) -> watch::Receiver<TransportReadiness> {
        self.status_rx.clone()
    }

    async fn respond_to_adhoc_wifi(
        &self,
        _result: AdhocWifiNegotiationResult,
    ) -> Result<(), std::io::Error> {
        Ok(())
    }

    async fn respond_to_adhoc_wifi_invite(
        &self,
        _result: AdhocWifiInviteResult,
    ) -> Result<(), std::io::Error> {
        Ok(())
    }

    async fn respond_to_low_power_mediums(
        &self,
        _result: LowPowerMigrationResult,
    ) -> Result<(), std::io::Error> {
        Ok(())
    }

    fn migration_event_receiver(
        &mut self,
    ) -> Result<mpsc::Receiver<MigrationResponderEvent>, crate::AlreadySubscribed> {
        self.event_rx
            .lock()
            .expect("Failed to lock event_rx")
            .take()
            .ok_or(crate::AlreadySubscribed {})
    }
}

struct StubMigrationInitiator {
    status_rx: watch::Receiver<TransportReadiness>,
}

#[async_trait]
impl MediumMigrationInitiator for StubMigrationInitiator {
    fn status(&self) -> watch::Receiver<TransportReadiness> {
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
        _credentials: crate::session::data_link::AdhocWifiCredentials,
        _nonce: i64,
        _cancellation_token: CancellationToken,
    ) -> Result<AdhocWifiInviteResult, std::io::Error> {
        Ok(AdhocWifiInviteResult::Reject)
    }

    async fn request_low_power_mediums(
        &self,
        _wifi_infra_sta: Option<WifiInfraSta>,
    ) -> Result<LowPowerMigrationResult, std::io::Error> {
        Ok(LowPowerMigrationResult::Reject)
    }

    async fn abort(&self, _nonce: i64) {}
}

fn create_test_data_link(
    medium_manager: Arc<MockMediumManager>,
    adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
    connection_info_list_watcher: watch::Receiver<Vec<ConnectionInfo>>,
    _adhoc_wifi_lock: Arc<AsyncMutex<()>>,
    temp_session_id_sender: mpsc::Sender<BroadcastSessionId>,
) -> DataLinkImpl<MockStateFactory> {
    let (responder, _) = MockMediumMigrationResponder::new();
    create_test_data_link_with_responder(
        medium_manager,
        adhoc_network_manager,
        connection_info_list_watcher,
        Box::new(responder),
        _adhoc_wifi_lock,
        temp_session_id_sender,
    )
}

fn create_test_data_link_with_responder(
    medium_manager: Arc<MockMediumManager>,
    adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
    connection_info_list_watcher: watch::Receiver<Vec<ConnectionInfo>>,
    migration_responder: Box<dyn MediumMigrationResponder>,
    _adhoc_wifi_lock: Arc<AsyncMutex<()>>,
    temp_session_id_sender: mpsc::Sender<BroadcastSessionId>,
) -> DataLinkImpl<MockStateFactory> {
    let (_, status_rx) = watch::channel(TransportReadiness::NotReady);
    let initiator = Box::new(StubMigrationInitiator { status_rx });

    DataLinkImpl::<MockStateFactory>::new(
        medium_manager,
        adhoc_network_manager,
        connection_info_list_watcher,
        initiator,
        migration_responder,
        temp_session_id_sender,
        IOContext::default(),
    )
}

#[tokio::test(start_paused = true)]
async fn test_data_link_creation_and_lifecycle() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let data_link = create_test_data_link(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    drop(data_link);
}

#[tokio::test(start_paused = true)]
async fn test_set_migration_responder_spawns_task() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let (responder, event_tx) = MockMediumMigrationResponder::new();
    let _data_link = create_test_data_link_with_responder(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        Box::new(responder),
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    let caps = crate::session::data_link::AdhocWifiCapabilities {
        wifi_direct_capabilities: None,
        wifi_aware_capabilities: None,
    };
    let _ = event_tx
        .send(MigrationResponderEvent::AdhocWifiRequested {
            adhoc_wifi_capabilities: caps,
            nonce: 42,
            prefers_group_owner: false,
        })
        .await;
}

#[tokio::test(start_paused = true)]
async fn test_update_connection_constraints_records_call() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let data_link = create_test_data_link(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    let constraints = ConnectionConstraints::HighBandwidth {
        optimization_profile: crate::api::OptimizationProfile::BulkTransfer,
        expect_concurrent_sessions: false,
    };
    data_link.update_connection_constraints(7, constraints).await;

    let calls = ctx.lock().expect("Failed to lock").calls.clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls.first().expect("Calls should not be empty"),
        &StateTransitionCall::UpdateConnectionConstraints { constraints }
    );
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

#[tokio::test(start_paused = true)]
async fn test_supervisor_executes_connect_directly_success() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let mut medium_manager = MockMediumManager::new();
    let identifier = create_test_identifier();
    let psm = 42;
    let connection_info = ConnectionInfo::BleL2cap { identifier, psm };

    let mut mock_socket = crate::medium::MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(crate::medium::ConnectionMedium::BleL2cap);

    let _ = medium_manager
        .expect_connect()
        .withf(move |req, _| {
            matches!(req, crate::medium::MediumConnectionRequest::BleL2cap { identifier: id, psm: p } if id == &identifier && p == &psm)
        })
        .times(1)
        .returning(move |_, _| {
            Box::pin(async move {
                let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(crate::medium::MockPhysicalSocket::new());
                Ok(socket)
            })
        });

    let medium_manager = Arc::new(medium_manager);
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let data_link = create_test_data_link(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    ctx.lock().expect("Failed to lock").pending_op = Some(StateOperation::ConnectDirectly {
        connection_id: 100,
        connection_info: connection_info.clone(),
        cancellation_token: CancellationToken::new(),
    });

    data_link.update_connection_constraints(1, ConnectionConstraints::LowBandwidth).await;

    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    let calls = ctx.lock().expect("Failed to lock").calls.clone();
    assert!(calls.contains(&StateTransitionCall::UpdateConnectionConstraints {
        constraints: ConnectionConstraints::LowBandwidth,
    }));
    assert!(calls
        .iter()
        .any(|c| matches!(c, StateTransitionCall::OnSocketCreated { connection_id: 100 })));
}

#[tokio::test(start_paused = true)]
async fn test_steady_state_dispatches_result() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let mut data_link = create_test_data_link(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    let mut rx =
        data_link.take_client_side_link_update_receiver().expect("Receiver should be available");

    let mut mock_socket = crate::medium::MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(crate::medium::ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);

    ctx.lock().expect("Failed to lock").socket_state = SocketState::Steady {
        socket: Some((456, ClientSocket::Custom(Arc::from(socket)))),
        open_sockets: vec![456],
        error: None,
    };

    data_link.update_connection_constraints(1, ConnectionConstraints::LowBandwidth).await;

    let result = rx.recv().await.expect("Channel should not be closed");
    assert_eq!(result.request_id, 1);
    assert!(result.client_side_link.is_some());
    assert_eq!(result.client_side_link.expect("Link should be present").connection_id, 456);
}

#[tokio::test(start_paused = true)]
async fn test_uninitialized_request_id_not_dispatched() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let mut data_link = create_test_data_link(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    let mut rx =
        data_link.take_client_side_link_update_receiver().expect("Receiver should be available");

    let mut mock_socket = crate::medium::MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(crate::medium::ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);

    ctx.lock().expect("Failed to lock").socket_state = SocketState::Steady {
        socket: Some((456, ClientSocket::Custom(Arc::from(socket)))),
        open_sockets: vec![456],
        error: None,
    };

    // Trigger a transition (disconnect) that passes request_id = None.
    // Since last_seen_request_id is None, this must NOT dispatch a ClientSideLinkResult to rx.
    data_link.disconnect().await;

    // Use a small timeout or try_recv to ensure nothing was sent.
    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
    assert!(rx.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn test_multiple_constraints_request_id_correctness() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let mut data_link = create_test_data_link(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    let mut rx =
        data_link.take_client_side_link_update_receiver().expect("Receiver should be available");

    let mut mock_socket = crate::medium::MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(crate::medium::ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);

    ctx.lock().expect("Failed to lock").socket_state = SocketState::Steady {
        socket: Some((456, ClientSocket::Custom(Arc::from(socket)))),
        open_sockets: vec![456],
        error: None,
    };

    // Send first constraint update
    data_link.update_connection_constraints(42, ConnectionConstraints::LowBandwidth).await;
    let result1 = rx.recv().await.expect("Channel should not be closed");
    assert_eq!(result1.request_id, 42);

    // Send second constraint update
    data_link.update_connection_constraints(100, ConnectionConstraints::LowBandwidth).await;
    let result2 = rx.recv().await.expect("Channel should not be closed");
    assert_eq!(result2.request_id, 100);
}

#[tokio::test(start_paused = true)]
async fn test_supervisor_executes_connect_directly_failure() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let mut medium_manager = MockMediumManager::new();
    let identifier = create_test_identifier();
    let connection_info = ConnectionInfo::BleL2cap { identifier, psm: 42 };

    let _ = medium_manager.expect_connect().times(1).returning(|_, _| {
        Box::pin(async move {
            Err(crate::medium::MediumError::ConnectionFailed("test failure".to_string()))
        })
    });

    let medium_manager = Arc::new(medium_manager);
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let data_link = create_test_data_link(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    ctx.lock().expect("Failed to lock").pending_op = Some(StateOperation::ConnectDirectly {
        connection_id: 101,
        connection_info,
        cancellation_token: CancellationToken::new(),
    });

    data_link.update_connection_constraints(2, ConnectionConstraints::LowBandwidth).await;

    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    let calls = ctx.lock().expect("Failed to lock").calls.clone();
    assert!(calls.iter().any(|c| matches!(
        c,
        StateTransitionCall::OnSocketCreationFailed { connection_id: 101, .. }
    )));
}

#[derive(Debug)]
#[allow(dead_code)]
struct MockNetwork {
    info: crate::medium::NetworkInfo,
}

#[async_trait]
impl crate::medium::Network for MockNetwork {
    fn network_info(&self) -> crate::medium::NetworkInfo {
        self.info.clone()
    }
    fn create_udp_socket(
        &self,
        port: u16,
    ) -> std::io::Result<Arc<dyn unified_protocol_common::UdpSocket>> {
        let addr = match self.info.ip_address {
            std::net::IpAddr::V6(ip) => std::net::SocketAddr::V6(std::net::SocketAddrV6::new(
                ip,
                port,
                0,
                self.info.scope_id.unwrap_or(0),
            )),
            std::net::IpAddr::V4(ip) => std::net::SocketAddr::new(std::net::IpAddr::V4(ip), port),
        };
        unified_protocol_common::IOContext::default().network_io().bind_udp_socket(addr)
    }
    async fn teardown(&mut self) {}
}

#[tokio::test(start_paused = true)]
async fn test_migration_responder_adhoc_wifi_requested() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let mut medium_manager = MockMediumManager::new();

    let _ = medium_manager
        .expect_select_optimal_wifi_frequency()
        .times(1)
        .returning(|_, _, _| Box::pin(async { Ok(2412) }));

    let fake_wifi_direct = Arc::new(AsyncMutex::new(FakeWifiDirectMedium::new()));
    let medium_manager = Arc::new(medium_manager);
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        Some(fake_wifi_direct),
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let (responder, event_tx) = MockMediumMigrationResponder::new();
    let (_, status_rx) = watch::channel(TransportReadiness::NotReady);
    let initiator = Box::new(StubMigrationInitiator { status_rx });

    let _data_link = DataLinkImpl::<MockStateFactory>::new(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        initiator,
        Box::new(responder),
        temp_session_id_tx,
        IOContext::default(),
    );

    let caps = crate::session::data_link::AdhocWifiCapabilities {
        wifi_direct_capabilities: Some(crate::session::data_link::WifiDirectCapabilities {
            usable_frequencies: vec![2412],
            group_owner_preference: crate::session::data_link::GroupOwnerPreference::Preferred,
            connected_ap_frequency: None,
        }),
        wifi_aware_capabilities: None,
    };

    let _ = event_tx
        .send(MigrationResponderEvent::AdhocWifiRequested {
            adhoc_wifi_capabilities: caps,
            nonce: 100,
            prefers_group_owner: false,
        })
        .await;

    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
}

#[tokio::test(start_paused = true)]
async fn test_connection_info_monitoring_propagates_update() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (watcher_tx, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let _data_link = create_test_data_link(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    let info = ConnectionInfo::Udp { ip_addr: "127.0.0.1".parse().expect("Valid IP"), port: 1234 };
    watcher_tx.send(vec![info.clone()]).expect("Watcher should be open");

    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    let calls = ctx.lock().expect("Failed to lock").calls.clone();
    assert!(calls.iter().any(|c| matches!(c, StateTransitionCall::ConnectionInfoListUpdate { info_list } if info_list.contains(&info))));
}

#[test]
fn test_migration_loop_prevention() {
    use crate::session::data_link::state::{
        ActiveLinkContext, ActiveSockets, ConnectedState, MigrationPath, StateContext,
    };
    use std::collections::HashMap;

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let state_context =
        Arc::new(StateContext::new(medium_manager, adhoc_network_manager, IOContext::default()));

    // Initialize ActiveLinkContext with HighBandwidth constraints and one established BLE socket
    let (_responder, _) = MockMediumMigrationResponder::new();
    let (_, rx) = watch::channel(TransportReadiness::NotReady);
    let migration_initiator: Arc<dyn MediumMigrationInitiator> =
        Arc::new(StubMigrationInitiator { status_rx: rx });
    let mut sockets = HashMap::new();
    let mut mock_socket = crate::medium::MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(crate::medium::ConnectionMedium::BleL2cap);
    let socket: Box<dyn crate::medium::PhysicalSocket> = Box::new(mock_socket);
    let _ = sockets.insert(1, ClientSocket::Custom(Arc::from(socket)));

    let active_sockets = ActiveSockets::new(sockets, 1, crate::medium::ConnectionMedium::BleL2cap);
    let mut active_ctx = ActiveLinkContext::new(
        state_context.clone(),
        ConnectionConstraints::HighBandwidth {
            optimization_profile: crate::api::OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        },
        vec![],
        migration_initiator.clone(),
        active_sockets,
    );

    // Initially, migration path is not disabled
    assert!(!active_ctx.is_migration_path_disabled(MigrationPath::AdhocWifi));

    // Record a migration failure
    active_ctx.record_migration_failure(MigrationPath::AdhocWifi);

    // Now the migration path is disabled!
    assert!(active_ctx.is_migration_path_disabled(MigrationPath::AdhocWifi));

    // Let's construct a ConnectedState with this disabled path context
    let mut connected_state = ConnectedState::new_with_context(active_ctx.clone());

    // Evaluating migration inside ConnectedState should STAY on BLE rather than migrating again
    connected_state.check_and_apply_migration();
    assert!(connected_state.take_pending_operation().is_none());

    // Now let's change constraints (e.g., to AudioVideoStreaming) to trigger failure reset
    let updated_state = Box::new(connected_state).update_connection_constraints(
        ConnectionConstraints::HighBandwidth {
            optimization_profile: crate::api::OptimizationProfile::AudioVideoStreaming,
            expect_concurrent_sessions: false,
        },
    );

    // Retrieve the updated state's active context via matching or check
    let active_socket_state = updated_state.active_socket_state();
    assert!(matches!(active_socket_state, SocketState::Transient));
}

#[tokio::test(start_paused = true)]
async fn test_responder_task_abort_cancels_ongoing_invitation() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let mut medium_manager = MockMediumManager::new();
    let _ = medium_manager
        .expect_get_available_wifi_frequencies()
        .returning(|_, _| Box::pin(async { Ok(vec![2412]) }));

    let fake_wifi_direct = FakeWifiDirectMedium::new();
    fake_wifi_direct.set_wait_for_cancellation(true);
    let fake_wifi_direct_clone = fake_wifi_direct.clone();

    let medium_manager = Arc::new(medium_manager);
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        Some(Arc::new(AsyncMutex::new(fake_wifi_direct))),
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let (responder, event_tx) = MockMediumMigrationResponder::new();
    let _data_link = create_test_data_link_with_responder(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        Box::new(responder),
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    // Send adhoc wifi invited event to A's responder task
    let credentials = AdhocWifiCredentials::WifiDirect {
        ssid: "test-wfd".to_string(),
        password: "password".to_string(),
        frequency: 2412,
    };
    let _ =
        event_tx.send(MigrationResponderEvent::AdhocWifiInvited { credentials, nonce: 42 }).await;

    // Yield/Wait to allow join_network to start and token to be set
    let mut token = None;
    for _ in 0..10 {
        if let Some(t) = fake_wifi_direct_clone.get_last_cancellation_token() {
            token = Some(t);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let token = token.expect("Timeout waiting for join_network call");

    assert!(!token.is_cancelled());

    // Send abort event for nonce 42
    let _ = event_tx.send(MigrationResponderEvent::Abort { nonce: 42 }).await;

    // Yield/Wait to process the abort event
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    // Verify token was cancelled!
    assert!(token.is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn test_responder_task_abort_cancels_ongoing_hosting_request() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let mut medium_manager = MockMediumManager::new();

    let _ = medium_manager
        .expect_select_optimal_wifi_frequency()
        .returning(|_, _, _| Box::pin(async { Ok(2412) }));

    let fake_wifi_direct = FakeWifiDirectMedium::new();
    fake_wifi_direct.set_wait_for_cancellation(true);
    let fake_wifi_direct_clone = fake_wifi_direct.clone();

    let medium_manager = Arc::new(medium_manager);
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        Some(Arc::new(AsyncMutex::new(fake_wifi_direct))),
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let (responder, event_tx) = MockMediumMigrationResponder::new();
    let _data_link = create_test_data_link_with_responder(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        Box::new(responder),
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    // Send adhoc wifi requested event to A's responder task
    let caps = crate::session::data_link::AdhocWifiCapabilities {
        wifi_direct_capabilities: Some(crate::session::data_link::WifiDirectCapabilities {
            usable_frequencies: vec![2412],
            group_owner_preference: crate::session::data_link::GroupOwnerPreference::Preferred,
            connected_ap_frequency: None,
        }),
        wifi_aware_capabilities: None,
    };
    let _ = event_tx
        .send(MigrationResponderEvent::AdhocWifiRequested {
            adhoc_wifi_capabilities: caps,
            nonce: 100,
            prefers_group_owner: false,
        })
        .await;

    // Yield/Wait to allow host_network to start and token to be set
    let mut token = None;
    for _ in 0..10 {
        if let Some(t) = fake_wifi_direct_clone.get_last_cancellation_token() {
            token = Some(t);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let token = token.expect("Timeout waiting for host_network call");

    assert!(!token.is_cancelled());

    // Send abort event for nonce 100
    let _ = event_tx.send(MigrationResponderEvent::Abort { nonce: 100 }).await;

    // Yield/Wait to process the abort event
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    // Verify token was cancelled!
    assert!(token.is_cancelled());
}

#[tokio::test(start_paused = true)]
async fn test_responder_handles_low_power_mediums_requested() {
    let ctx = Arc::new(Mutex::new(TestContext::new()));
    ACTIVE_CONTEXT.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_, watcher_rx) = watch::channel(vec![]);
    let adhoc_wifi_lock = Arc::new(AsyncMutex::new(()));
    let (temp_session_id_tx, mut temp_session_id_rx) = mpsc::channel(10);

    let (responder, event_tx) = MockMediumMigrationResponder::new();
    let _data_link = create_test_data_link_with_responder(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        Box::new(responder),
        adhoc_wifi_lock,
        temp_session_id_tx,
    );

    // Send LowPowerMediumsRequested event to the responder task
    let _ = event_tx
        .send(MigrationResponderEvent::LowPowerMediumsRequested { wifi_infra_sta: None })
        .await;

    // Await the temporary session ID on temp_session_id_rx
    let temp_session_id =
        tokio::time::timeout(std::time::Duration::from_millis(100), temp_session_id_rx.recv())
            .await
            .expect("Timeout waiting for temporary session ID broadcast")
            .expect("Expected temporary session ID to be broadcast");

    // Verify it's broadcasted and not empty (since random)
    assert_ne!(temp_session_id.as_bytes(), &[0u8; 5]);
}

#[tokio::test(start_paused = true)]
async fn test_reconnect_after_disconnect_preserves_connection_info() {
    let mut medium_manager = MockMediumManager::new();
    let identifier = create_test_identifier();
    let psm = 42;
    let connection_info = ConnectionInfo::BleL2cap { identifier, psm };

    let mut mock_socket = crate::medium::MockPhysicalSocket::new();
    let _ = mock_socket.expect_medium().return_const(crate::medium::ConnectionMedium::BleL2cap);

    let _ = medium_manager.expect_connect().times(2).returning(move |_, _| {
        Box::pin(async move {
            let socket: Box<dyn crate::medium::PhysicalSocket> =
                Box::new(crate::medium::MockPhysicalSocket::new());
            Ok(socket)
        })
    });

    let medium_manager = Arc::new(medium_manager);
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let (_watcher_tx, watcher_rx) = watch::channel(vec![connection_info.clone()]);
    let (temp_session_id_tx, _temp_session_id_rx) = mpsc::channel(10);

    let mut data_link = DataLinkImpl::<DefaultStateFactory>::new(
        medium_manager,
        adhoc_network_manager,
        watcher_rx,
        Box::new(StubMigrationInitiator {
            status_rx: watch::channel(TransportReadiness::NotReady).1,
        }),
        Box::new(MockMediumMigrationResponder::new().0),
        temp_session_id_tx,
        IOContext::default(),
    );

    let mut rx =
        data_link.take_client_side_link_update_receiver().expect("Receiver should be available");

    // 1. Trigger connection by updating constraints (request_id = 1)
    data_link.update_connection_constraints(1, ConnectionConstraints::LowBandwidth).await;

    // Wait for the first connection to succeed and emit a result
    let result = rx.recv().await.expect("Channel should not be closed");
    assert_eq!(result.request_id, 1);
    assert!(result.client_side_link.is_some());

    // 2. Disconnect
    data_link.disconnect().await;

    // Verify disconnect emits a result with no client side link
    let result_disconnect = rx.recv().await.expect("Channel should not be closed");
    assert_eq!(result_disconnect.request_id, 1);
    assert!(result_disconnect.client_side_link.is_none());

    // 3. Reconnect by updating constraints again (request_id = 2)
    data_link.update_connection_constraints(2, ConnectionConstraints::LowBandwidth).await;

    // If connection_info was preserved, it should trigger a new connection and succeed
    let result2 = rx.recv().await.expect("Channel should not be closed");
    assert_eq!(result2.request_id, 2);
    assert!(result2.client_side_link.is_some());
}

#[tokio::test]
async fn test_connecting_state_prunes_failed_l2cap_candidate_and_advances() {
    use crate::session::data_link::state::{ConnectingState, StateContext};
    use crate::session::data_link::ConnectionMedium;

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let state_context =
        Arc::new(StateContext::new(medium_manager, adhoc_network_manager, IOContext::default()));

    let identifier_a = create_test_identifier();
    let endpoint_a = ConnectionInfo::BleL2cap { identifier: identifier_a, psm: 128 };
    let endpoint_b = ConnectionInfo::Udp {
        ip_addr: std::net::IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 1)),
        port: 8080,
    };
    let info_list = vec![endpoint_a.clone(), endpoint_b.clone()];

    // Note: Here connection_info_list holds connection mediums/endpoints for a target peer.
    // When socket creation fails on endpoint_a, ConnectingState prunes that failed medium
    // from connection_info_list and transitions to ConnectingState for remaining mediums.
    let connecting = Box::new(ConnectingState::new(
        state_context.clone(),
        ConnectionConstraints::LowBandwidth,
        info_list,
        endpoint_a.clone(),
        CancellationToken::new(),
        ConnectionMedium::BleL2cap,
    ));

    let next_state = connecting.on_socket_creation_failed(
        0,
        DataLinkError::ConnectionFailure("BLE L2CAP connection timed out after 5s".to_string()),
    );

    assert_eq!(
        next_state.state_type(),
        crate::session::data_link::state::StateType::LinkEstablished
    );
}

#[tokio::test]
async fn test_connecting_state_ble_timeout_skips_ble_altogether() {
    use crate::session::data_link::state::{ConnectingState, StateContext};
    use crate::session::data_link::ConnectionMedium;

    let medium_manager = Arc::new(MockMediumManager::new());
    let adhoc_network_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        None,
        None,
        tokio::sync::mpsc::channel(1).0,
    ));
    let state_context =
        Arc::new(StateContext::new(medium_manager, adhoc_network_manager, IOContext::default()));

    let identifier = create_test_identifier();
    let l2cap_info = ConnectionInfo::BleL2cap { identifier, psm: 128 };
    let gatt_info = ConnectionInfo::BleGatt { identifier };
    // A target peer advertising both L2CAP CoC and GATT mediums over BLE.
    let info_list = vec![l2cap_info.clone(), gatt_info.clone()];

    let connecting = Box::new(ConnectingState::new(
        state_context.clone(),
        ConnectionConstraints::LowBandwidth,
        info_list,
        l2cap_info.clone(),
        CancellationToken::new(),
        ConnectionMedium::BleL2cap,
    ));

    // When L2CAP connection fails or times out due to Bluetooth radio busy/contention,
    // all BLE mediums (both L2CAP and GATT) are pruned so we skip BLE altogether.
    let next_state = connecting.on_socket_creation_failed(
        0,
        DataLinkError::ConnectionFailure("BLE L2CAP connection timed out after 2s".to_string()),
    );

    // Since only BLE mediums were in connection_info_list, skipping BLE prunes all entries
    // and returns InitialState with the error immediately.
    assert_eq!(next_state.state_type(), crate::session::data_link::state::StateType::Initial);
}
