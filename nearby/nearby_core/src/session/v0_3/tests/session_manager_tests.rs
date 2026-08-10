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

use crate::api::{ServerSideClientSession, Session};
use crate::discovery::DeviceUniqueId;
use crate::medium::{
    ConnectionMedium, DefaultIncomingConnectionListener, MockMediumManager, ServerSocket,
};
use crate::session::v0_3::connection_info_monitor::ConnectionInfoMonitor;
use crate::session::v0_3::data_link::{DataLinkFactory, MockDataLinkFactory};
use crate::session::v0_3::device_session::{
    DeviceSession, MockDeviceSession, MockDeviceSessionFactory,
};
use crate::session::v0_3::session_manager::SessionManagerImpl;
use crate::session::v0_3::transport::{
    IncomingPeerConnection, MockAuthContext, MockComposedQuicConnection, MockTransportFactory,
};
use crate::session::SessionManager;
use crate::{
    ClientSessionId, DeviceInfo, ServerAuthenticationResult, ServerSideClientSessionEvent,
    VisibilityScope,
};
use async_trait::async_trait;
use crypto_provider_default::CryptoProviderImpl;
use identity_manager::types::StableDeviceId;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use unified_protocol_common::ServiceId;

fn get_test_codec() -> Arc<dyn identity_codec::api::Codec> {
    let identity_manager =
        Arc::new(identity_manager::get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
    Arc::new(identity_codec::get_codec::<CryptoProviderImpl>(identity_manager))
}

#[derive(Clone)]
struct FakeServerSideClientSession {
    session_id: ClientSessionId,
    device_info: DeviceInfo,
}

#[async_trait]
impl Session for FakeServerSideClientSession {
    fn client_session_id(&self) -> &ClientSessionId {
        &self.session_id
    }
    async fn close(&self) {}
    fn on_closed(&self) -> Option<tokio::sync::oneshot::Receiver<()>> {
        None
    }
}

#[async_trait]
impl ServerSideClientSession for FakeServerSideClientSession {
    fn box_clone(&self) -> Box<dyn ServerSideClientSession> {
        Box::new(self.clone())
    }
    fn device(&self) -> &DeviceInfo {
        &self.device_info
    }
    fn visibility_scope(&self) -> VisibilityScope {
        VisibilityScope::Everyone
    }
    async fn client_session_event(&self) -> Option<ServerSideClientSessionEvent> {
        None
    }
}

#[tokio::test]
async fn test_incoming_peer_connection_lifecycle() {
    let mut medium_manager = MockMediumManager::new();
    let (active_server_sockets_tx, active_server_sockets_rx) = mpsc::channel(10);
    let mut active_server_sockets_rx_opt = Some(active_server_sockets_rx);
    medium_manager
        .expect_active_server_sockets()
        .returning(move || Ok(active_server_sockets_rx_opt.take().unwrap()));

    let (connection_info_tx, connection_info_rx) = watch::channel(HashMap::new());
    let connection_info_monitor = Arc::new(ConnectionInfoMonitor::new(connection_info_rx));

    let data_link_factory = Arc::new(MockDataLinkFactory::new());

    let (peer_conn_tx, peer_conn_rx) = mpsc::channel(10);
    let mut transport_factory = MockTransportFactory::new();
    let mut peer_conn_rx_opt = Some(peer_conn_rx);
    transport_factory
        .expect_take_incoming_peer_connection_receiver()
        .returning(move || peer_conn_rx_opt.take());
    transport_factory.expect_setup_transport_server().returning(|_, _| Box::pin(async { Ok(()) }));

    let mut device_session_factory = MockDeviceSessionFactory::new();

    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([1; 16]));
    let service_id = ServiceId::from_u128(9999);

    let mut device_session = MockDeviceSession::new();
    let (dev_session_active_tx, dev_session_active_rx) = watch::channel(true);
    device_session.expect_active_state().return_const(dev_session_active_rx);

    let (quic_active_tx, quic_active_rx) = watch::channel(true);
    let mut mock_quic = MockComposedQuicConnection::new();
    mock_quic.expect_active_state().return_const(quic_active_rx);

    device_session
        .expect_inject_incoming_quic_connection()
        .returning(move |_, _| Box::pin(async move {}));

    let (tx, rx) = tokio::sync::mpsc::channel(1);
    let fake_session = FakeServerSideClientSession {
        session_id: ClientSessionId("0".to_string()),
        device_info: DeviceInfo::default(),
    };
    let auth_res = ServerAuthenticationResult::Authenticated {
        session: Box::new(fake_session),
        pin_code: None,
        unsecured_metadata: None,
    };
    let _ = tx.try_send(Some((service_id, auth_res)));
    device_session.expect_take_incoming_client_session_receiver().return_once(move || Some(rx));

    let device_session_arc: Arc<dyn DeviceSession> = Arc::new(device_session);
    let device_session_arc_clone = device_session_arc.clone();
    device_session_factory
        .expect_create_device_session()
        .returning(move |_, _, _, _, _| device_session_arc_clone.clone());

    let session_manager = Arc::new(SessionManagerImpl::new(
        Arc::new(medium_manager),
        connection_info_monitor,
        data_link_factory,
        Box::new(transport_factory),
        Arc::new(device_session_factory),
        get_test_codec(),
    ));

    // Send server socket listener
    let (listener_active_tx, listener_active_rx) = watch::channel(true);
    let listener = DefaultIncomingConnectionListener {
        server_socket: Some(ServerSocket::Custom(mpsc::channel(1).1)),
        medium: ConnectionMedium::BleL2cap,
        active_state: listener_active_rx,
    };
    active_server_sockets_tx.send(Box::new(listener)).await.unwrap();

    // Wait a brief moment for the listener to be registered
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // Dynamically retrieve the assigned server socket ID
    let socket_id = {
        let sockets = session_manager.inner.active_server_sockets.lock().await;
        *sockets.keys().next().unwrap()
    };

    // Register a server listener for the service_id
    let mut rx = session_manager.register_server_listener(service_id);

    // Send the incoming peer connection
    peer_conn_tx
        .send(IncomingPeerConnection {
            device_unique_id: device_id.clone(),
            device_info: DeviceInfo::default(),
            server_socket_id: socket_id,
            quic_connection: Box::new(mock_quic),
        })
        .await
        .unwrap();

    // Verify authentication succeeds and listener receives the notification
    let auth_notification = rx.recv().await.unwrap();
    assert!(matches!(auth_notification, ServerAuthenticationResult::Authenticated { .. }));

    // Verify active device sessions has the device unique ID
    {
        let sockets = session_manager.inner.active_server_sockets.lock().await;
        let entry = sockets.get(&socket_id).unwrap();
        assert!(entry.active_device_sessions.contains(&device_id));
        assert!(!entry.stop_pending);
    }

    // Now, deactivate the quic connection
    quic_active_tx.send(false).unwrap();

    // Wait a brief moment for the async monitor task to run
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // Verify that the active device sessions is now empty
    {
        let sockets = session_manager.inner.active_server_sockets.lock().await;
        let entry = sockets.get(&socket_id).unwrap();
        assert!(entry.active_device_sessions.is_empty());
        assert!(!entry.stop_pending);
    }
}

