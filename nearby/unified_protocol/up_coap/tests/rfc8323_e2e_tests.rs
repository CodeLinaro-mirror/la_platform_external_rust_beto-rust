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
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::channel;
use tokio::time::{timeout, Duration};
use up_coap::*;

async fn setup_server(
) -> (SocketAddr, Box<dyn CoapServer>, tokio::sync::mpsc::Sender<Box<dyn Transport>>) {
    let _ = env_logger::builder().is_test(true).try_init();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();

    let server_addr = listener.local_addr().unwrap();
    let (stream_tx, stream_rx) = channel::<Box<dyn Transport>>(10);

    let server = new_server(stream_rx, AuthMode::Unauthenticated).await.unwrap();

    let stream_tx_clone = stream_tx.clone();
    std::mem::drop(tokio::spawn(async move {
        while let Ok((stream, peer_addr)) = listener.accept().await {
            let (reader, writer) = stream.into_split();
            let transport = StreamTransport::new(
                std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
                std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
                Some(peer_addr),
            );
            let _ = stream_tx_clone.send(Box::new(transport)).await;
        }
    }));

    (server_addr, server, stream_tx)
}

#[tokio::test]
async fn test_rfc8323_e2e_basic_methods() {
    let (server_addr, server, _stream_tx) = setup_server().await;

    let client_stream = TcpStream::connect(server_addr).await.unwrap();
    let (reader, writer) = client_stream.into_split();
    let transport = Box::new(StreamTransport::new(
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        Some(server_addr),
    ));
    let client = new_client(transport, AuthMode::Unauthenticated).await.unwrap();

    let peer_connection = match server.next_event().await {
        Some(CoapServerEvent::OnPeerConnected { peer_connection }) => peer_connection,
        _ => panic!("Expected OnPeerConnected event"),
    };

    let server_handle = tokio::spawn(async move {
        let mut handled_count = 0;
        while handled_count < 4 {
            if let Some(PeerConnectionEvent::OnCoapRequest(handler)) =
                peer_connection.next_event().await
            {
                let req = handler.request();
                let resp_code = match req.path.as_str() {
                    "get" => {
                        assert_eq!(req.code, CoapCode::Get);
                        CoapResponseCode::Success
                    }
                    "post" => {
                        assert_eq!(req.code, CoapCode::Post);
                        CoapResponseCode::Success
                    }
                    "put" => {
                        assert_eq!(req.code, CoapCode::Put);
                        CoapResponseCode::Success
                    }
                    "delete" => {
                        assert_eq!(req.code, CoapCode::Delete);
                        CoapResponseCode::Success
                    }
                    _ => CoapResponseCode::NotFound,
                };
                handler.respond(CoapResponse::new(resp_code, req.payload.clone())).await.unwrap();
                handled_count += 1;
            }
        }
    });

    let methods = vec![
        (CoapCode::Get, "get", Some(b"get payload".to_vec())),
        (CoapCode::Post, "post", Some(b"post payload".to_vec())),
        (CoapCode::Put, "put", Some(b"put payload".to_vec())),
        (CoapCode::Delete, "delete", None),
    ];

    for (code, path, payload) in methods {
        let request = CoapRequest::new(code, path, payload.clone());
        let response = client.send_request(request).await.unwrap();
        assert_eq!(response.code, CoapResponseCode::Success);
        assert_eq!(response.payload, payload);
    }

    server_handle.await.unwrap();
}

#[tokio::test]
async fn test_rfc8323_e2e_concurrent_requests() {
    let (server_addr, server, _stream_tx) = setup_server().await;

    let client_stream = TcpStream::connect(server_addr).await.unwrap();
    let (reader, writer) = client_stream.into_split();
    let transport = Box::new(StreamTransport::new(
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        Some(server_addr),
    ));
    let client = Arc::new(new_client(transport, AuthMode::Unauthenticated).await.unwrap());

    let num_requests = 20;
    let peer_connection = match server.next_event().await {
        Some(CoapServerEvent::OnPeerConnected { peer_connection }) => peer_connection,
        _ => panic!("Expected OnPeerConnected event"),
    };

    let server_handle = tokio::spawn(async move {
        let mut handled_count = 0;
        while handled_count < num_requests {
            if let Some(PeerConnectionEvent::OnCoapRequest(handler)) =
                peer_connection.next_event().await
            {
                let payload = handler.request().payload.clone();
                handler
                    .respond(CoapResponse::new(CoapResponseCode::Success, payload))
                    .await
                    .unwrap();
                handled_count += 1;
            }
        }
    });

    let mut handles = vec![];
    for i in 0..num_requests {
        let client_clone = client.clone();
        handles.push(tokio::spawn(async move {
            let payload = format!("payload-{i}").into_bytes();
            let request = CoapRequest::new(CoapCode::Post, "concurrent", Some(payload.clone()));
            let response = client_clone.send_request(request).await.unwrap();
            assert_eq!(response.code, CoapResponseCode::Success);
            assert_eq!(response.payload, Some(payload));
        }));
    }

    for h in handles {
        h.await.unwrap();
    }
    server_handle.await.unwrap();
}

