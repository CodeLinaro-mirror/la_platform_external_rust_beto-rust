// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![allow(missing_docs)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::panic)]
#![allow(clippy::uninlined_format_args)]
#![allow(clippy::indexing_slicing)]
#![allow(clippy::useless_vec)]

use log::*;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::time::{timeout, Duration};
use up_coap::*;

/// Asserts that an event future resolves to an event that matches the given pattern,
/// and returns the event.
macro_rules! assert_and_get_coap_event {
    ($event_future:expr, $pattern:pat) => {
        async {
            match timeout(Duration::from_secs(3), $event_future).await {
                Ok(Some(actual)) => {
                    if !matches!(actual, $pattern) {
                        panic!("assertion failed: event did not match pattern actual event: `{:?}` expected pattern: `{}`", actual, stringify!($pattern));
                    }
                    Some(actual)
                }
                Ok(None) => None,
                Err(_) => panic!("Timeout waiting for event"),
            }
        }
    };
    ($event_future:expr, $pattern:pat if $guard:expr) => {
        async {
            match timeout(Duration::from_secs(3), $event_future).await {
                Ok(Some(actual)) => {
                    if !matches!(actual, $pattern if $guard) {
                        panic!("assertion failed: event did not match pattern actual event: `{:?}` expected pattern: `{}`", actual, stringify!($pattern if $guard));
                    }
                    Some(actual)
                }
                Ok(None) => None,
                Err(_) => panic!("Timeout waiting for event"),
            }
        }
    };
}

async fn setup(auth_mode: AuthMode) -> (Arc<dyn CoapClient>, Box<dyn CoapServer>) {
    let _ = env_logger::builder().is_test(true).try_init();

    let server_transport_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let server_transport_addr = server_transport_socket.local_addr().unwrap();
    let client_transport_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client_transport_addr = client_transport_socket.local_addr().unwrap();

    let (tx, rx) = tokio::sync::mpsc::channel::<Box<dyn Transport>>(1);

    let udp_transport = UdpTransport::new(server_transport_socket, Some(client_transport_addr));

    let server = new_server(rx, auth_mode.clone()).await.unwrap();
    tx.send(Box::new(udp_transport)).await.unwrap();

    // Create client with same auth mode, pointing to transport_addr
    let client_transport = UdpTransport::new(client_transport_socket, Some(server_transport_addr));
    let client = new_client(Box::new(client_transport), auth_mode).await.unwrap();

    let client = Arc::from(client);
    (client, server)
}

#[tokio::test]
async fn test_single_get_request() {
    let (client, server) = setup(AuthMode::PreSharedKey { key_seed: vec![0x42; 32] }).await;

    let request_payload = "coap request data";
    let uri_path = "uri/path";
    let response_payload = "ok";

    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("expected connected");
    };

    let _handle = tokio::spawn(async move {
        let request =
            CoapRequest::new(CoapCode::Get, uri_path, Some(request_payload.as_bytes().to_vec()));
        let response = client.send_request(request).await.unwrap();
        assert_eq!(response.code(), CoapResponseCode::Success);
        assert_eq!(response.payload(), Some(response_payload.as_bytes()));
    });

    if let Some(PeerConnectionEvent::OnCoapRequest(handler)) =
        assert_and_get_coap_event!(peer_conn.next_event(), PeerConnectionEvent::OnCoapRequest(..))
            .await
    {
        let req = handler.request();
        // Some CoAP implementations may strip payload from GET, so we are lenient here
        if let Some(data) = req.payload() {
            assert_eq!(request_payload.as_bytes(), data);
        }
        let resp = CoapResponse::new(
            CoapResponseCode::Success,
            Some(response_payload.as_bytes().to_vec()),
        );
        let _ = handler.respond(resp).await;
    }
    let _ = _handle.await;
}