#[tokio::test]
async fn test_incoming_peer_connection_lifecycle_stop_pending() {
    let mut medium_manager = MockMediumManager::new();
    let (active_server_sockets_tx, active_server_sockets_rx) = mpsc::channel(10);
    let mut active_server_sockets_rx_opt = Some(active_server_sockets_rx);
    medium_manager
        .expect_active_server_sockets()
        .returning(move || Ok(active_server_sockets_rx_opt.take().unwrap()));

    let (connection_info_tx, connection_info_rx) = watch::channel(HashMap::new());
    let connection_info_monitor = Arc::new(ConnectionInfoMonitor::new(connection_info_rx));

    let data_link_factory = Arc::new(MockDataLinkFactory::new());

    let (peer_conn_tx, peer_conn_rx) = mpsc::channel(10);
    let mut transport_factory = MockTransportFactory::new();
    let mut peer_conn_rx_opt = Some(peer_conn_rx);
    transport_factory
        .expect_take_incoming_peer_connection_receiver()
        .returning(move || peer_conn_rx_opt.take());
    transport_factory.expect_setup_transport_server().returning(|_, _| Box::pin(async { Ok(()) }));

    let mut device_session_factory = MockDeviceSessionFactory::new();

    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([2; 16]));
    let service_id = ServiceId::from_u128(9999);

    let mut device_session = MockDeviceSession::new();
    let (dev_session_active_tx, dev_session_active_rx) = watch::channel(true);
    device_session.expect_active_state().return_const(dev_session_active_rx);

    let (quic_active_tx, quic_active_rx) = watch::channel(true);
    let mut mock_quic = MockComposedQuicConnection::new();
    mock_quic.expect_active_state().return_const(quic_active_rx);

    device_session
        .expect_inject_incoming_quic_connection()
        .returning(move |_, _| Box::pin(async move {}));

    let (tx, rx) = tokio::sync::mpsc::channel(1);
    let fake_session = FakeServerSideClientSession {
        session_id: ClientSessionId("0".to_string()),
        device_info: DeviceInfo::default(),
    };
    let auth_res = ServerAuthenticationResult::Authenticated {
        session: Box::new(fake_session),
        pin_code: None,
        unsecured_metadata: None,
    };
    let _ = tx.try_send(Some((service_id, auth_res)));
    device_session.expect_take_incoming_client_session_receiver().return_once(move || Some(rx));

    let device_session_arc: Arc<dyn DeviceSession> = Arc::new(device_session);
    let device_session_arc_clone = device_session_arc.clone();
    device_session_factory
        .expect_create_device_session()
        .returning(move |_, _, _, _, _| device_session_arc_clone.clone());

    let session_manager = Arc::new(SessionManagerImpl::new(
        Arc::new(medium_manager),
        connection_info_monitor,
        data_link_factory,
        Box::new(transport_factory),
        Arc::new(device_session_factory),
        get_test_codec(),
    ));

    // Send server socket listener
    let (listener_active_tx, listener_active_rx) = watch::channel(true);
    let listener = DefaultIncomingConnectionListener {
        server_socket: Some(ServerSocket::Custom(mpsc::channel(1).1)),
        medium: ConnectionMedium::BleL2cap,
        active_state: listener_active_rx.clone(),
    };
    active_server_sockets_tx.send(Box::new(listener)).await.unwrap();

    // Wait a brief moment for the listener to be registered
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // Dynamically retrieve the assigned server socket ID
    let socket_id = {
        let sockets = session_manager.inner.active_server_sockets.lock().await;
        *sockets.keys().next().unwrap()
    };

    // Register a server listener for the service_id
    let mut rx = session_manager.register_server_listener(service_id);

    // Send the incoming peer connection
    peer_conn_tx
        .send(IncomingPeerConnection {
            device_unique_id: device_id.clone(),
            device_info: DeviceInfo::default(),
            server_socket_id: socket_id,
            quic_connection: Box::new(mock_quic),
        })
        .await
        .unwrap();

    // Verify authentication succeeds
    let _ = rx.recv().await.unwrap();

    // Now, deactivate the server socket listener externally
    listener_active_tx.send(false).unwrap();

    // Wait a brief moment for the deactivation background loop to process
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // Verify that stop_pending is now true, but the entry is still present
    {
        let sockets = session_manager.inner.active_server_sockets.lock().await;
        let entry = sockets.get(&socket_id).unwrap();
        assert!(entry.stop_pending);
        assert!(!entry.active_device_sessions.is_empty());
    }

    // Now, deactivate the quic connection
    quic_active_tx.send(false).unwrap();

    // Wait a brief moment for the async monitor task to run
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // Verify that the entry is now removed from active_server_sockets
    {
        let sockets = session_manager.inner.active_server_sockets.lock().await;
        assert!(!sockets.contains_key(&socket_id));
    }
}

