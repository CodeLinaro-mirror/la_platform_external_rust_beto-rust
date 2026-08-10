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

#[cfg(test)]
mod tests {
    use crate::discovery::DeviceUniqueId;
    use crate::medium::MockPhysicalSocket;
    use crate::session::data_link::{ClientSocket, ConnectionPath};
    use crate::session::transport::client_transport::{
        PeerTransportClientImpl, TransportClientWrapper,
    };
    use crate::session::transport::control::requests::{
        AuthenticationRequestPayload, ControlRequest,
    };
    use crate::session::transport::control::responses::{
        AuthenticationResponsePayload, ControlResponse,
    };
    use crate::session::transport::state::TransportState;
    use crate::session::transport::ClientPeerTransport;
    use crate::session::transport::ClientTransportState;
    use async_trait::async_trait;
    use crypto_provider_default::CryptoProviderImpl;
    use http3::{HttpRequest, HttpResponse};
    use protobuf::Parse;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time::timeout;
    use up_wire_proto::proto::ControlFrame;

    fn create_test_client() -> PeerTransportClientImpl {
        let identity_manager_impl = Arc::new(
            identity_manager::get_identity_manager_for_test::<CryptoProviderImpl>().unwrap(),
        );
        let authenticator: Arc<dyn identity_manager::api::Authentication> = identity_manager_impl;
        let (cleanup_tx, _) = tokio::sync::mpsc::channel(1);
        PeerTransportClientImpl::new(
            DeviceUniqueId::Stable(identity_manager::types::StableDeviceId([0u8; 16])),
            vec![1, 2, 3],
            cleanup_tx,
            authenticator,
        )
    }

    struct TestHttp3Client {
        sent_messages: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    }

    #[async_trait]
    impl http3::v2::Http3Client for TestHttp3Client {
        async fn send_control_message(&self, message: &[u8]) -> Result<(), http3::Http3Error> {
            self.sent_messages.lock().unwrap().push(message.to_vec());
            Ok(())
        }
        async fn close(&self, _reason: Option<&[u8]>) -> Result<(), http3::Http3Error> {
            Ok(())
        }
        async fn connect(&self) -> Result<http3::AuthStatus, http3::Http3Error> {
            Ok(http3::AuthStatus::MutualRpkAuthenticated)
        }
        async fn send_request(
            &self,
            _request: HttpRequest,
        ) -> Result<HttpResponse, http3::Http3Error> {
            // Updated
            unimplemented!()
        }
        async fn next_event(&self) -> Option<http3::v2::Http3ClientEvent> {
            futures::future::pending().await
        }
        async fn export_tls_keying_material(
            &self,
            length: usize,
            _label: &str,
        ) -> Result<Vec<u8>, http3::Http3Error> {
            Ok(vec![0x01; length])
        }
        async fn migrate_path(
            &self,
            _new_packet_sender: Box<dyn http3::PacketSender>,
            _new_packet_receiver: Box<dyn http3::PacketReceiver>,
            _new_local_addr: std::net::SocketAddr,
            _new_peer_addr: std::net::SocketAddr,
        ) -> Result<(), http3::Http3Error> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn test_monitor_finish_pin_compare_approved() {
        let _ = env_logger::builder().is_test(true).try_init();

        let client = create_test_client();

        let _initiator = client.test_spawn_auth_updater(100);

        // Transition to WaitingUserAccept (spawns monitor)
        client.test_update_pin_code_status(None, "123456".to_string(), 100).await;

        // Simulate local user accepting the PIN
        client.test_accept_pin_compare();

        // Simulate peer sending FinishPinCompare(approved: true)
        let seq_id = 100;
        let req = ControlRequest::Authentication {
            sequence_id: seq_id,
            request: AuthenticationRequestPayload::FinishPinCompare { approved: true },
        };
        let frame = ControlFrame::try_from(req).unwrap();
        client.test_inbound_control_frame_tx().send(frame).await.unwrap();

        // The monitor should process it and transition the state to Authenticated.
        // We poll the state watch channel until it becomes Authenticated.
        let mut state_rx = client.test_transport_state_rx();
        let success = timeout(Duration::from_millis(1000), async {
            loop {
                if matches!(*state_rx.borrow(), TransportState::Authenticated { .. }) {
                    return;
                }
                log::info!("transport_state = {:?}", *state_rx.borrow());
                state_rx.changed().await.unwrap();
            }
        })
        .await;

        assert!(success.is_ok(), "Timed out waiting for state to become Authenticated");

        // Verify the final state details
        let final_state = state_rx.borrow().clone();
        assert!(matches!(
            final_state,
            TransportState::Authenticated {
                connection: None,
                security_context: crate::session::transport::auth::SecurityContext {
                    pin_code_compared: true,
                    ..
                },
                supplementary_pairing: None,
            }
        ));
    }