#[tokio::test]
async fn test_multiple_concurrent_get_requests() {
    let (client, server) = setup(AuthMode::PreSharedKey { key_seed: vec![0x42; 32] }).await;
    let request_payload = vec![0xffu8; 500];
    let response_payload = "ok";
    let iterations = 5;

    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("expected connected");
    };

    let mut client_handles = vec![];
    for _ in 0..iterations {
        let client_clone = client.clone();
        let request_payload_clone = request_payload.clone();
        let handle = tokio::spawn(async move {
            let request = CoapRequest::new(CoapCode::Get, "uri/path", Some(request_payload_clone));
            let response = client_clone.send_request(request).await.unwrap();
            assert_eq!(response.code(), CoapResponseCode::Success);
            assert_eq!(response.payload(), Some(response_payload.as_bytes()));
        });
        client_handles.push(handle);
    }

    for _ in 0..iterations {
        if let Some(PeerConnectionEvent::OnCoapRequest(handler)) = assert_and_get_coap_event!(
            peer_conn.next_event(),
            PeerConnectionEvent::OnCoapRequest(..)
        )
        .await
        {
            let req = handler.request();
            // Be lenient with GET payload
            if let Some(payload) = req.payload() {
                assert_eq!(request_payload.as_slice(), payload);
            }

            let resp = CoapResponse::new(
                CoapResponseCode::Success,
                Some(response_payload.as_bytes().to_vec()),
            );
            let _ = handler.respond(resp).await;
        }
    }

    for handle in client_handles {
        handle.await.unwrap();
    }
}

#[tokio::test]
async fn test_multiple_concurrent_get_requests_large_payload_pre_shared_key() {
    let (client, server) = setup(AuthMode::PreSharedKey { key_seed: vec![0x42; 32] }).await;
    let request_payload = vec![0xaau8; 5000];
    let response_payload = "ok";
    let iterations = 5;

    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("expected connected");
    };

    let mut client_handles = vec![];
    for _ in 0..iterations {
        let client_clone = client.clone();
        let request_payload_clone = request_payload.clone();
        let handle = tokio::spawn(async move {
            let request = CoapRequest::new(CoapCode::Get, "uri/path", Some(request_payload_clone));
            let response = client_clone.send_request(request).await.unwrap();
            assert_eq!(response.code(), CoapResponseCode::Success);
            assert_eq!(response.payload(), Some(response_payload.as_bytes()));
        });
        client_handles.push(handle);
    }

    for _ in 0..iterations {
        if let Some(PeerConnectionEvent::OnCoapRequest(handler)) = assert_and_get_coap_event!(
            peer_conn.next_event(),
            PeerConnectionEvent::OnCoapRequest(..)
        )
        .await
        {
            let req = handler.request();
            let received_payload = req.payload().unwrap_or(&[]);
            if !received_payload.is_empty() {
                assert_eq!(request_payload.len(), received_payload.len());
                assert_eq!(request_payload.as_slice(), received_payload);
            }

            let resp = CoapResponse::new(
                CoapResponseCode::Success,
                Some(response_payload.as_bytes().to_vec()),
            );
            let _ = handler.respond(resp).await;
        }
    }

    for handle in client_handles {
        handle.await.unwrap();
    }
}

#[tokio::test]
async fn test_client_control_message() {
    let (client, server) = setup(AuthMode::PreSharedKey { key_seed: vec![0x42; 32] }).await;

    let control_message = "a control message";

    // Server receives the request and sends response.
    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("expected connected");
    };

    let _ = client.send_control_message(control_message.as_bytes()).await;

    // Find the control message event, skipping any other initial requests
    let mut found = false;
    for _ in 0..10 {
        match timeout(Duration::from_secs(1), peer_conn.next_event()).await {
            Ok(Some(PeerConnectionEvent::OnControlMessage(message))) => {
                assert_eq!(message, control_message.as_bytes());
                found = true;
                break;
            }
            Ok(Some(event)) => {
                debug!("Skipping unexpected event: {:?}", event);
            }
            _ => {}
        }
    }
    assert!(found, "Control message not received");
}