#[tokio::test]
async fn test_adhoc_incoming_connection_listener() {
    let mut medium_manager = MockMediumManager::new();
    let (active_server_sockets_tx, active_server_sockets_rx) = mpsc::channel(10);
    let mut active_server_sockets_rx_opt = Some(active_server_sockets_rx);
    medium_manager
        .expect_active_server_sockets()
        .returning(move || Ok(active_server_sockets_rx_opt.take().unwrap()));

    let (connection_info_tx, connection_info_rx) = watch::channel(HashMap::new());
    let connection_info_monitor = Arc::new(ConnectionInfoMonitor::new(connection_info_rx));

    let data_link_factory = Arc::new(MockDataLinkFactory::new());

    let (peer_conn_tx, peer_conn_rx) = mpsc::channel(10);
    let mut transport_factory = MockTransportFactory::new();
    let mut peer_conn_rx_opt = Some(peer_conn_rx);
    transport_factory
        .expect_take_incoming_peer_connection_receiver()
        .returning(move || peer_conn_rx_opt.take());
    transport_factory.expect_setup_transport_server().returning(|_, _| Box::pin(async { Ok(()) }));

    let mut device_session_factory = MockDeviceSessionFactory::new();

    let session_manager = Arc::new(SessionManagerImpl::new(
        Arc::new(medium_manager),
        connection_info_monitor,
        data_link_factory,
        Box::new(transport_factory),
        Arc::new(device_session_factory),
        get_test_codec(),
    ));

    // Send an incoming connection listener (WifiHotspot representing adhoc)
    let (listener_active_tx, listener_active_rx) = watch::channel(true);
    let listener = DefaultIncomingConnectionListener {
        server_socket: Some(ServerSocket::Custom(mpsc::channel(1).1)),
        medium: ConnectionMedium::WifiHotspot,
        active_state: listener_active_rx,
    };
    active_server_sockets_tx.send(Box::new(listener)).await.unwrap();

    // Wait a brief moment for the listener to be registered
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // Verify it is registered in active_server_sockets
    {
        let sockets = session_manager.inner.active_server_sockets.lock().await;
        assert_eq!(sockets.len(), 1);
        let entry = sockets.values().next().unwrap();
        assert_eq!(entry.medium, ConnectionMedium::WifiHotspot);
    }
}

