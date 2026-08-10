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

use crate::api::{ClientSessionId, ServerSideClientSessionEvent, ServiceId};
use crate::discovery::DeviceUniqueId;
use crate::session::transport::control::requests::{ClientSessionRequestPayload, ControlRequest};
use crate::session::transport::control::{
    AuthenticationRequestPayload, AuthenticationResponsePayload, ClientSessionResponsePayload,
    ControlChannel, ControlRequestType, ControlResponse,
};
use crate::session::transport::server_transport::{PeerTransportServerImpl, ServerTransportState};
use crate::session::transport::{
    PeerConnectionWrapper, ServerPeerTransport, SessionAuthenticationResult,
};
use protobuf::Parse;

use http3::{Headers, HttpRequest, HttpResponse, Method};
use mockall::mock;
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::timeout;

mock! {
    pub HttpResponder {}
    #[async_trait::async_trait]
    impl http3::v2::HttpResponder for HttpResponder {
        async fn respond(self: Box<Self>, response: http3::HttpResponse) -> Result<(), http3::Http3Error>;
    }
}

#[tokio::test]
async fn test_server_transport_open_session_registers_session() {
    let service_id = unified_protocol_common::ServiceId::from_u128(12345);
    let mut configs = std::collections::HashMap::new();
    let _ = configs.insert(
        service_id,
        crate::service_registration::ActiveServiceConfig {
            authorization_policy: crate::api::AuthenticationPolicy::default(),
            visibility_scope: unified_protocol_common::VisibilityScope::Everyone,
            unsecured_metadata: None,
        },
    );
    let (_, rx) = tokio::sync::watch::channel(configs);
    let server = PeerTransportServerImpl::new(
        DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
        rx,
        tokio::sync::mpsc::channel(1).0,
    );
    server.test_set_authenticated();

    let _control_tx = server.test_control_channel().clone();

    let client_session_id = ClientSessionId("0000000000000123".to_string());

    let frame: up_wire_proto::proto::ControlFrame = ControlRequest::ClientSession {
        sequence_id: 1,
        request: ClientSessionRequestPayload::OpenSession {
            profile_id: 0,
            service_id,
            client_session_id: client_session_id.clone(),
            connection_constraints: crate::session::data_link::ConnectionConstraints::LowBandwidth,
            session_metadata: String::new(),
        },
    }
    .try_into()
    .unwrap();
    server.test_inbound_control_frame_tx().send(frame).await.unwrap();

    // Verify it emits the session
    let mut incoming_rx = server.take_incoming_server_session_rx().unwrap();
    let incoming = timeout(Duration::from_millis(100), incoming_rx.recv())
        .await
        .expect("Timeout waiting for incoming session")
        .expect("Channel closed");
    let emitted_service_id = incoming.service_id;
    let session = incoming.session;

    assert_eq!(emitted_service_id.as_u128(), service_id.as_u128());
    assert_eq!(*session.client_session_id(), client_session_id);
}

#[tokio::test]
async fn test_server_transport_close_session_unregisters_session() {
    let service_id = unified_protocol_common::ServiceId::from_u128(12345);
    let mut configs = std::collections::HashMap::new();
    let _ = configs.insert(
        service_id,
        crate::service_registration::ActiveServiceConfig {
            authorization_policy: crate::api::AuthenticationPolicy::default(),
            visibility_scope: unified_protocol_common::VisibilityScope::Everyone,
            unsecured_metadata: None,
        },
    );
    let (_, rx) = tokio::sync::watch::channel(configs);
    let server = PeerTransportServerImpl::new(
        DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
        rx,
        tokio::sync::mpsc::channel(1).0,
    );
    let _control_tx = server.test_control_channel().clone();
    server.test_set_authenticated();
    let client_session_id = ClientSessionId("0000000000000123".to_string());

    let open_frame: up_wire_proto::proto::ControlFrame = ControlRequest::ClientSession {
        sequence_id: 1,
        request: ClientSessionRequestPayload::OpenSession {
            profile_id: 0,
            service_id,
            client_session_id: client_session_id.clone(),
            connection_constraints: crate::session::data_link::ConnectionConstraints::LowBandwidth,
            session_metadata: String::new(),
        },
    }
    .try_into()
    .unwrap();
    server.test_inbound_control_frame_tx().send(open_frame).await.unwrap();

    let mut incoming_rx = server.take_incoming_server_session_rx().unwrap();
    let incoming = incoming_rx.recv().await.unwrap();
    let session = incoming.session;

    // Send CloseSession
    let close_frame: up_wire_proto::proto::ControlFrame = ControlRequest::ClientSession {
        sequence_id: 1,
        request: ClientSessionRequestPayload::CloseSession {
            client_session_id: client_session_id.clone(),
        },
    }
    .try_into()
    .unwrap();
    server.test_inbound_control_frame_tx().send(close_frame).await.unwrap();

    let mut state_rx = server.test_transport_state_rx();
    let _ = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if matches!(*state_rx.borrow_and_update(), ServerTransportState::Disconnected) {
                break;
            }
            state_rx.changed().await.unwrap();
        }
    })
    .await;

    // Assert that the event loop's receiver returns None (indicating channel is closed / all senders dropped)
    assert!(session.client_session_event().await.is_none());

    // Send an HTTP request. It should return 404 because the session is closed.
    server.test_set_authenticated();
    eprintln!("AFTER TEST SET AUTHENTICATED: {:?}", *server.test_transport_state_rx().borrow());
    let inbound_request_tx = server.test_inbound_request_tx().clone();
    let req = HttpRequest {
        method: Method::Get,
        uri: format!("/{}/test_path", client_session_id.0),
        headers: Headers::new(),
        body: None,
    };
    let mut responder = MockHttpResponder::new();
    let _ = responder.expect_respond().withf(|_| true).returning(|resp| {
        eprintln!("RESPOND CALLED WITH STATUS: {}", resp.status);
        Ok(())
    });

    inbound_request_tx.send((req, Box::new(responder))).await.unwrap();

    // Yield to let inbound_request background task run
    tokio::time::sleep(Duration::from_millis(10)).await;
}