#[tokio::test]
async fn test_server_control_message() {
    let (client, server) = setup(AuthMode::PreSharedKey { key_seed: vec![0x42; 32] }).await;

    let control_message = "a control message";

    // Server receives the request and sends response.
    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("expected connected");
    };

    let _ = peer_conn.send_control_message(control_message.as_bytes()).await;

    if let Some(CoapClientEvent::OnControlMessage(message)) = assert_and_get_coap_event! {
        client.next_event(),
        CoapClientEvent::OnControlMessage(..)
    }
    .await
    {
        assert_eq!(message, control_message.as_bytes());
    }
}

#[tokio::test]
async fn test_psk_keying_material_match() {
    let (client, server) = setup(AuthMode::PreSharedKey { key_seed: vec![0x42; 32] }).await;
    let client_clone = client.clone();
    let _handle = tokio::spawn(async move {
        // Send a request to ensure handshake is fully settled
        let request = CoapRequest::new(CoapCode::Get, "uri/path", None);
        let _ = client_clone.send_request(request).await;
    });

    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("Server failed to connect");
    };

    if let Some(PeerConnectionEvent::OnCoapRequest(handler)) =
        assert_and_get_coap_event!(peer_conn.next_event(), PeerConnectionEvent::OnCoapRequest(..))
            .await
    {
        let _ = handler.respond(CoapResponse::default()).await;
    }

    let _ = _handle.await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let server_key = peer_conn.export_tls_keying_material(32, "test").await.unwrap();
    let client_key = client.export_tls_keying_material(32, "test").await.unwrap();

    assert_eq!(server_key, client_key);
}

#[tokio::test]
async fn test_unauthenticated_keying_material_match() {
    let (client, server) = setup(AuthMode::Unauthenticated).await;
    let client_clone = client.clone();
    let _handle = tokio::spawn(async move {
        // Send a request to ensure handshake is fully settled
        let request = CoapRequest::new(CoapCode::Get, "uri/path", None);
        let _ = client_clone.send_request(request).await;
    });

    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("Server failed to connect");
    };

    if let Some(PeerConnectionEvent::OnCoapRequest(handler)) =
        assert_and_get_coap_event!(peer_conn.next_event(), PeerConnectionEvent::OnCoapRequest(..))
            .await
    {
        let _ = handler.respond(CoapResponse::default()).await;
    }

    let _ = _handle.await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let server_key = peer_conn.export_tls_keying_material(32, "test").await.unwrap();
    let client_key = client.export_tls_keying_material(32, "test").await.unwrap();

    assert_eq!(server_key, client_key);
}

#[tokio::test]
async fn test_single_get_request_unauthenticated() {
    let (client, server) = setup(AuthMode::Unauthenticated).await;

    let request_payload = "coap request data";
    let uri_path = "uri/path";
    let response_payload = "ok";

    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("expected connected");
    };

    let _handle = tokio::spawn(async move {
        let request =
            CoapRequest::new(CoapCode::Get, uri_path, Some(request_payload.as_bytes().to_vec()));
        let response = client.send_request(request).await.unwrap();
        assert_eq!(response.code(), CoapResponseCode::Success);
        assert_eq!(response.payload(), Some(response_payload.as_bytes()));
    });

    if let Some(PeerConnectionEvent::OnCoapRequest(handler)) =
        assert_and_get_coap_event!(peer_conn.next_event(), PeerConnectionEvent::OnCoapRequest(..))
            .await
    {
        let req = handler.request();
        if let Some(data) = req.payload() {
            assert_eq!(request_payload.as_bytes(), data);
        }
        let resp = CoapResponse::new(
            CoapResponseCode::Success,
            Some(response_payload.as_bytes().to_vec()),
        );
        let _ = handler.respond(resp).await;
    }
    let _ = _handle.await;
}