#[tokio::test]
async fn test_incoming_session_dispatch_multi_service() {
    let mut medium_manager = MockMediumManager::new();
    let (active_server_sockets_tx, active_server_sockets_rx) = mpsc::channel(10);
    let mut active_server_sockets_rx_opt = Some(active_server_sockets_rx);
    medium_manager
        .expect_active_server_sockets()
        .returning(move || Ok(active_server_sockets_rx_opt.take().unwrap()));

    let (_connection_info_tx, connection_info_rx) = watch::channel(HashMap::new());
    let connection_info_monitor = Arc::new(ConnectionInfoMonitor::new(connection_info_rx));

    let data_link_factory = Arc::new(MockDataLinkFactory::new());

    let (peer_conn_tx, peer_conn_rx) = mpsc::channel(10);
    let mut transport_factory = MockTransportFactory::new();
    let mut peer_conn_rx_opt = Some(peer_conn_rx);
    transport_factory
        .expect_take_incoming_peer_connection_receiver()
        .returning(move || peer_conn_rx_opt.take());
    transport_factory.expect_setup_transport_server().returning(|_, _| Box::pin(async { Ok(()) }));

    let mut device_session_factory = MockDeviceSessionFactory::new();

    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([3; 16]));
    let service_id1 = ServiceId::from_u128(1001);
    let service_id2 = ServiceId::from_u128(1002);

    let mut device_session = MockDeviceSession::new();
    let (_dev_session_active_tx, dev_session_active_rx) = watch::channel(true);
    device_session.expect_active_state().return_const(dev_session_active_rx);

    let (_quic_active_tx, quic_active_rx) = watch::channel(true);
    let mut mock_quic = MockComposedQuicConnection::new();
    mock_quic.expect_active_state().return_const(quic_active_rx);

    device_session
        .expect_inject_incoming_quic_connection()
        .returning(move |_, _| Box::pin(async move {}));

    let (tx, rx) = tokio::sync::mpsc::channel(10);
    let fake_session1 = FakeServerSideClientSession {
        session_id: ClientSessionId("sess_1".to_string()),
        device_info: DeviceInfo::default(),
    };
    let auth_res1 = ServerAuthenticationResult::Authenticated {
        session: Box::new(fake_session1),
        pin_code: None,
        unsecured_metadata: None,
    };
    let fake_session2 = FakeServerSideClientSession {
        session_id: ClientSessionId("sess_2".to_string()),
        device_info: DeviceInfo::default(),
    };
    let auth_res2 = ServerAuthenticationResult::Authenticated {
        session: Box::new(fake_session2),
        pin_code: None,
        unsecured_metadata: None,
    };

    let _ = tx.try_send(Some((service_id1, auth_res1)));
    let _ = tx.try_send(Some((service_id2, auth_res2)));

    device_session.expect_take_incoming_client_session_receiver().return_once(move || Some(rx));

    let device_session_arc: Arc<dyn DeviceSession> = Arc::new(device_session);
    let device_session_arc_clone = device_session_arc.clone();
    device_session_factory
        .expect_create_device_session()
        .returning(move |_, _, _, _, _| device_session_arc_clone.clone());

    let session_manager = Arc::new(SessionManagerImpl::new(
        Arc::new(medium_manager),
        connection_info_monitor,
        data_link_factory,
        Box::new(transport_factory),
        Arc::new(device_session_factory),
        get_test_codec(),
    ));

    let (_listener_active_tx, listener_active_rx) = watch::channel(true);
    let listener = DefaultIncomingConnectionListener {
        server_socket: Some(ServerSocket::Custom(mpsc::channel(1).1)),
        medium: ConnectionMedium::BleL2cap,
        active_state: listener_active_rx,
    };
    active_server_sockets_tx.send(Box::new(listener)).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let socket_id = {
        let sockets = session_manager.inner.active_server_sockets.lock().await;
        *sockets.keys().next().unwrap()
    };

    let mut rx1 = session_manager.register_server_listener(service_id1);
    let mut rx2 = session_manager.register_server_listener(service_id2);

    peer_conn_tx
        .send(IncomingPeerConnection {
            device_unique_id: device_id,
            device_info: DeviceInfo::default(),
            server_socket_id: socket_id,
            quic_connection: Box::new(mock_quic),
        })
        .await
        .unwrap();

    let res1 = rx1.recv().await.unwrap();
    let res2 = rx2.recv().await.unwrap();

    if let ServerAuthenticationResult::Authenticated { session, .. } = res1 {
        assert_eq!(session.client_session_id().0, "sess_1");
    } else {
        panic!("Expected Authenticated for service 1");
    }

    if let ServerAuthenticationResult::Authenticated { session, .. } = res2 {
        assert_eq!(session.client_session_id().0, "sess_2");
    } else {
        panic!("Expected Authenticated for service 2");
    }
}