    #[tokio::test]
    async fn test_monitor_finish_pin_compare_rejected() {
        let _ = env_logger::builder().is_test(true).try_init();

        let client = create_test_client();

        let _initiator = client.test_spawn_auth_updater(101);

        // Transition to WaitingUserAccept (spawns monitor)
        client.test_update_pin_code_status(None, "123456".to_string(), 101).await;

        // Simulate peer sending FinishPinCompare(approved: false)
        let seq_id = 101;
        let req = ControlRequest::Authentication {
            sequence_id: seq_id,
            request: AuthenticationRequestPayload::FinishPinCompare { approved: false },
        };
        let frame = ControlFrame::try_from(req).unwrap();
        client.test_inbound_control_frame_tx().send(frame).await.unwrap();

        // The monitor should process it and transition the state to Disconnected.
        let mut state_rx = client.test_transport_state_rx();
        let success = timeout(Duration::from_millis(100), async {
            loop {
                if matches!(*state_rx.borrow(), TransportState::Disconnected) {
                    return;
                }
                state_rx.changed().await.unwrap();
            }
        })
        .await;

        assert!(success.is_ok(), "Timed out waiting for state to become Disconnected");
    }

    #[tokio::test]
    async fn test_on_pin_compare_accepted_success() {
        let _ = env_logger::builder().is_test(true).try_init();

        let client = create_test_client();

        // Setup mock connection
        let mock_socket = Arc::new(MockPhysicalSocket::new());
        let client_socket = ClientSocket::Custom(mock_socket);
        let (connection_path, _activity_rx) = ConnectionPath::new(1, client_socket);
        let sent_messages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mock_http_client = Box::new(TestHttp3Client { sent_messages: sent_messages.clone() });
        let wrapper = TransportClientWrapper::new(connection_path, mock_http_client);
        let active_client = Some(Arc::new(wrapper));

        let _initiator = client.test_spawn_auth_updater(100);

        // Transition to WaitingUserAccept (spawns monitor)
        client.test_update_pin_code_status(active_client, "123456".to_string(), 100).await;

        let client = Arc::new(client);
        let client_clone = client.clone();
        let handle = tokio::spawn(async move { client_clone.on_pin_compare_accepted().await });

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
        let client_req_seq_id = req_frame.sequence_id();
        let req = ControlRequest::try_from(req_frame).unwrap();
        assert!(matches!(
            req,
            ControlRequest::Authentication {
                request: AuthenticationRequestPayload::FinishPinCompare { approved: true },
                ..
            }
        ));

        // Reply to client's request with FinishPinCompareResponse(approved = true)
        let resp =
            ControlResponse::Authentication(AuthenticationResponsePayload::FinishPinCompare {
                approved: true,
            });
        let mut resp_frame = ControlFrame::from(resp);
        resp_frame.set_sequence_id(client_req_seq_id);
        client.test_inbound_control_frame_tx().send(resp_frame).await.unwrap();

        // Send server's request FinishPinCompareRequest(approved = true, seq = 100) to client
        let server_req_seq_id = 100;
        let server_req = ControlRequest::Authentication {
            sequence_id: server_req_seq_id,
            request: AuthenticationRequestPayload::FinishPinCompare { approved: true },
        };
        let server_req_frame = ControlFrame::try_from(server_req).unwrap();
        client.test_inbound_control_frame_tx().send(server_req_frame).await.unwrap();

        // Verify client (monitor) replies with FinishPinCompareResponse(approved = true, seq = 100)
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
            "Mock connection did not receive second message (response from client)"
        );

        let second_msg_bytes = sent_messages.lock().unwrap()[1].clone();
        let client_resp_frame = ControlFrame::parse(&second_msg_bytes).unwrap();
        assert_eq!(client_resp_frame.sequence_id(), server_req_seq_id);
        let client_resp = ControlResponse::try_from(client_resp_frame).unwrap();
        assert!(matches!(
            client_resp,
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
            &*client.test_transport_state_rx().borrow(),
            TransportState::Authenticated { .. }
        ));
    }