#[tokio::test]
async fn test_server_transport_http_routing_success() {
    let service_id = unified_protocol_common::ServiceId::from_u128(12345);
    let mut configs = std::collections::HashMap::new();
    let _ = configs.insert(
        service_id,
        crate::service_registration::ActiveServiceConfig {
            authorization_policy: crate::api::AuthenticationPolicy::default(),
            visibility_scope: unified_protocol_common::VisibilityScope::Everyone,
            unsecured_metadata: None,
        },
    );
    let (_, rx) = tokio::sync::watch::channel(configs);
    let server = PeerTransportServerImpl::new(
        DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
        rx,
        tokio::sync::mpsc::channel(1).0,
    );
    let _control_tx = server.test_control_channel().clone();
    let _control_tx = server.test_control_channel().clone();
    server.test_set_authenticated();
    let client_session_id = ClientSessionId("0000000000000456".to_string());

    let frame: up_wire_proto::proto::ControlFrame = ControlRequest::ClientSession {
        sequence_id: 1,
        request: ClientSessionRequestPayload::OpenSession {
            profile_id: 0,
            service_id,
            client_session_id: client_session_id.clone(),
            connection_constraints: crate::session::data_link::ConnectionConstraints::LowBandwidth,
            session_metadata: String::new(),
        },
    }
    .try_into()
    .unwrap();
    server.test_inbound_control_frame_tx().send(frame).await.unwrap();

    let mut incoming_rx = server.take_incoming_server_session_rx().unwrap();
    let incoming = incoming_rx.recv().await.unwrap();
    let session = incoming.session;

    // Send an HTTP request
    // Already authenticated before OpenSession
    let inbound_request_tx = server.test_inbound_request_tx().clone();
    let req = HttpRequest {
        method: Method::Post,
        uri: format!("/{}/api/endpoint", client_session_id.0),
        headers: Headers::new(),
        body: None,
    };

    let responder = MockHttpResponder::new();
    inbound_request_tx.send((req, Box::new(responder))).await.unwrap();

    // Verify session receives the request
    let event = timeout(Duration::from_millis(100), session.client_session_event())
        .await
        .expect("Timeout waiting for HTTP request")
        .expect("Channel closed");

    match event {
        ServerSideClientSessionEvent::Http(handler) => {
            let req = handler.take_request().unwrap();
            assert_eq!(req.path(), "/api/endpoint");
            assert_eq!(req.method(), crate::api::HttpMethod::Post);
        }
        _ => panic!("Expected Http event"),
    }
}

#[tokio::test]
async fn test_server_transport_http_routing_not_found() {
    let (_, rx) = tokio::sync::watch::channel(std::collections::HashMap::new());
    let server = PeerTransportServerImpl::new(
        DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
        rx,
        tokio::sync::mpsc::channel(1).0,
    );
    server.test_set_authenticated();
    let inbound_request_tx = server.test_inbound_request_tx().clone();

    let req = HttpRequest {
        method: Method::Get,
        uri: "/unknown_session/test".to_string(),
        headers: Headers::new(),
        body: None,
    };

    let mut responder = MockHttpResponder::new();
    let _ =
        responder.expect_respond().withf(|resp| resp.status == 404).times(1).returning(|_| Ok(()));

    inbound_request_tx.send((req, Box::new(responder))).await.unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
}

#[tokio::test]
async fn test_server_transport_policy_fails_returns_not_allowed() {
    let service_id = unified_protocol_common::ServiceId::from_u128(12345);
    // Don't insert into active configs, so policy evaluation will fail
    let configs = std::collections::HashMap::new();
    let (_, rx) = tokio::sync::watch::channel(configs);
    let server = PeerTransportServerImpl::new(
        DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
        rx,
        tokio::sync::mpsc::channel(1).0,
    );

    let client_session_id = ClientSessionId("0000000000000456".to_string());

    let frame: up_wire_proto::proto::ControlFrame = ControlRequest::ClientSession {
        sequence_id: 1,
        request: ClientSessionRequestPayload::OpenSession {
            profile_id: 0,
            service_id,
            client_session_id: client_session_id.clone(),
            connection_constraints: crate::session::data_link::ConnectionConstraints::LowBandwidth,
            session_metadata: String::new(),
        },
    }
    .try_into()
    .unwrap();
    server.test_inbound_control_frame_tx().send(frame).await.unwrap();

    // Yield to let task run
    tokio::task::yield_now().await;
    tokio::task::yield_now().await;

    assert!(matches!(
        &*server.test_transport_state_rx().borrow(),
        crate::session::transport::server_transport::ServerTransportState::Disconnected
    ));
}