#[tokio::test]
async fn test_incoming_session_dispatch_unregistered_service() {
    let mut medium_manager = MockMediumManager::new();
    let (active_server_sockets_tx, active_server_sockets_rx) = mpsc::channel(10);
    let mut active_server_sockets_rx_opt = Some(active_server_sockets_rx);
    medium_manager
        .expect_active_server_sockets()
        .returning(move || Ok(active_server_sockets_rx_opt.take().unwrap()));

    let (_connection_info_tx, connection_info_rx) = watch::channel(HashMap::new());
    let connection_info_monitor = Arc::new(ConnectionInfoMonitor::new(connection_info_rx));

    let data_link_factory = Arc::new(MockDataLinkFactory::new());

    let (peer_conn_tx, peer_conn_rx) = mpsc::channel(10);
    let mut transport_factory = MockTransportFactory::new();
    let mut peer_conn_rx_opt = Some(peer_conn_rx);
    transport_factory
        .expect_take_incoming_peer_connection_receiver()
        .returning(move || peer_conn_rx_opt.take());
    transport_factory.expect_setup_transport_server().returning(|_, _| Box::pin(async { Ok(()) }));

    let mut device_session_factory = MockDeviceSessionFactory::new();

    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([4; 16]));
    let unregistered_service_id = ServiceId::from_u128(777);

    let mut device_session = MockDeviceSession::new();
    let (_dev_session_active_tx, dev_session_active_rx) = watch::channel(true);
    device_session.expect_active_state().return_const(dev_session_active_rx);

    let (_quic_active_tx, quic_active_rx) = watch::channel(true);
    let mut mock_quic = MockComposedQuicConnection::new();
    mock_quic.expect_active_state().return_const(quic_active_rx);

    device_session
        .expect_inject_incoming_quic_connection()
        .returning(move |_, _| Box::pin(async move {}));

    let (tx, rx) = tokio::sync::mpsc::channel(10);
    let fake_session = FakeServerSideClientSession {
        session_id: ClientSessionId("unreg_sess".to_string()),
        device_info: DeviceInfo::default(),
    };
    let auth_res = ServerAuthenticationResult::Authenticated {
        session: Box::new(fake_session),
        pin_code: None,
        unsecured_metadata: None,
    };

    let _ = tx.try_send(Some((unregistered_service_id, auth_res)));

    device_session.expect_take_incoming_client_session_receiver().return_once(move || Some(rx));

    let device_session_arc: Arc<dyn DeviceSession> = Arc::new(device_session);
    let device_session_arc_clone = device_session_arc.clone();
    device_session_factory
        .expect_create_device_session()
        .returning(move |_, _, _, _, _| device_session_arc_clone.clone());

    let session_manager = Arc::new(SessionManagerImpl::new(
        Arc::new(medium_manager),
        connection_info_monitor,
        data_link_factory,
        Box::new(transport_factory),
        Arc::new(device_session_factory),
        get_test_codec(),
    ));

    let (_listener_active_tx, listener_active_rx) = watch::channel(true);
    let listener = DefaultIncomingConnectionListener {
        server_socket: Some(ServerSocket::Custom(mpsc::channel(1).1)),
        medium: ConnectionMedium::BleL2cap,
        active_state: listener_active_rx,
    };
    active_server_sockets_tx.send(Box::new(listener)).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let socket_id = {
        let sockets = session_manager.inner.active_server_sockets.lock().await;
        *sockets.keys().next().unwrap()
    };

    peer_conn_tx
        .send(IncomingPeerConnection {
            device_unique_id: device_id,
            device_info: DeviceInfo::default(),
            server_socket_id: socket_id,
            quic_connection: Box::new(mock_quic),
        })
        .await
        .unwrap();

    // Allow time for incoming session forwarder to execute without panicking
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
}