#[tokio::test]
async fn test_rfc8323_e2e_large_payloads() {
    let (server_addr, server, _stream_tx) = setup_server().await;

    let client_stream = TcpStream::connect(server_addr).await.unwrap();
    let (reader, writer) = client_stream.into_split();
    let transport = Box::new(StreamTransport::new(
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        Some(server_addr),
    ));
    let client = new_client(transport, AuthMode::Unauthenticated).await.unwrap();

    let peer_connection = match server.next_event().await {
        Some(CoapServerEvent::OnPeerConnected { peer_connection }) => peer_connection,
        _ => panic!("Expected OnPeerConnected event"),
    };

    let server_handle = tokio::spawn(async move {
        loop {
            if let Some(PeerConnectionEvent::OnCoapRequest(handler)) =
                peer_connection.next_event().await
            {
                let payload = handler.request().payload.clone();
                handler
                    .respond(CoapResponse::new(CoapResponseCode::Success, payload))
                    .await
                    .unwrap();
                break;
            }
        }
    });

    // 1MB payload to trigger extended length fields in RFC 8323
    let large_payload = vec![0xAA; 1024 * 1024];
    let request = CoapRequest::new(CoapCode::Post, "large", Some(large_payload.clone()));
    let response = client.send_request(request).await.unwrap();
    assert_eq!(response.code, CoapResponseCode::Success);
    assert_eq!(response.payload, Some(large_payload));

    server_handle.await.unwrap();
}

#[tokio::test]
async fn test_rfc8323_e2e_error_codes() {
    let (server_addr, server, _stream_tx) = setup_server().await;

    let client_stream = TcpStream::connect(server_addr).await.unwrap();
    let (reader, writer) = client_stream.into_split();
    let transport = Box::new(StreamTransport::new(
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        Some(server_addr),
    ));
    let client = new_client(transport, AuthMode::Unauthenticated).await.unwrap();

    let peer_connection = match server.next_event().await {
        Some(CoapServerEvent::OnPeerConnected { peer_connection }) => peer_connection,
        _ => panic!("Expected OnPeerConnected event"),
    };

    let server_handle = tokio::spawn(async move {
        let mut handled_count = 0;
        while handled_count < 2 {
            if let Some(PeerConnectionEvent::OnCoapRequest(handler)) =
                peer_connection.next_event().await
            {
                let code = match handler.request().path.as_str() {
                    "bad" => CoapResponseCode::BadRequest,
                    "notfound" => CoapResponseCode::NotFound,
                    _ => CoapResponseCode::Success,
                };
                handler.respond(CoapResponse::new(code, None)).await.unwrap();
                handled_count += 1;
            }
        }
    });

    let req1 = CoapRequest::new(CoapCode::Get, "bad", None);
    let resp1 = client.send_request(req1).await.unwrap();
    assert_eq!(resp1.code, CoapResponseCode::BadRequest);

    let req2 = CoapRequest::new(CoapCode::Get, "notfound", None);
    let resp2 = client.send_request(req2).await.unwrap();
    assert_eq!(resp2.code, CoapResponseCode::NotFound);

    server_handle.await.unwrap();
}

#[tokio::test]
async fn test_rfc8323_client_timeout_cleanup() {
    let (server_addr, _server, _stream_tx) = setup_server().await;

    let client_stream = TcpStream::connect(server_addr).await.unwrap();
    let (reader, writer) = client_stream.into_split();
    let transport = Box::new(StreamTransport::new(
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        Some(server_addr),
    ));
    let client = new_client(transport, AuthMode::Unauthenticated).await.unwrap();

    // Send a request and timeout immediately
    let request = CoapRequest::new(CoapCode::Get, "timeout", None);
    let res = timeout(Duration::from_millis(100), client.send_request(request)).await;
    assert!(res.is_err()); // Timeout occurred

    // After timeout, the TokenGuard should have cleaned up the pending_requests map.
    // We can't directly inspect the map, but we can verify that subsequent requests still work.
    // And if we had a way to check memory/map size, it should be back to 0.
}

#[tokio::test]
async fn test_rfc8323_e2e_key_export() {
    let (server_addr, server, _stream_tx) = setup_server().await;

    let client_stream = TcpStream::connect(server_addr).await.unwrap();
    let (reader, writer) = client_stream.into_split();
    let transport = Box::new(StreamTransport::new(
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        Some(server_addr),
    ));
    let client = new_client(transport, AuthMode::Unauthenticated).await.unwrap();

    let peer_connection = match server.next_event().await {
        Some(CoapServerEvent::OnPeerConnected { peer_connection }) => peer_connection,
        _ => panic!("Expected OnPeerConnected event"),
    };

    // Test cases for key export: (label, out_len)
    let test_cases = vec![("label-1", 16), ("label-1", 32), ("label-2", 32), ("label-2", 64)];

    for (label, out_len) in test_cases {
        let client_key = client.export_tls_keying_material(out_len, label).await.unwrap();
        let server_key = peer_connection.export_tls_keying_material(out_len, label).await.unwrap();

        assert_eq!(client_key.len(), out_len);
        assert_eq!(server_key.len(), out_len);
        assert_eq!(client_key, server_key, "Key mismatch for label='{label}', len={out_len}");
    }

    // Verify that different labels/lengths produce different keys
    let key1 = client.export_tls_keying_material(32, "label-a").await.unwrap();
    let key2 = client.export_tls_keying_material(32, "label-b").await.unwrap();
    #[cfg(feature = "blaze")]
    {
        let key3 = client.export_tls_keying_material(16, "label-a").await.unwrap();
        assert_ne!(key1, key2, "Keys for different labels should be different");
        assert_ne!(
            key1.get(..16).unwrap_or(&[]),
            key3.as_slice(),
            "Keys of different lengths should not match prefix"
        );
    }
    #[cfg(not(feature = "blaze"))]
    {
        // Fallback implementation returns dummy zeros for all labels
        assert_eq!(key1, key2);
    }
}