    #[tokio::test]
    async fn test_on_pin_compare_accepted_peer_rejected() {
        let _ = env_logger::builder().is_test(true).try_init();

        let client = create_test_client();

        // Setup mock connection
        let mock_socket = Arc::new(MockPhysicalSocket::new());
        let client_socket = ClientSocket::Custom(mock_socket);
        let (connection_path, _activity_rx) = ConnectionPath::new(1, client_socket);
        let sent_messages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mock_http_client = Box::new(TestHttp3Client { sent_messages: sent_messages.clone() });
        let wrapper = TransportClientWrapper::new(connection_path, mock_http_client);
        let active_client = Some(Arc::new(wrapper));

        let _initiator = client.test_spawn_auth_updater(100);

        // Transition to WaitingUserAccept (spawns monitor)
        client.test_update_pin_code_status(active_client, "123456".to_string(), 100).await;

        let client = Arc::new(client);
        let client_clone = client.clone();
        let handle = tokio::spawn(async move { client_clone.on_pin_compare_accepted().await });

        // Yield to allow the task to start and send the request.
        tokio::time::sleep(Duration::from_millis(200)).await;

        // Verify mock connection receives FinishPinCompareRequest(approved = true)
        let mut got_msg = false;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(100)).await;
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

        // 1. Send FinishPinCompareResponse(approved = false) to unblock the client's pending request
        let resp =
            ControlResponse::Authentication(AuthenticationResponsePayload::FinishPinCompare {
                approved: false,
            });
        let mut resp_frame = ControlFrame::from(resp);
        resp_frame.set_sequence_id(seq_id);
        client.test_inbound_control_frame_tx().send(resp_frame).await.unwrap();

        // 2. Send FinishPinCompareRequest(approved = false) (peer/server rejected) to trigger disconnection
        let req = ControlRequest::Authentication {
            sequence_id: seq_id,
            request: AuthenticationRequestPayload::FinishPinCompare { approved: false },
        };
        let req_frame = ControlFrame::try_from(req).unwrap();
        client.test_inbound_control_frame_tx().send(req_frame).await.unwrap();

        // The task should complete and state become Disconnected.
        let res = timeout(Duration::from_millis(100), handle)
            .await
            .expect("Timeout waiting for on_pin_compare_accepted to finish")
            .unwrap(); // JoinError
        assert!(res.is_err());

        assert!(matches!(
            &*client.test_transport_state_rx().borrow(),
            TransportState::Disconnected
        ));
    }

    #[tokio::test]
    async fn test_on_pin_compare_rejected() {
        let _ = env_logger::builder().is_test(true).try_init();

        let client = create_test_client();

        // Setup mock connection
        let mock_socket = Arc::new(MockPhysicalSocket::new());
        let client_socket = ClientSocket::Custom(mock_socket);
        let (connection_path, _activity_rx) = ConnectionPath::new(1, client_socket);
        let sent_messages = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mock_http_client = Box::new(TestHttp3Client { sent_messages: sent_messages.clone() });
        let wrapper = TransportClientWrapper::new(connection_path, mock_http_client);
        let active_client = Some(Arc::new(wrapper));

        // Transition to WaitingUserAccept
        client.test_update_pin_code_status(active_client, "123456".to_string(), 100).await;

        let client = Arc::new(client);
        let client_clone = client.clone();
        let handle = tokio::spawn(async move { client_clone.on_pin_compare_rejected().await });

        // Yield to allow the task to start and send the request.
        tokio::time::sleep(Duration::from_millis(20)).await;

        // Verify mock connection receives FinishPinCompareRequest(approved = false)
        // because the client rejected.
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

        // Reply to client's request
        let resp =
            ControlResponse::Authentication(AuthenticationResponsePayload::FinishPinCompare {
                approved: false,
            });
        let mut resp_frame = ControlFrame::from(resp);
        resp_frame.set_sequence_id(seq_id);
        client.test_inbound_control_frame_tx().send(resp_frame).await.unwrap();

        // Task should finish and state become Disconnected.
        timeout(Duration::from_millis(100), handle)
            .await
            .expect("Timeout waiting for on_pin_compare_rejected to finish")
            .unwrap(); // JoinError

        assert!(matches!(
            &*client.test_transport_state_rx().borrow(),
            TransportState::Disconnected
        ));
    }
}