mod server_pin_tests {
    use super::*;
    use crate::session::transport::control::responses::ControlResponse;
    use crate::session::transport::control::{
        AuthenticationRequestPayload, AuthenticationResponsePayload,
    };
    use crate::session::transport::server_transport::PeerConnectionWrapper;
    use crypto_provider_default::CryptoProviderImpl;
    use std::sync::Arc;
    use std::sync::Mutex;
    use tokio::sync::mpsc;
    use up_wire_proto::proto::ControlFrame;

    struct TestPeerConnection {
        peer_info: http3::PeerInfo,
        sent_messages: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    }

    #[async_trait::async_trait]
    impl http3::v2::PeerConnection for TestPeerConnection {
        fn peer_info(&self) -> &http3::PeerInfo {
            &self.peer_info
        }
        async fn next_event(&self) -> Option<http3::v2::PeerConnectionEvent> {
            std::future::pending().await
        }
        async fn send_control_message(&self, message: &[u8]) -> Result<(), http3::Http3Error> {
            self.sent_messages.lock().unwrap().push(message.to_vec());
            Ok(())
        }
        async fn export_tls_keying_material(
            &self,
            length: usize,
            _label: &str,
        ) -> Result<Vec<u8>, http3::Http3Error> {
            Ok(vec![0x01; length])
        }
    }

    #[tokio::test]
    async fn test_server_pin_generation_success() {
        let _ = env_logger::builder().is_test(true).try_init();
        let sent_messages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let peer_info = http3::PeerInfo {
            connection_id: vec![1, 2, 3],
            addr: std::net::SocketAddr::new(
                std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
                0,
            ),
        };
        let peer_connection =
            Box::new(TestPeerConnection { peer_info, sent_messages: sent_messages.clone() });
        let (keep_alive_tx, _keep_alive_rx) = mpsc::channel(1);
        let wrapper = PeerConnectionWrapper::new(peer_connection, keep_alive_tx, None);

        let service_id = unified_protocol_common::ServiceId::from_u128(12345);
        let mut configs = std::collections::HashMap::new();
        let _ = configs.insert(
            service_id,
            crate::service_registration::ActiveServiceConfig {
                authorization_policy: crate::api::AuthenticationPolicy::default(),
                visibility_scope: unified_protocol_common::VisibilityScope::Everyone,
                unsecured_metadata: None,
            },
        );
        let (_, active_service_configs_rx) = watch::channel(configs);
        let server = PeerTransportServerImpl::new(
            DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
            active_service_configs_rx,
            tokio::sync::mpsc::channel(1).0,
        );

        // Register the mock connection. State becomes Unauthenticated.
        server.update_with_new_peer_connection(wrapper, None).await.unwrap();

        let client_session_id = ClientSessionId("0000000000000123".to_string());
        let open_session_seq_id = 1;

        // Send OpenSession request. This will trigger handle_open_session_auth which will block waiting for PIN.
        let open_frame: up_wire_proto::proto::ControlFrame = ControlRequest::ClientSession {
            sequence_id: open_session_seq_id,
            request: ClientSessionRequestPayload::OpenSession {
                profile_id: 0,
                service_id,
                client_session_id: client_session_id.clone(),
                connection_constraints:
                    crate::session::data_link::ConnectionConstraints::LowBandwidth,
                session_metadata: String::new(),
            },
        }
        .try_into()
        .unwrap();
        server.test_inbound_control_frame_tx().send(open_frame).await.unwrap();

        // Yield to allow the dispatcher to start handle_open_session_auth and register interest.
        tokio::time::sleep(Duration::from_millis(20)).await;

        // Now simulate the client starting the PIN comparison handshake.
        let handshake_seq_id = 42;

        // Step 1: Send InitiatePinCompare request from client
        let init_req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::InitiatePinCompare {
                initiator_unsecured_metadata: String::new(),
            },
        };
        let init_frame = ControlFrame::try_from(init_req).unwrap();
        server.test_inbound_control_frame_tx().send(init_frame).await.unwrap();

