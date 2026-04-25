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

use std::net::SocketAddr;
use tokio::time::{timeout, Duration};
use up_coap::*;

/// Asserts that an event future resolves to an event that matches the given pattern,
/// and returns the event.
macro_rules! assert_and_get_coap_event {
    ($event_future:expr, $pattern:pat) => {
        async {
            match timeout(Duration::from_secs(1), $event_future).await {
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
            match timeout(Duration::from_secs(1), $event_future).await {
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

async fn setup(server_port: u16) -> (Box<dyn CoapClient>, Box<dyn CoapServer>) {
    let server_addr = format!("127.0.0.1:{server_port}").parse::<SocketAddr>().unwrap();
    let server = new_server(server_addr, None, AuthMode::Unauthenticated).await.unwrap();
    let client = new_udp_client(server_addr, AuthMode::Unauthenticated).await.unwrap();
    (client, server)
}

#[tokio::test]
async fn test_single_get_request() {
    let (client, server) = setup(5000).await;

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
        println!("request received.");
        let req = handler.request();
        match req.payload() {
            Some(data) => {
                assert_eq!(request_payload.as_bytes(), data);
            }
            None => {
                panic!("no payload received");
            }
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
    let (client, server) = setup(5003).await;
    let client = std::sync::Arc::new(client);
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
            assert_eq!(Some(request_payload.as_slice()), req.payload());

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
async fn test_multiple_concurrent_get_requests_large_payload() {
    let (client, server) = setup(5004).await;
    let client = std::sync::Arc::new(client);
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
            assert_eq!(request_payload.len(), received_payload.len());
            assert_eq!(request_payload.as_slice(), received_payload);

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
    let (client, server) = setup(5001).await;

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

    if let Some(PeerConnectionEvent::OnControlMessage(message)) = assert_and_get_coap_event! {
        peer_conn.next_event(),
        PeerConnectionEvent::OnControlMessage(..)
    }
    .await
    {
        assert_eq!(message, control_message.as_bytes());
    }
}

#[tokio::test]
async fn test_server_control_message() {
    let (client, server) = setup(5002).await;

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
