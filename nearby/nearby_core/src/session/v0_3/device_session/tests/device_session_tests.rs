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

use crate::discovery::MockDiscoveryEngine;
use crate::medium::{ConnectionMedium, NetworkRole};
use crate::service_registration::MockBroadcastEngine;
use crate::session::v0_3::data_link::{
    ConnectionConstraints, DataLinkError, MockDataLinkFactory, MockDeviceDataLink,
    QuicConnectionUpdateResult,
};
use crate::session::v0_3::device_session::device_session_impl::DeviceSessionImpl;
use crate::session::v0_3::device_session::DeviceSession;
use crate::session::v0_3::transport::{
    AuthLevel, ComposedQuicConnection, MockAuthContext, MockComposedQuicConnection, PinCode,
    PinCompareData,
};
use crate::session::SessionError;
use crate::{AuthenticationResult, OptimizationProfile, SessionConfig};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::ServiceId;

fn create_test_device_session() -> (Arc<DeviceSessionImpl>, watch::Sender<bool>) {
    let mut data_link = MockDeviceDataLink::new();
    let (quic_update_tx, quic_update_rx) =
        tokio::sync::watch::channel(QuicConnectionUpdateResult {
            request_id: 0,
            quic_connection: None,
            error: None,
        });
    let _ = data_link.expect_quic_connection_update_state().return_const(quic_update_rx);
    let _ = Box::leak(Box::new(quic_update_tx));

    let (active_tx, active_rx) = watch::channel(true);
    let _ = data_link.expect_active_state().return_const(active_rx);
    let _ =
        data_link.expect_update_connection_constraints().returning(|_, _, _| Box::pin(async {}));

    let mut data_link_factory = MockDataLinkFactory::new();
    let _ = data_link_factory.expect_create().return_once(move |_, _, _| Box::new(data_link));

    let (_info_tx, info_rx) = watch::channel(Vec::new());
    let broadcast_engine = Arc::new(MockBroadcastEngine::new());
    let discovery_engine = Arc::new(MockDiscoveryEngine::new());

    let device_session = Arc::new(DeviceSessionImpl::new(
        info_rx,
        broadcast_engine,
        discovery_engine,
        Arc::new(data_link_factory),
    ));

    (device_session, active_tx)
}

#[tokio::test]
async fn test_aggregate_connection_constraints_empty() {
    let (device_session, _active_tx) = create_test_device_session();
    let constraints = device_session.state.lock().await.aggregate_connection_constraints();
    assert!(constraints.is_none());
}

#[tokio::test]
async fn test_create_session_low_bandwidth_constraints() {
    let (device_session, _active_tx) = create_test_device_session();
    let cancellation_token = CancellationToken::new();

    let session_task = {
        let dev_sess = device_session.clone();
        let cancel_tok = cancellation_token.clone();
        tokio::spawn(async move {
            dev_sess
                .create_session(
                    ServiceId::from_u128(1),
                    None,
                    OptimizationProfile::SmallMessage,
                    SessionConfig::default(),
                    cancel_tok,
                )
                .await
        })
    };

    tokio::task::yield_now().await;

    let constraints = device_session.state.lock().await.aggregate_connection_constraints();
    assert_eq!(constraints, Some(ConnectionConstraints::LowBandwidth));

    cancellation_token.cancel();
    let res = session_task.await.unwrap();
    assert!(matches!(res, Err(SessionError::Cancelled)));
}

#[tokio::test]
async fn test_multiple_sessions_aggregate_high_bandwidth_bulk() {
    let (device_session, _active_tx) = create_test_device_session();
    let cancel_token1 = CancellationToken::new();
    let cancel_token2 = CancellationToken::new();

    let _task1 = {
        let dev_sess = device_session.clone();
        let cancel_tok = cancel_token1.clone();
        tokio::spawn(async move {
            dev_sess
                .create_session(
                    ServiceId::from_u128(1),
                    None,
                    OptimizationProfile::SmallMessage,
                    SessionConfig::default(),
                    cancel_tok,
                )
                .await
        })
    };

    let _task2 = {
        let dev_sess = device_session.clone();
        let cancel_tok = cancel_token2.clone();
        tokio::spawn(async move {
            dev_sess
                .create_session(
                    ServiceId::from_u128(2),
                    None,
                    OptimizationProfile::BulkTransfer,
                    SessionConfig::default(),
                    cancel_tok,
                )
                .await
        })
    };

    tokio::task::yield_now().await;

    let constraints = device_session.state.lock().await.aggregate_connection_constraints();
    assert_eq!(
        constraints,
        Some(ConnectionConstraints::HighBandwidth {
            optimization_profile: OptimizationProfile::BulkTransfer,
            expect_concurrent_sessions: false,
        })
    );

    cancel_token1.cancel();
    cancel_token2.cancel();
}