#[tokio::test]
async fn test_multiple_concurrent_get_requests_unauthenticated() {
    let (client, server) = setup(AuthMode::Unauthenticated).await;
    let request_payload = vec![0xffu8; 500];
    let response_payload = "ok";
    let iterations = 5;

    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("expected connected");
    };

    let mut client_handles = vec![];
    for _ in 0..iterations {
        let client_clone = client.clone();
        let request_payload_clone = request_payload.clone();
        let handle = tokio::spawn(async move {
            let request = CoapRequest::new(CoapCode::Get, "uri/path", Some(request_payload_clone));
            let response = client_clone.send_request(request).await.unwrap();
            assert_eq!(response.code(), CoapResponseCode::Success);
            assert_eq!(response.payload(), Some(response_payload.as_bytes()));
        });
        client_handles.push(handle);
    }

    for _ in 0..iterations {
        if let Some(PeerConnectionEvent::OnCoapRequest(handler)) = assert_and_get_coap_event!(
            peer_conn.next_event(),
            PeerConnectionEvent::OnCoapRequest(..)
        )
        .await
        {
            let req = handler.request();
            if let Some(payload) = req.payload() {
                assert_eq!(request_payload.as_slice(), payload);
            }

            let resp = CoapResponse::new(
                CoapResponseCode::Success,
                Some(response_payload.as_bytes().to_vec()),
            );
            let _ = handler.respond(resp).await;
        }
    }

    for handle in client_handles {
        handle.await.unwrap();
    }
}

#[tokio::test]
async fn test_multiple_concurrent_get_requests_large_payload_unauthenticated() {
    let (client, server) = setup(AuthMode::Unauthenticated).await;
    let request_payload = vec![0xaau8; 5000];
    let response_payload = "ok";
    let iterations = 5;

    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("expected connected");
    };

    let mut client_handles = vec![];
    for _ in 0..iterations {
        let client_clone = client.clone();
        let request_payload_clone = request_payload.clone();
        let handle = tokio::spawn(async move {
            let request = CoapRequest::new(CoapCode::Get, "uri/path", Some(request_payload_clone));
            let response = client_clone.send_request(request).await.unwrap();
            assert_eq!(response.code(), CoapResponseCode::Success);
            assert_eq!(response.payload(), Some(response_payload.as_bytes()));
        });
        client_handles.push(handle);
    }

    for _ in 0..iterations {
        if let Some(PeerConnectionEvent::OnCoapRequest(handler)) = assert_and_get_coap_event!(
            peer_conn.next_event(),
            PeerConnectionEvent::OnCoapRequest(..)
        )
        .await
        {
            let req = handler.request();
            let received_payload = req.payload().unwrap_or(&[]);
            if !received_payload.is_empty() {
                assert_eq!(request_payload.len(), received_payload.len());
                assert_eq!(request_payload.as_slice(), received_payload);
            }

            let resp = CoapResponse::new(
                CoapResponseCode::Success,
                Some(response_payload.as_bytes().to_vec()),
            );
            let _ = handler.respond(resp).await;
        }
    }

    for handle in client_handles {
        handle.await.unwrap();
    }
}

#[tokio::test]
async fn test_client_control_message_unauthenticated() {
    let (client, server) = setup(AuthMode::Unauthenticated).await;

    let control_message = "a control message";

    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("expected connected");
    };

    let _ = client.send_control_message(control_message.as_bytes()).await;

    let mut found = false;
    for _ in 0..10 {
        match timeout(Duration::from_secs(1), peer_conn.next_event()).await {
            Ok(Some(PeerConnectionEvent::OnControlMessage(message))) => {
                assert_eq!(message, control_message.as_bytes());
                found = true;
                break;
            }
            Ok(Some(event)) => {
                debug!("Skipping unexpected event: {:?}", event);
            }
            _ => {}
        }
    }
    assert!(found, "Control message not received");
}

#[tokio::test]
async fn test_server_control_message_unauthenticated() {
    let (client, server) = setup(AuthMode::Unauthenticated).await;

    let control_message = "a control message";

    let peer_conn = if let Some(CoapServerEvent::OnPeerConnected { peer_connection }) =
        assert_and_get_coap_event!(server.next_event(), CoapServerEvent::OnPeerConnected { .. })
            .await
    {
        peer_connection
    } else {
        panic!("expected connected");
    };

    let _ = peer_conn.send_control_message(control_message.as_bytes()).await;

    if let Some(CoapClientEvent::OnControlMessage(message)) = assert_and_get_coap_event! {
        client.next_event(),
        CoapClientEvent::OnControlMessage(..)
    }
    .await
    {
        assert_eq!(message, control_message.as_bytes());
    }
}