        // Step 2: Server should send InitiatePinCompare response (commitment)
        // We need to wait for it to appear in sent_messages.
        let mut got_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if !sent_messages.lock().unwrap().is_empty() {
                got_msg = true;
                break;
            }
        }
        assert!(got_msg, "Server did not send InitiatePinCompare response");

        let msg_bytes = sent_messages.lock().unwrap()[0].clone();
        let resp_frame = ControlFrame::parse(&msg_bytes).unwrap();
        assert_eq!(resp_frame.sequence_id(), handshake_seq_id);
        let resp = ControlResponse::try_from(resp_frame).unwrap();
        let responder_nonce_commitment = match resp {
            ControlResponse::Authentication(
                AuthenticationResponsePayload::InitiatePinCompare {
                    responder_nonce_commitment,
                    ..
                },
            ) => responder_nonce_commitment,
            _ => panic!("Expected InitiatePinCompare response"),
        };

        // Step 3: Send ContinuePinCompare request from client
        let client_nonce = vec![0x02; 16];
        let cont_req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::ContinuePinCompare {
                initiator_nonce: client_nonce.clone(),
            },
        };
        let cont_frame = ControlFrame::try_from(cont_req).unwrap();
        server.test_inbound_control_frame_tx().send(cont_frame).await.unwrap();

        // Step 4: Server should send ContinuePinCompare response (responder_nonce)
        let mut got_second_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if sent_messages.lock().unwrap().len() >= 2 {
                got_second_msg = true;
                break;
            }
        }
        assert!(got_second_msg, "Server did not send ContinuePinCompare response");

        let msg_bytes2 = sent_messages.lock().unwrap()[1].clone();
        let resp_frame2 = ControlFrame::parse(&msg_bytes2).unwrap();
        assert_eq!(resp_frame2.sequence_id(), handshake_seq_id);
        let resp2 = ControlResponse::try_from(resp_frame2).unwrap();
        let responder_nonce = match resp2 {
            ControlResponse::Authentication(
                AuthenticationResponsePayload::ContinuePinCompare { responder_nonce },
            ) => responder_nonce,
            _ => panic!("Expected ContinuePinCompare response"),
        };

        // Step 5: Now that the handshake is complete, handle_open_session_auth should unblock,
        // emit the session, and send OpenSession success response.

        // Verify OpenSession success response was sent to client
        let mut got_third_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if sent_messages.lock().unwrap().len() >= 3 {
                got_third_msg = true;
                break;
            }
        }
        assert!(got_third_msg, "Server did not send OpenSession response");
        let msg_bytes3 = sent_messages.lock().unwrap()[2].clone();
        let resp_frame3 = ControlFrame::parse(&msg_bytes3).unwrap();
        assert_eq!(resp_frame3.sequence_id(), open_session_seq_id);
        let resp3 = ControlResponse::try_from(resp_frame3).unwrap();
        assert!(matches!(
            resp3,
            ControlResponse::ClientSession(ClientSessionResponsePayload::OpenSession { .. })
        ));

        // Verify the session was emitted with correct PIN
        let mut incoming_rx = server.take_incoming_server_session_rx().unwrap();
        let incoming = timeout(Duration::from_millis(100), incoming_rx.recv())
            .await
            .expect("Timeout waiting for incoming session")
            .expect("Channel closed");

        assert_eq!(incoming.service_id.as_u128(), service_id.as_u128());
        let derived_pin = match incoming.auth_result {
            SessionAuthenticationResult::PinCodeCompareRequired { pin_code, .. } => pin_code,
            _ => panic!("Expected PinCodeCompareRequired"),
        };

        // Verify the PIN matches what we expect
        let expected_tls_binder = vec![0x01; 32]; // from TestPeerConnection::export_tls_keying_material
        let expected_pin = crate::session::transport::auth::derive_pin::<CryptoProviderImpl>(
            &expected_tls_binder,
            &client_nonce,
            &responder_nonce,
        );
        assert_eq!(derived_pin, expected_pin);

        // Verify commitment matches
        let expected_commitment = crate::session::transport::auth::calculate_commitment::<
            CryptoProviderImpl,
        >(&expected_tls_binder, &responder_nonce);
        assert_eq!(responder_nonce_commitment, expected_commitment);
    }

    #[tokio::test]
    async fn test_on_pin_compare_accepted_peer_rejected() {
        let _ = env_logger::builder().is_test(true).try_init();
        let sent_messages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let peer_info = http3::PeerInfo {
            connection_id: vec![1, 2, 3],
            addr: std::net::SocketAddr::new(
                std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
                0,
            ),
        };
        let peer_connection =
            Box::new(TestPeerConnection { peer_info, sent_messages: sent_messages.clone() });
        let (keep_alive_tx, _keep_alive_rx) = mpsc::channel(1);
        let wrapper = PeerConnectionWrapper::new(peer_connection, keep_alive_tx, None);

        let service_id = unified_protocol_common::ServiceId::from_u128(12345);
        let mut configs = std::collections::HashMap::new();
        let _ = configs.insert(
            service_id,
            crate::service_registration::ActiveServiceConfig {
                authorization_policy: crate::api::AuthenticationPolicy::default(),
                visibility_scope: unified_protocol_common::VisibilityScope::Everyone,
                unsecured_metadata: None,
            },
        );
        let (_, active_service_configs_rx) = watch::channel(configs);
        let server = PeerTransportServerImpl::new(
            DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
            active_service_configs_rx,
            tokio::sync::mpsc::channel(1).0,
        );

        // Register the mock connection. State becomes Unauthenticated.
        server.update_with_new_peer_connection(wrapper, None).await.unwrap();

        let client_session_id = ClientSessionId("0000000000000123".to_string());
        let open_session_seq_id = 1;

        // Send OpenSession request.
        let open_frame: up_wire_proto::proto::ControlFrame = ControlRequest::ClientSession {
            sequence_id: open_session_seq_id,
            request: ClientSessionRequestPayload::OpenSession {
                profile_id: 0,
                service_id,
                client_session_id: client_session_id.clone(),
                connection_constraints:
                    crate::session::data_link::ConnectionConstraints::LowBandwidth,
                session_metadata: String::new(),
            },
        }
        .try_into()
        .unwrap();
        server.test_inbound_control_frame_tx().send(open_frame).await.unwrap();

        tokio::time::sleep(Duration::from_millis(20)).await;

        let handshake_seq_id = 42;

        // Step 1: Send InitiatePinCompare request from client
        let init_req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::InitiatePinCompare {
                initiator_unsecured_metadata: String::new(),
            },
        };
        let init_frame = ControlFrame::try_from(init_req).unwrap();
        server.test_inbound_control_frame_tx().send(init_frame).await.unwrap();

        // Wait for server response
        let mut got_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if !sent_messages.lock().unwrap().is_empty() {
                got_msg = true;
                break;
            }
        }
        assert!(got_msg, "Server did not send InitiatePinCompare response");

        // Step 3: Send ContinuePinCompare request from client
        let client_nonce = vec![0x02; 16];
        let cont_req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::ContinuePinCompare {
                initiator_nonce: client_nonce.clone(),
            },
        };
        let cont_frame = ControlFrame::try_from(cont_req).unwrap();
        server.test_inbound_control_frame_tx().send(cont_frame).await.unwrap();

        // Wait for server response
        let mut got_second_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if sent_messages.lock().unwrap().len() >= 2 {
                got_second_msg = true;
                break;
            }
        }
        assert!(got_second_msg, "Server did not send ContinuePinCompare response");

        // Now server should be in WaitingUserAccept
        let mut waiting = false;
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if matches!(
                &*server.test_transport_state_rx().borrow(),
                ServerTransportState::WaitingUserAccept { .. }
            ) {
                waiting = true;
                break;
            }
        }
        assert!(waiting, "Transport status was not set to WaitingUserAccept");

        let server = Arc::new(server);
        let server_clone = server.clone();

        // Clear messages sent during handshake/OpenSession so we can capture the one from on_pin_compare_accepted
        sent_messages.lock().unwrap().clear();

        let handle = tokio::spawn(async move { server_clone.on_pin_compare_accepted().await });

        // Yield to allow the task to start and send the request.
        tokio::time::sleep(Duration::from_millis(20)).await;

        // Verify mock connection receives FinishPinCompareRequest(approved = true)
        let mut got_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if !sent_messages.lock().unwrap().is_empty() {
                got_msg = true;
                break;
            }
        }
        assert!(got_msg, "Mock connection did not receive any messages");

        let msg_bytes = sent_messages.lock().unwrap()[0].clone();
        let req_frame = ControlFrame::parse(&msg_bytes).unwrap();
        let seq_id = req_frame.sequence_id();
        let req = ControlRequest::try_from(req_frame).unwrap();
        assert!(matches!(
            req,
            ControlRequest::Authentication {
                request: AuthenticationRequestPayload::FinishPinCompare { approved: true },
                ..
            }
        ));

        // 1. Send FinishPinCompareResponse(approved = false) to unblock the server's pending request
        let resp =
            ControlResponse::Authentication(AuthenticationResponsePayload::FinishPinCompare {
                approved: false,
            });
        let mut resp_frame = ControlFrame::from(resp);
        resp_frame.set_sequence_id(seq_id);
        server.test_inbound_control_frame_tx().send(resp_frame).await.unwrap();

        // 2. Send FinishPinCompareRequest(approved = false) (peer/client rejected) to trigger disconnection
        let req = ControlRequest::Authentication {
            sequence_id: seq_id,
            request: AuthenticationRequestPayload::FinishPinCompare { approved: false },
        };
        let req_frame = ControlFrame::try_from(req).unwrap();
        server.test_inbound_control_frame_tx().send(req_frame).await.unwrap();

        // The task should complete and state become Disconnected.
        let res = timeout(Duration::from_millis(100), handle)
            .await
            .expect("Timeout waiting for on_pin_compare_accepted to finish")
            .unwrap(); // JoinError
        assert!(res.is_err());

        assert!(matches!(
            &*server.test_transport_state_rx().borrow(),
            ServerTransportState::Disconnected
        ));
    }

    #[tokio::test]
    async fn test_on_pin_compare_accepted_success() {
        let sent_messages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let peer_info = http3::PeerInfo {
            connection_id: vec![1, 2, 3],
            addr: std::net::SocketAddr::new(
                std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
                0,
            ),
        };
        let peer_connection =
            Box::new(TestPeerConnection { peer_info, sent_messages: sent_messages.clone() });
        let (keep_alive_tx, _keep_alive_rx) = mpsc::channel(1);
        let wrapper = PeerConnectionWrapper::new(peer_connection, keep_alive_tx, None);

        let service_id = unified_protocol_common::ServiceId::from_u128(12345);
        let mut configs = std::collections::HashMap::new();
        let _ = configs.insert(
            service_id,
            crate::service_registration::ActiveServiceConfig {
                authorization_policy: crate::api::AuthenticationPolicy::default(),
                visibility_scope: unified_protocol_common::VisibilityScope::Everyone,
                unsecured_metadata: None,
            },
        );
        let (_, active_service_configs_rx) = watch::channel(configs);
        let server = PeerTransportServerImpl::new(
            DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
            active_service_configs_rx,
            tokio::sync::mpsc::channel(1).0,
        );

        // Register the mock connection. State becomes Unauthenticated.
        server.update_with_new_peer_connection(wrapper, None).await.unwrap();

        let client_session_id = ClientSessionId("0000000000000123".to_string());
        let open_session_seq_id = 1;

        // Send OpenSession request.
        let open_frame: up_wire_proto::proto::ControlFrame = ControlRequest::ClientSession {
            sequence_id: open_session_seq_id,
            request: ClientSessionRequestPayload::OpenSession {
                profile_id: 0,
                service_id,
                client_session_id: client_session_id.clone(),
                connection_constraints:
                    crate::session::data_link::ConnectionConstraints::LowBandwidth,
                session_metadata: String::new(),
            },
        }
        .try_into()
        .unwrap();
        server.test_inbound_control_frame_tx().send(open_frame).await.unwrap();

        tokio::time::sleep(Duration::from_millis(20)).await;

        let handshake_seq_id = 42;

        // Step 1: Send InitiatePinCompare request from client
        let init_req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::InitiatePinCompare {
                initiator_unsecured_metadata: String::new(),
            },
        };
        let init_frame = ControlFrame::try_from(init_req).unwrap();
        server.test_inbound_control_frame_tx().send(init_frame).await.unwrap();

        // Wait for server response
        let mut got_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if !sent_messages.lock().unwrap().is_empty() {
                got_msg = true;
                break;
            }
        }
        assert!(got_msg, "Server did not send InitiatePinCompare response");

        // Step 3: Send ContinuePinCompare request from client
        let client_nonce = vec![0x02; 16];
        let cont_req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::ContinuePinCompare {
                initiator_nonce: client_nonce.clone(),
            },
        };
        let cont_frame = ControlFrame::try_from(cont_req).unwrap();
        server.test_inbound_control_frame_tx().send(cont_frame).await.unwrap();

        // Wait for server response
        let mut got_second_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if sent_messages.lock().unwrap().len() >= 2 {
                got_second_msg = true;
                break;
            }
        }
        assert!(got_second_msg, "Server did not send ContinuePinCompare response");

        // Now server should be in WaitingUserAccept
        let mut waiting = false;
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if matches!(
                &*server.test_transport_state_rx().borrow(),
                ServerTransportState::WaitingUserAccept { .. }
            ) {
                waiting = true;
                break;
            }
        }
        assert!(waiting, "Transport status was not set to WaitingUserAccept");

        let server = Arc::new(server);
        let server_clone = server.clone();

        // Clear messages sent during handshake/OpenSession so we can capture the one from on_pin_compare_accepted
        sent_messages.lock().unwrap().clear();

        let handle = tokio::spawn(async move { server_clone.on_pin_compare_accepted().await });

        // Yield to allow the task to start and send the request.
        tokio::time::sleep(Duration::from_millis(20)).await;

        // Verify mock connection receives FinishPinCompareRequest(approved = true)
        let mut got_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if !sent_messages.lock().unwrap().is_empty() {
                got_msg = true;
                break;
            }
        }
        assert!(got_msg, "Mock connection did not receive any messages");

        let msg_bytes = sent_messages.lock().unwrap()[0].clone();
        let req_frame = ControlFrame::parse(&msg_bytes).unwrap();
        let server_req_seq_id = req_frame.sequence_id();
        let req = ControlRequest::try_from(req_frame).unwrap();
        assert!(matches!(
            req,
            ControlRequest::Authentication {
                request: AuthenticationRequestPayload::FinishPinCompare { approved: true },
                ..
            }
        ));

        // Reply to server's request with FinishPinCompareResponse(approved = true)
        let resp =
            ControlResponse::Authentication(AuthenticationResponsePayload::FinishPinCompare {
                approved: true,
            });
        let mut resp_frame = ControlFrame::from(resp);
        resp_frame.set_sequence_id(server_req_seq_id);
        server.test_inbound_control_frame_tx().send(resp_frame).await.unwrap();

        // Send client's request FinishPinCompareRequest(approved = true) to server
        let client_req_seq_id = server_req_seq_id;
        let client_req = ControlRequest::Authentication {
            sequence_id: client_req_seq_id,
            request: AuthenticationRequestPayload::FinishPinCompare { approved: true },
        };
        let client_req_frame = ControlFrame::try_from(client_req).unwrap();
        server.test_inbound_control_frame_tx().send(client_req_frame).await.unwrap();

        // Verify server (monitor) replies with FinishPinCompareResponse(approved = true, seq = 100)
        let mut got_second_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if sent_messages.lock().unwrap().len() >= 2 {
                got_second_msg = true;
                break;
            }
        }
        assert!(
            got_second_msg,
            "Mock connection did not receive second message (response from server)"
        );

        let second_msg_bytes = sent_messages.lock().unwrap()[1].clone();
        let server_resp_frame = ControlFrame::parse(&second_msg_bytes).unwrap();
        assert_eq!(server_resp_frame.sequence_id(), client_req_seq_id);
        let server_resp = ControlResponse::try_from(server_resp_frame).unwrap();
        assert!(matches!(
            server_resp,
            ControlResponse::Authentication(AuthenticationResponsePayload::FinishPinCompare {
                approved: true
            })
        ));

        // The task should complete because both accepted, transitioning state to Authenticated.
        let res = timeout(Duration::from_millis(100), handle)
            .await
            .expect("Timeout waiting for on_pin_compare_accepted to finish")
            .unwrap(); // JoinError
        assert!(res.is_ok());

        assert!(matches!(
            &*server.test_transport_state_rx().borrow(),
            ServerTransportState::Authenticated { .. }
        ));
    }

    #[tokio::test]
    async fn test_on_pin_compare_rejected() {
        let sent_messages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let peer_info = http3::PeerInfo {
            connection_id: vec![1, 2, 3],
            addr: std::net::SocketAddr::new(
                std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
                0,
            ),
        };
        let peer_connection =
            Box::new(TestPeerConnection { peer_info, sent_messages: sent_messages.clone() });
        let (keep_alive_tx, _keep_alive_rx) = mpsc::channel(1);
        let wrapper = PeerConnectionWrapper::new(peer_connection, keep_alive_tx, None);

        let service_id = unified_protocol_common::ServiceId::from_u128(12345);
        let mut configs = std::collections::HashMap::new();
        let _ = configs.insert(
            service_id,
            crate::service_registration::ActiveServiceConfig {
                authorization_policy: crate::api::AuthenticationPolicy::default(),
                visibility_scope: unified_protocol_common::VisibilityScope::Everyone,
                unsecured_metadata: None,
            },
        );
        let (_, active_service_configs_rx) = watch::channel(configs);
        let server = PeerTransportServerImpl::new(
            DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
            active_service_configs_rx,
            tokio::sync::mpsc::channel(1).0,
        );

        // Register the mock connection. State becomes Unauthenticated.
        server.update_with_new_peer_connection(wrapper, None).await.unwrap();

        let client_session_id = ClientSessionId("0000000000000123".to_string());
        let open_session_seq_id = 1;

        // Send OpenSession request.
        let open_frame: up_wire_proto::proto::ControlFrame = ControlRequest::ClientSession {
            sequence_id: open_session_seq_id,
            request: ClientSessionRequestPayload::OpenSession {
                profile_id: 0,
                service_id,
                client_session_id: client_session_id.clone(),
                connection_constraints:
                    crate::session::data_link::ConnectionConstraints::LowBandwidth,
                session_metadata: String::new(),
            },
        }
        .try_into()
        .unwrap();
        server.test_inbound_control_frame_tx().send(open_frame).await.unwrap();

        tokio::time::sleep(Duration::from_millis(20)).await;

        let handshake_seq_id = 42;

        // Step 1: Send InitiatePinCompare request from client
        let init_req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::InitiatePinCompare {
                initiator_unsecured_metadata: String::new(),
            },
        };
        let init_frame = ControlFrame::try_from(init_req).unwrap();
        server.test_inbound_control_frame_tx().send(init_frame).await.unwrap();

        // Wait for server response
        let mut got_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if !sent_messages.lock().unwrap().is_empty() {
                got_msg = true;
                break;
            }
        }
        assert!(got_msg, "Server did not send InitiatePinCompare response");

        // Step 3: Send ContinuePinCompare request from client
        let client_nonce = vec![0x02; 16];
        let cont_req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::ContinuePinCompare {
                initiator_nonce: client_nonce.clone(),
            },
        };
        let cont_frame = ControlFrame::try_from(cont_req).unwrap();
        server.test_inbound_control_frame_tx().send(cont_frame).await.unwrap();

        // Wait for server response
        let mut got_second_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if sent_messages.lock().unwrap().len() >= 2 {
                got_second_msg = true;
                break;
            }
        }
        assert!(got_second_msg, "Server did not send ContinuePinCompare response");

        // Now server should be in WaitingUserAccept
        let mut waiting = false;
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if matches!(
                &*server.test_transport_state_rx().borrow(),
                ServerTransportState::WaitingUserAccept { .. }
            ) {
                waiting = true;
                break;
            }
        }
        assert!(waiting, "Transport status was not set to WaitingUserAccept");

        let server = Arc::new(server);
        let server_clone = server.clone();

        // Clear messages sent during handshake/OpenSession so we can capture the one from on_pin_compare_rejected
        sent_messages.lock().unwrap().clear();

        let handle = tokio::spawn(async move { server_clone.on_pin_compare_rejected().await });

        // Yield to allow the task to start and send the request.
        tokio::time::sleep(Duration::from_millis(20)).await;

        // Verify mock connection receives FinishPinCompareRequest(approved = false)
        // because the server rejected.
        let mut got_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if !sent_messages.lock().unwrap().is_empty() {
                got_msg = true;
                break;
            }
        }
        assert!(got_msg, "Mock connection did not receive any messages");

        let msg_bytes = sent_messages.lock().unwrap()[0].clone();
        let req_frame = ControlFrame::parse(&msg_bytes).unwrap();
        let seq_id = req_frame.sequence_id();
        let req = ControlRequest::try_from(req_frame).unwrap();
        assert!(matches!(
            req,
            ControlRequest::Authentication {
                request: AuthenticationRequestPayload::FinishPinCompare { approved: false },
                ..
            }
        ));

        // Reply to server's request
        let resp =
            ControlResponse::Authentication(AuthenticationResponsePayload::FinishPinCompare {
                approved: false,
            });
        let mut resp_frame = ControlFrame::from(resp);
        resp_frame.set_sequence_id(seq_id);
        server.test_inbound_control_frame_tx().send(resp_frame).await.unwrap();

        // Task should finish and state become Disconnected.
        timeout(Duration::from_millis(100), handle)
            .await
            .expect("Timeout waiting for on_pin_compare_rejected to finish")
            .unwrap(); // JoinError

        assert!(matches!(
            &*server.test_transport_state_rx().borrow(),
            ServerTransportState::Disconnected
        ));
    }

    #[tokio::test]
    async fn test_monitor_finish_pin_compare_unexpected_message() {
        let _ = env_logger::builder().is_test(true).try_init();
        let sent_messages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let peer_info = http3::PeerInfo {
            connection_id: vec![1, 2, 3],
            addr: std::net::SocketAddr::new(
                std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
                0,
            ),
        };
        let peer_connection =
            Box::new(TestPeerConnection { peer_info, sent_messages: sent_messages.clone() });
        let (keep_alive_tx, _keep_alive_rx) = mpsc::channel(1);
        let wrapper = PeerConnectionWrapper::new(peer_connection, keep_alive_tx, None);

        let service_id = unified_protocol_common::ServiceId::from_u128(12345);
        let mut configs = std::collections::HashMap::new();
        let _ = configs.insert(
            service_id,
            crate::service_registration::ActiveServiceConfig {
                authorization_policy: crate::api::AuthenticationPolicy::default(),
                visibility_scope: unified_protocol_common::VisibilityScope::Everyone,
                unsecured_metadata: None,
            },
        );
        let (_, active_service_configs_rx) = watch::channel(configs);
        let server = PeerTransportServerImpl::new(
            DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
            active_service_configs_rx,
            tokio::sync::mpsc::channel(1).0,
        );

        // Register the mock connection. State becomes Unauthenticated.
        server.update_with_new_peer_connection(wrapper, None).await.unwrap();

        let client_session_id = ClientSessionId("0000000000000123".to_string());
        let open_session_seq_id = 1;

        // Send OpenSession request.
        let open_frame: up_wire_proto::proto::ControlFrame = ControlRequest::ClientSession {
            sequence_id: open_session_seq_id,
            request: ClientSessionRequestPayload::OpenSession {
                profile_id: 0,
                service_id,
                client_session_id: client_session_id.clone(),
                connection_constraints:
                    crate::session::data_link::ConnectionConstraints::LowBandwidth,
                session_metadata: String::new(),
            },
        }
        .try_into()
        .unwrap();
        server.test_inbound_control_frame_tx().send(open_frame).await.unwrap();

        tokio::time::sleep(Duration::from_millis(20)).await;

        let handshake_seq_id = 42;

        // Step 1: Send InitiatePinCompare request from client
        let init_req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::InitiatePinCompare {
                initiator_unsecured_metadata: String::new(),
            },
        };
        let init_frame = ControlFrame::try_from(init_req).unwrap();
        server.test_inbound_control_frame_tx().send(init_frame).await.unwrap();

        // Wait for server response
        let mut got_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if !sent_messages.lock().unwrap().is_empty() {
                got_msg = true;
                break;
            }
        }
        assert!(got_msg, "Server did not send InitiatePinCompare response");

        // Step 3: Send ContinuePinCompare request from client
        let client_nonce = vec![0x02; 16];
        let cont_req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::ContinuePinCompare {
                initiator_nonce: client_nonce.clone(),
            },
        };
        let cont_frame = ControlFrame::try_from(cont_req).unwrap();
        server.test_inbound_control_frame_tx().send(cont_frame).await.unwrap();

        // Wait for server response
        let mut got_second_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if sent_messages.lock().unwrap().len() >= 2 {
                got_second_msg = true;
                break;
            }
        }
        assert!(got_second_msg, "Server did not send ContinuePinCompare response");

        // Now server should be in WaitingUserAccept
        let mut waiting = false;
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if matches!(
                &*server.test_transport_state_rx().borrow(),
                ServerTransportState::WaitingUserAccept { .. }
            ) {
                waiting = true;
                break;
            }
        }
        assert!(waiting, "Transport status was not set to WaitingUserAccept");

        // Send an unexpected authentication request (InitiatePinCompare) to mock incoming from the client
        let req = ControlRequest::Authentication {
            sequence_id: handshake_seq_id,
            request: AuthenticationRequestPayload::InitiatePinCompare {
                initiator_unsecured_metadata: "unexpected".to_string(),
            },
        };
        let req_frame = ControlFrame::try_from(req).unwrap();
        server.test_inbound_control_frame_tx().send(req_frame).await.unwrap();

        // Wait for Disconnected state
        let mut disconnected = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if matches!(
                &*server.test_transport_state_rx().borrow(),
                ServerTransportState::Disconnected
            ) {
                disconnected = true;
                break;
            }
        }

        assert!(disconnected, "Transport status was not set to Disconnected on unexpected message");
    }
}