#[tokio::test]
async fn test_session_cancellation_cleans_up_constraints() {
    let (device_session, _active_tx) = create_test_device_session();
    let cancellation_token = CancellationToken::new();

    let session_task = {
        let dev_sess = device_session.clone();
        let cancel_tok = cancellation_token.clone();
        tokio::spawn(async move {
            dev_sess
                .create_session(
                    ServiceId::from_u128(1),
                    None,
                    OptimizationProfile::SmallMessage,
                    SessionConfig::default(),
                    cancel_tok,
                )
                .await
        })
    };

    tokio::task::yield_now().await;
    assert!(device_session.state.lock().await.aggregate_connection_constraints().is_some());

    cancellation_token.cancel();
    let _ = session_task.await.unwrap();

    let constraints = device_session.state.lock().await.aggregate_connection_constraints();
    assert!(constraints.is_none());
}

#[tokio::test]
async fn test_device_session_active_state() {
    let (device_session, active_tx) = create_test_device_session();
    let active_rx = device_session.active_state();
    assert!(*active_rx.borrow());

    let _ = active_tx.send(false);
    assert!(!*active_rx.borrow());
}

#[tokio::test]
async fn test_bulk_transfer_pin_compare_and_wfd_upgrade() {
    let mut data_link = MockDeviceDataLink::new();
    let (quic_update_tx, quic_update_rx) =
        tokio::sync::watch::channel(QuicConnectionUpdateResult {
            request_id: 0,
            quic_connection: None,
            error: None,
        });
    let _ = data_link.expect_quic_connection_update_state().return_const(quic_update_rx);

    let (active_tx, active_rx) = watch::channel(true);
    let _ =
        data_link.expect_update_connection_constraints().returning(|_, _, _| Box::pin(async {}));

    let mut data_link_factory = MockDataLinkFactory::new();
    let _ = data_link_factory.expect_create().return_once(move |_, _, _| Box::new(data_link));

    let (_info_tx, info_rx) = watch::channel(Vec::new());
    let broadcast_engine = Arc::new(MockBroadcastEngine::new());
    let discovery_engine = Arc::new(MockDiscoveryEngine::new());

    let device_session = Arc::new(DeviceSessionImpl::new(
        info_rx,
        broadcast_engine,
        discovery_engine,
        Arc::new(data_link_factory),
    ));

    // 1. Create a QuicConnection with medium L2cap and request_id = 0
    let mut ble_auth_context = MockAuthContext::new();
    let (_auth_level_tx, auth_level_rx) = watch::channel(AuthLevel::Unauthenticated);
    let _ = ble_auth_context.expect_auth_level().return_const(auth_level_rx);
    let _ = ble_auth_context.expect_pin_compare_request().returning(|_, _| {
        Ok(PinCompareData {
            pin_code: PinCode("123456".to_string()),
            unencrypted_metadata: Some(vec![10, 20, 30]),
        })
    });
    let _ = ble_auth_context.expect_on_pin_compare_result().returning(|accepted| {
        assert!(accepted);
        Ok(())
    });
    let ble_auth_context = Arc::new(ble_auth_context);

    let mut ble_quic_conn = MockComposedQuicConnection::new();
    let _ = ble_quic_conn.expect_connection_medium().return_const(ConnectionMedium::BleL2cap);
    let ble_auth_ctx_clone = ble_auth_context.clone();
    let _ = ble_quic_conn.expect_auth_context().returning(move || ble_auth_ctx_clone.clone());
    let ble_quic_conn: Arc<dyn ComposedQuicConnection> = Arc::new(ble_quic_conn);

    let _ = quic_update_tx.send(QuicConnectionUpdateResult {
        request_id: 0,
        quic_connection: Some(ble_quic_conn),
        error: None,
    });

    let service_id = ServiceId::from_u128(42);

    // 1. Create a new session with high bandwidth Bulk transfer
    let dev_sess = device_session.clone();
    let session_task = tokio::spawn(async move {
        dev_sess
            .create_session(
                service_id,
                None,
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
    });

    // 2. Verify the pin compare process runs
    let auth_result = session_task.await.unwrap().unwrap();
    let pin_compare_handler = match auth_result {
        AuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => {
            assert_eq!(pin_compare_handler.pin_code(), "123456");
            assert_eq!(pin_compare_handler.unsecured_metadata(), Some(&[10, 20, 30][..]));
            pin_compare_handler
        }
        _ => panic!("Expected PinCodeCompareRequired authentication result"),
    };

    // 3. Prepare highspeed WFD QuicConnection
    let mut wfd_quic_conn = MockComposedQuicConnection::new();
    let _ = wfd_quic_conn
        .expect_connection_medium()
        .return_const(ConnectionMedium::WifiDirect { network_role: NetworkRole::Host });
    let _ = wfd_quic_conn
        .expect_open_client_session()
        .returning(|_, _, _, _, _| Box::pin(async { Ok(Some(vec![40, 50, 60])) }));

    // Start accepting PIN comparison
    let accept_task = tokio::spawn(async move { pin_compare_handler.accept().await });

    // Update QuicConnection to highspeed WFD
    tokio::task::yield_now().await;
    let _ = quic_update_tx.send(QuicConnectionUpdateResult {
        request_id: 100,
        quic_connection: Some(Arc::new(wfd_quic_conn)),
        error: None,
    });

    // 4. Verify the session is set up
    let client_session = accept_task.await.unwrap().unwrap();
    assert!(!client_session.client_session_id().0.is_empty());
}

#[tokio::test]
async fn test_bulk_transfer_wfd_upgrade_failure_clears_constraints() {
    let mut data_link = MockDeviceDataLink::new();
    let (quic_update_tx, quic_update_rx) =
        tokio::sync::watch::channel(QuicConnectionUpdateResult {
            request_id: 0,
            quic_connection: None,
            error: None,
        });
    let _ = data_link.expect_quic_connection_update_state().return_const(quic_update_rx);

    let last_constraints = Arc::new(std::sync::Mutex::new(None));
    let last_constraints_clone = last_constraints.clone();
    let _ = data_link.expect_update_connection_constraints().returning(
        move |_req_id, _handle, constraints| {
            *last_constraints_clone.lock().unwrap() = constraints;
            Box::pin(async {})
        },
    );

    let mut data_link_factory = MockDataLinkFactory::new();
    let _ = data_link_factory.expect_create().return_once(move |_, _, _| Box::new(data_link));

    let (_info_tx, info_rx) = watch::channel(Vec::new());
    let broadcast_engine = Arc::new(MockBroadcastEngine::new());
    let discovery_engine = Arc::new(MockDiscoveryEngine::new());

    let device_session = Arc::new(DeviceSessionImpl::new(
        info_rx,
        broadcast_engine,
        discovery_engine,
        Arc::new(data_link_factory),
    ));

    // 1. Create a QuicConnection with medium L2cap and request_id = 0
    let mut ble_auth_context = MockAuthContext::new();
    let (_auth_level_tx, auth_level_rx) = watch::channel(AuthLevel::Unauthenticated);
    let _ = ble_auth_context.expect_auth_level().return_const(auth_level_rx);
    let _ = ble_auth_context.expect_pin_compare_request().returning(|_, _| {
        Ok(PinCompareData {
            pin_code: PinCode("654321".to_string()),
            unencrypted_metadata: Some(vec![1, 2, 3]),
        })
    });
    let _ = ble_auth_context.expect_on_pin_compare_result().returning(|accepted| {
        assert!(accepted);
        Ok(())
    });
    let ble_auth_context = Arc::new(ble_auth_context);

    let mut ble_quic_conn = MockComposedQuicConnection::new();
    let _ = ble_quic_conn.expect_connection_medium().return_const(ConnectionMedium::BleL2cap);
    let ble_auth_ctx_clone = ble_auth_context.clone();
    let _ = ble_quic_conn.expect_auth_context().returning(move || ble_auth_ctx_clone.clone());
    let _ = ble_quic_conn.expect_close_client_session().returning(|_| Box::pin(async {}));
    let ble_quic_conn: Arc<dyn ComposedQuicConnection> = Arc::new(ble_quic_conn);

    let _ = quic_update_tx.send(QuicConnectionUpdateResult {
        request_id: 0,
        quic_connection: Some(ble_quic_conn.clone()),
        error: None,
    });

    let service_id = ServiceId::from_u128(42);

    // 1. Create a new session with high bandwidth Bulk transfer
    let dev_sess = device_session.clone();
    let session_task = tokio::spawn(async move {
        dev_sess
            .create_session(
                service_id,
                None,
                OptimizationProfile::BulkTransfer,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
    });

    // 2. Verify the pin compare process runs
    let auth_result = session_task.await.unwrap().unwrap();
    let pin_compare_handler = match auth_result {
        AuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => {
            assert_eq!(pin_compare_handler.pin_code(), "654321");
            pin_compare_handler
        }
        _ => panic!("Expected PinCodeCompareRequired authentication result"),
    };

    // 3. Start accepting PIN comparison
    let dev_sess_clone = device_session.clone();
    let accept_task = tokio::spawn(async move { pin_compare_handler.accept().await });

    // Emulate WFD setup failure: datalink returns old QuicConnection (BleL2cap) with an error and max request ID
    tokio::task::yield_now().await;
    let _ = quic_update_tx.send(QuicConnectionUpdateResult {
        request_id: 100,
        quic_connection: Some(ble_quic_conn),
        error: Some(DataLinkError::ConnectionFailure("WFD setup failed".to_string())),
    });

    // Accept returns error because connection upgrade failed
    let accept_res = accept_task.await.unwrap();
    assert!(accept_res.is_err());

    // Give time for connection failure to propagate and clear the session
    for _ in 0..10 {
        tokio::task::yield_now().await;
        if dev_sess_clone.state.lock().await.aggregate_connection_constraints().is_none() {
            break;
        }
    }

    // Verify constraints are cleared (None) and datalink was updated with None constraints
    assert_eq!(dev_sess_clone.state.lock().await.aggregate_connection_constraints(), None);
    assert_eq!(*last_constraints.lock().unwrap(), None);
}

#[tokio::test]
async fn test_pin_compare_cancel_ignored() {
    let mut data_link = MockDeviceDataLink::new();
    let (quic_update_tx, quic_update_rx) =
        tokio::sync::watch::channel(QuicConnectionUpdateResult {
            request_id: 0,
            quic_connection: None,
            error: None,
        });
    let _ = data_link.expect_quic_connection_update_state().return_const(quic_update_rx);

    let (active_tx, active_rx) = watch::channel(true);
    let _ =
        data_link.expect_update_connection_constraints().returning(|_, _, _| Box::pin(async {}));

    let mut data_link_factory = MockDataLinkFactory::new();
    let _ = data_link_factory.expect_create().return_once(move |_, _, _| Box::new(data_link));

    let (_info_tx, info_rx) = watch::channel(Vec::new());
    let broadcast_engine = Arc::new(MockBroadcastEngine::new());
    let discovery_engine = Arc::new(MockDiscoveryEngine::new());

    let device_session = Arc::new(DeviceSessionImpl::new(
        info_rx,
        broadcast_engine,
        discovery_engine,
        Arc::new(data_link_factory),
    ));

    let mut ble_auth_context = MockAuthContext::new();
    let (_auth_level_tx, auth_level_rx) = watch::channel(AuthLevel::Unauthenticated);
    let _ = ble_auth_context.expect_auth_level().return_const(auth_level_rx);
    let _ = ble_auth_context.expect_pin_compare_request().returning(|_, _| {
        Ok(PinCompareData { pin_code: PinCode("111111".to_string()), unencrypted_metadata: None })
    });
    let _ = ble_auth_context.expect_on_pin_compare_result().returning(|accepted| {
        assert!(accepted);
        Ok(())
    });
    let ble_auth_context = Arc::new(ble_auth_context);

    let mut ble_quic_conn = MockComposedQuicConnection::new();
    let _ = ble_quic_conn.expect_connection_medium().return_const(ConnectionMedium::BleL2cap);
    let ble_auth_ctx_clone = ble_auth_context.clone();
    let _ = ble_quic_conn.expect_auth_context().returning(move || ble_auth_ctx_clone.clone());
    let _ = ble_quic_conn
        .expect_open_client_session()
        .returning(|_, _, _, _, _| Box::pin(async { Ok(None) }));
    let ble_quic_conn: Arc<dyn ComposedQuicConnection> = Arc::new(ble_quic_conn);

    let _ = quic_update_tx.send(QuicConnectionUpdateResult {
        request_id: 100,
        quic_connection: Some(ble_quic_conn),
        error: None,
    });

    let service_id = ServiceId::from_u128(42);
    let dev_sess = device_session.clone();
    let session_task = tokio::spawn(async move {
        dev_sess
            .create_session(
                service_id,
                None,
                OptimizationProfile::SmallMessage,
                SessionConfig::default(),
                CancellationToken::new(),
            )
            .await
    });

    let auth_result = session_task.await.unwrap().unwrap();
    let pin_compare_handler = match auth_result {
        AuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => pin_compare_handler,
        _ => panic!("Expected PinCodeCompareRequired"),
    };

    let session_id_u64 = u64::try_from(pin_compare_handler.client_session_id()).unwrap();
    // Cancel is ignored during PinCompare state
    device_session.remove_session(session_id_u64, true).await;

    // PinCompareHandler can still accept successfully because cancel was ignored
    let accept_res = pin_compare_handler.accept().await;
    assert!(accept_res.is_ok());
}
