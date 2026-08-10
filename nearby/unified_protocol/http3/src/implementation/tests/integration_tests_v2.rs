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

#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]
#![allow(clippy::let_underscore_future)]
#![allow(unused_results)]
#![allow(clippy::panic)]

use super::test_utils::*;

use crate::implementation::client_v2::QuicheHttp3Client;
use crate::implementation::server_v2::QuicheHttp3Server;
use crate::v2::{
    new_client, new_client_with_socket, new_server, new_server_with_socket, Http3Client,
    Http3ClientEvent, Http3ServerEvent, PathEvent, PeerConnectionEvent,
};
use crate::{
    AuthError, AuthMode, AuthStatus, ClientAuthDelegate, ClientAuthOffers,
    ClientConnectionAuthSession, Content, Http3Error, HttpRequest, HttpResponse, Method,
    PacketSender, PskIdentity, PublicKeyIdentities, SubjectPublicKeyInfo,
};
use async_trait::async_trait;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::time::{timeout, Duration};

// TODO: Fix the test on macOS.
#[tokio::test]
#[ignore]
async fn test_handshake_with_socket_address() {
    init_logger();

    let server_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 9005);
    let io_context = unified_protocol_common::IOContext::default();
    let server = new_server(&io_context, server_addr, crate::AuthMode::Unauthenticated).unwrap();
    let client =
        new_client(&io_context, server_addr, None, crate::AuthMode::Unauthenticated).unwrap();

    let client = Arc::new(client);
    let client_clone = client.clone();
    tokio::spawn(async move {
        timeout(Duration::from_secs(1), client_clone.connect()).await.unwrap().unwrap();
    });

    let server_event = timeout(Duration::from_secs(1), server.next_event())
        .await
        .expect("Timeout waiting for server event")
        .expect("Expected server event");

    match server_event {
        Http3ServerEvent::OnPeerConnected { peer_connection: _, .. } => {}
        _ => panic!("Expected OnPeerConnected"),
    }
}

// TODO: Fix the test on macOS.
#[tokio::test]
#[ignore]
async fn test_handshake_with_udp_socket() {
    init_logger();

    let server_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let server_addr = server_socket.local_addr().unwrap();
    let server =
        new_server_with_socket(Arc::new(server_socket), crate::AuthMode::Unauthenticated).unwrap();

    let client_socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client_addr = client_socket.local_addr().unwrap();
    client_socket.connect(server_addr).await.unwrap();
    let client =
        new_client_with_socket(Arc::new(client_socket), crate::AuthMode::Unauthenticated).unwrap();

    let client = std::sync::Arc::new(client);
    let client_clone = client.clone();
    tokio::spawn(async move {
        timeout(Duration::from_secs(1), client_clone.connect()).await.unwrap().unwrap();
    });

    let server_event = timeout(Duration::from_secs(1), server.next_event())
        .await
        .expect("Timeout waiting for server event")
        .expect("Expected server event");

    match server_event {
        Http3ServerEvent::OnPeerConnected { peer_connection, .. } => {
            assert_eq!(peer_connection.peer_info().addr, client_addr);
        }
        _ => panic!("Expected OnPeerConnected"),
    }
}

#[tokio::test]
async fn test_handshake_with_mock_packet_io() {
    let (server, client) = setup_server_and_client_v2();

    let server = std::sync::Arc::new(server);
    let server_clone = server.clone();
    let server_task = tokio::spawn(async move {
        timeout(Duration::from_secs(1), server_clone.next_event())
            .await
            .expect("Timeout waiting for server event")
            .expect("Expected server event")
    });

    let client = std::sync::Arc::new(client);
    let client_clone = client.clone();
    let client_task = tokio::spawn(async move {
        timeout(Duration::from_secs(1), client_clone.connect()).await.unwrap().unwrap();
    });

    let server_event = server_task.await.unwrap();
    match server_event {
        Http3ServerEvent::OnPeerConnected { peer_connection, .. } => {
            assert_eq!(peer_connection.peer_info().addr, client.addr);
        }
        _ => panic!("Expected OnPeerConnected"),
    }
    client_task.await.unwrap();
}

#[tokio::test]
async fn test_single_get_request() {
    let (server, client) = setup_server_and_client_v2();
    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        // Wait for connection
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        // Wait for request
        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::Request { request, responder }) => {
                assert_eq!(request.method, Method::Get);
                assert_eq!(request.uri, "/test");
                assert!(request.body.is_none());

                // Server sends response
                let response = HttpResponse {
                    status: 200,
                    headers: crate::Headers::new(),
                    body: Some(Content::Bytes(b"Hello from server".to_vec())),
                };
                responder.respond(response).await.unwrap();
            }
            _ => panic!("Expected Request"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();
    let client_task = tokio::spawn(async move {
        // Wait for connection
        client_clone.connect().await.unwrap();

        // Poll client events in background
        let bg_client = client_clone.clone();
        let _bg = tokio::spawn(async move {
            while let Some(event) = bg_client.next_event().await {
                if let Http3ClientEvent::OnDisconnected { .. } = event {
                    break;
                }
            }
        });

        // Client sends GET request
        let request = HttpRequest {
            method: Method::Get,
            uri: "/test".to_string(),
            headers: crate::Headers::new(),
            body: None,
        };

        let mut response = client_clone.send_request(request).await.unwrap();
        assert_eq!(response.status, 200);

        if let Some(Content::File(mut reader)) = response.body.take() {
            let mut buf = Vec::new();
            let _ = tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut buf).await.unwrap();
            assert_eq!(buf, b"Hello from server");
        } else {
            panic!("Expected File body");
        }
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_single_post_request_with_body() {
    let (server, client) = setup_server_and_client_v2();
    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        // Wait for connection
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        // Wait for request
        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::Request { mut request, responder }) => {
                assert_eq!(request.method, Method::Post);
                assert_eq!(request.uri, "/post_test");

                if let Some(Content::File(mut reader)) = request.body.take() {
                    let mut buf = Vec::new();
                    let _ =
                        tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut buf).await.unwrap();
                    assert_eq!(buf, b"Hello from client");
                } else {
                    panic!("Expected File body");
                }

                // Server sends response
                let response = HttpResponse {
                    status: 200,
                    headers: crate::Headers::new(),
                    body: Some(Content::Bytes(b"POST received".to_vec())),
                };
                responder.respond(response).await.unwrap();
            }
            _ => panic!("Expected Request"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();
    let client_task = tokio::spawn(async move {
        // Wait for connection
        client_clone.connect().await.unwrap();

        // Poll client events in background
        let bg_client = client_clone.clone();
        let _bg = tokio::spawn(async move {
            while let Some(event) = bg_client.next_event().await {
                if let Http3ClientEvent::OnDisconnected { .. } = event {
                    break;
                }
            }
        });

        // Client sends POST request
        let post_body = b"Hello from client".to_vec();
        let request = HttpRequest {
            method: Method::Post,
            uri: "/post_test".to_string(),
            headers: crate::Headers::new(),
            body: Some(Content::Bytes(post_body)),
        };

        let mut response = client_clone.send_request(request).await.unwrap();
        assert_eq!(response.status, 200);

        if let Some(Content::File(mut reader)) = response.body.take() {
            let mut buf = Vec::new();
            let _ = tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut buf).await.unwrap();
            assert_eq!(buf, b"POST received");
        } else {
            panic!("Expected File body");
        }
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_multiple_requests_same_client() {
    let (server, client) = setup_server_and_client_v2();
    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        // Wait for connection
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        // Handle first request (GET)
        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::Request { request, responder }) => {
                assert_eq!(request.method, Method::Get);
                assert_eq!(request.uri, "/req1");
                responder
                    .respond(HttpResponse {
                        status: 200,
                        headers: crate::Headers::new(),
                        body: None,
                    })
                    .await
                    .unwrap();
            }
            _ => panic!("Expected Request 1"),
        }

        // Handle second request (POST)
        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::Request { mut request, responder }) => {
                assert_eq!(request.method, Method::Post);
                assert_eq!(request.uri, "/req2_post");

                if let Some(Content::File(mut reader)) = request.body.take() {
                    let mut buf = Vec::new();
                    let _ =
                        tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut buf).await.unwrap();
                    assert_eq!(buf, b"Hello from client post");
                } else {
                    panic!("Expected File body");
                }

                responder
                    .respond(HttpResponse {
                        status: 201,
                        headers: crate::Headers::new(),
                        body: Some(Content::Bytes(b"POST received".to_vec())),
                    })
                    .await
                    .unwrap();
            }
            _ => panic!("Expected Request 2"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();
    let client_task = tokio::spawn(async move {
        // Wait for connection
        client_clone.connect().await.unwrap();

        // Poll client events in background
        let bg_client = client_clone.clone();
        let _bg = tokio::spawn(async move {
            while let Some(event) = bg_client.next_event().await {
                if let Http3ClientEvent::OnDisconnected { .. } = event {
                    break;
                }
            }
        });

        // First Request
        let req1 = HttpRequest {
            method: Method::Get,
            uri: "/req1".to_string(),
            headers: crate::Headers::new(),
            body: None,
        };

        // Second Request
        let req2_body = b"Hello from client post".to_vec();
        let req2 = HttpRequest {
            method: Method::Post,
            uri: "/req2_post".to_string(),
            headers: crate::Headers::new(),
            body: Some(Content::Bytes(req2_body)),
        };

        let response1_fut = client_clone.send_request(req1);
        let response2_fut = client_clone.send_request(req2);

        // Await both futures.
        // It's possible that both requests were sent sequentially in parallel futures.
        let (response1, response2) = tokio::join!(response1_fut, response2_fut);

        let response1 = response1.unwrap();
        assert_eq!(response1.status, 200);

        let mut response2 = response2.unwrap();
        assert_eq!(response2.status, 201);
        if let Some(Content::File(mut reader)) = response2.body.take() {
            let mut buf = Vec::new();
            let _ = tokio::io::AsyncReadExt::read_to_end(&mut reader, &mut buf).await.unwrap();
            assert_eq!(buf, b"POST received");
        } else {
            panic!("Expected File body in response2");
        }
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_client_close() {
    let (server, client) = setup_server_and_client_v2();
    let close_reason = "client close";

    let server = std::sync::Arc::new(server);
    let server_clone = server.clone();
    let server_task = tokio::spawn(async move {
        timeout(Duration::from_secs(1), server_clone.next_event())
            .await
            .expect("Timeout waiting for server event")
            .expect("Expected server event")
    });

    let client = std::sync::Arc::new(client);
    let client_clone = client.clone();
    let client_task = tokio::spawn(async move {
        timeout(Duration::from_secs(1), client_clone.connect()).await.unwrap().unwrap();
    });

    let server_event = server_task.await.unwrap();
    let peer_connection = match server_event {
        Http3ServerEvent::OnPeerConnected { peer_connection, .. } => peer_connection,
        _ => panic!("Expected OnPeerConnected"),
    };
    let peer_conn_task = tokio::spawn(async move {
        let ev = timeout(Duration::from_secs(1), peer_connection.next_event()).await;
        (ev, peer_connection)
    });

    client_task.await.unwrap();

    client.close(Some(close_reason.as_bytes())).await.unwrap();

    let client_event = timeout(Duration::from_secs(1), client.next_event())
        .await
        .expect("Timeout waiting for client disconnect event")
        .expect("Expected client disconnect event");
    match client_event {
        Http3ClientEvent::OnDisconnected { reason } => {
            assert_eq!(reason, None); // Quiche often hides local reasons from the local side, testing what V1 tested.
        }
        _ => panic!("Expected OnDisconnected"),
    }

    let (peer_event, peer_connection) = peer_conn_task.await.unwrap();
    let peer_event = peer_event
        .expect("Timeout waiting for peer connection event")
        .expect("Expected peer connection event");
    match peer_event {
        PeerConnectionEvent::OnDisconnected { reason: _ } => {}
        _ => panic!("Expected PeerConnectionEvent::OnDisconnected"),
    }
    assert!(peer_connection.next_event().await.is_none());

    let server_event = timeout(Duration::from_secs(1), server.next_event())
        .await
        .expect("Timeout waiting for server disconnect event")
        .expect("Expected server disconnect event");
    match server_event {
        Http3ServerEvent::OnPeerDisconnected { peer_info: _, reason } => {
            assert_eq!(reason, Some(close_reason.as_bytes().to_vec()));
        }
        _ => panic!("Expected OnPeerDisconnected"),
    }
}

#[tokio::test]
async fn test_server_close() {
    let (server, client1, client2) = setup_server_and_two_clients_v2();
    let close_reason = "client close";

    let server = std::sync::Arc::new(server);
    let server_clone1 = server.clone();
    let server_task1 = tokio::spawn(async move {
        timeout(Duration::from_secs(1), server_clone1.next_event())
            .await
            .expect("Timeout waiting for server event 1")
            .expect("Expected server event 1")
    });

    let client1 = std::sync::Arc::new(client1);
    let client1_clone = client1.clone();
    let client1_task = tokio::spawn(async move {
        timeout(Duration::from_secs(1), client1_clone.connect()).await.unwrap().unwrap();
    });

    let server_event1 = server_task1.await.unwrap();
    match server_event1 {
        Http3ServerEvent::OnPeerConnected { peer_connection: _, .. } => {}
        _ => panic!("Expected OnPeerConnected"),
    }
    client1_task.await.unwrap();

    let server_clone2 = server.clone();
    let server_task2 = tokio::spawn(async move {
        timeout(Duration::from_secs(1), server_clone2.next_event())
            .await
            .expect("Timeout waiting for server event 2")
            .expect("Expected server event 2")
    });

    let client2 = std::sync::Arc::new(client2);
    let client2_clone = client2.clone();
    let client2_task = tokio::spawn(async move {
        timeout(Duration::from_secs(1), client2_clone.connect()).await.unwrap().unwrap();
    });

    let server_event2 = server_task2.await.unwrap();
    match server_event2 {
        Http3ServerEvent::OnPeerConnected { peer_connection: _, .. } => {}
        _ => panic!("Expected OnPeerConnected"),
    }
    client2_task.await.unwrap();

    server.close(Some(close_reason.as_bytes())).await.unwrap();

    let client1_event = timeout(Duration::from_secs(1), client1.next_event())
        .await
        .expect("Timeout waiting for client 1 disconnect event")
        .expect("Expected client 1 disconnect event");
    match client1_event {
        Http3ClientEvent::OnDisconnected { reason } => {
            assert_eq!(reason, Some(close_reason.as_bytes().to_vec()));
        }
        _ => panic!("Expected OnDisconnected"),
    }

    let client2_event = timeout(Duration::from_secs(1), client2.next_event())
        .await
        .expect("Timeout waiting for client 2 disconnect event")
        .expect("Expected client 2 disconnect event");
    match client2_event {
        Http3ClientEvent::OnDisconnected { reason } => {
            assert_eq!(reason, Some(close_reason.as_bytes().to_vec()));
        }
        _ => panic!("Expected OnDisconnected"),
    }

    let mut server_disconnects = 0;
    while server_disconnects < 2 {
        let server_event = timeout(Duration::from_secs(1), server.next_event())
            .await
            .expect("Timeout waiting for server disconnect event")
            .expect("Expected server disconnect event");
        match server_event {
            Http3ServerEvent::OnPeerDisconnected { peer_info: _, reason } => {
                assert_eq!(reason, None); // Quiche usually hides local reasons.
                server_disconnects += 1;
            }
            _ => panic!("Expected OnPeerDisconnected"),
        }
    }
}
#[tokio::test]
async fn test_file_transfer_over_http_request() {
    let (server, client) = setup_server_and_client_v2();

    let mut file_content = vec![0u8; 1024 * 100];
    for (i, byte) in file_content.iter_mut().enumerate() {
        *byte = (i % 255) as u8;
    }

    let temp_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(temp_file.path(), &file_content).unwrap();

    let expected_body = file_content.clone();

    let total_progress = Arc::new(AtomicU64::new(0));
    let progress_clone = total_progress.clone();
    let received_progress = Arc::new(AtomicU64::new(0));
    let progress_clone_rx = received_progress.clone();

    let server = Arc::new(server);
    let server_clone = server.clone();
    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        let mut body_handle = None;
        let mut ctrl_msg_received = false;
        let mut responder_opt = None;

        while let Some(event) = peer_connection.next_event().await {
            match event {
                PeerConnectionEvent::Request { mut request, responder } => {
                    assert_eq!(request.method, Method::Post);

                    if let Some(Content::File(server_body_reader)) = request.body.take() {
                        let expected_body_clone = expected_body.clone();
                        let progress_rx_clone = progress_clone_rx.clone();
                        body_handle = Some(tokio::spawn(async move {
                            let mut buf = Vec::new();
                            let mut progress_reader =
                                crate::ProgressReader::new(server_body_reader, move |n| {
                                    progress_rx_clone.store(n, Ordering::SeqCst);
                                });
                            let _ = progress_reader.read_to_end(&mut buf).await.unwrap();
                            assert_eq!(buf, expected_body_clone);
                        }));
                    } else {
                        panic!("Expected File body");
                    }

                    responder_opt = Some(responder);
                }
                PeerConnectionEvent::ControlMessageReceived(message) => {
                    assert_eq!(message, b"interleaved".to_vec());
                    ctrl_msg_received = true;
                }
                PeerConnectionEvent::PathEvent(_) => {}
                PeerConnectionEvent::OnDisconnected { .. } => {}
            }
            if ctrl_msg_received && body_handle.is_some() {
                break;
            }
        }

        if let Some(handle) = body_handle {
            handle.await.unwrap();
        }

        if let Some(responder) = responder_opt {
            let response = HttpResponse { status: 200, headers: crate::Headers::new(), body: None };
            responder.respond(response).await.unwrap();
        }

        assert!(ctrl_msg_received, "Did not receive control message");
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();

        let bg_client = client_clone.clone();
        let _bg = tokio::spawn(async move {
            while let Some(event) = bg_client.next_event().await {
                if let Http3ClientEvent::OnDisconnected { .. } = event {
                    break;
                }
            }
        });

        let (reader, mut writer) = tokio::io::duplex(8192);
        let path = temp_file.path().to_path_buf();

        let _ = tokio::spawn(async move {
            let mut file = tokio::fs::File::open(path).await.unwrap();
            tokio::time::sleep(Duration::from_millis(500)).await;
            let _ = tokio::io::copy(&mut file, &mut writer).await;
        });

        let progress_reader = crate::ProgressReader::new(reader, move |n| {
            progress_clone.store(n, Ordering::SeqCst);
        });

        let request = HttpRequest {
            method: Method::Post,
            uri: "/upload_progress".to_string(),
            headers: crate::Headers::new(),
            body: Some(Content::File(crate::BodyReader(Box::pin(progress_reader)))),
        };

        let client_clone_for_ctrl = client_clone.clone();
        let request_task = tokio::spawn(async move {
            let response = client_clone.send_request(request).await.unwrap();
            assert_eq!(response.status, 200);
        });

        let ctrl_msg = b"interleaved".to_vec();
        client_clone_for_ctrl.send_control_message(&ctrl_msg).await.unwrap();

        request_task.await.unwrap();
    });

    client_task.await.unwrap();
    server_task.await.unwrap();

    assert_eq!(total_progress.load(Ordering::SeqCst), file_content.len() as u64);
    assert_eq!(received_progress.load(Ordering::SeqCst), file_content.len() as u64);
}

#[tokio::test]
async fn test_file_transfer_over_http_response() {
    let (server, client) = setup_server_and_client_v2();

    let mut file_content = vec![0u8; 1024 * 100];
    for (i, byte) in file_content.iter_mut().enumerate() {
        *byte = (i % 255) as u8;
    }

    let temp_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(temp_file.path(), &file_content).unwrap();
    let path = temp_file.path().to_path_buf();

    let server_send_progress = Arc::new(AtomicU64::new(0));
    let server_progress_clone = server_send_progress.clone();

    let client_recv_progress = Arc::new(AtomicU64::new(0));
    let client_progress_clone = client_recv_progress.clone();

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::Request { request, responder }) => {
                assert_eq!(request.method, Method::Get);
                assert_eq!(request.uri, "/download");

                let (reader, mut writer) = tokio::io::duplex(8192);

                let _ = tokio::spawn(async move {
                    let mut file = tokio::fs::File::open(path).await.unwrap();
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    let _ = tokio::io::copy(&mut file, &mut writer).await;
                });

                let progress_reader = crate::ProgressReader::new(reader, move |n| {
                    server_progress_clone.store(n, Ordering::SeqCst);
                });

                let response = HttpResponse {
                    status: 200,
                    headers: crate::Headers::new(),
                    body: Some(Content::File(crate::BodyReader(Box::pin(progress_reader)))),
                };

                responder.respond(response).await.unwrap();
                peer_connection.send_control_message(b"interleaved_response").await.unwrap();
            }
            _ => panic!("Expected Request"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();

        let bg_client = client_clone.clone();
        let (ctrl_tx, mut ctrl_rx) = tokio::sync::mpsc::channel(1);

        let _bg = tokio::spawn(async move {
            while let Some(event) = bg_client.next_event().await {
                match event {
                    Http3ClientEvent::OnControlMessageReceived(msg) => {
                        ctrl_tx.send(msg).await.unwrap();
                    }
                    Http3ClientEvent::OnDisconnected { .. } => {
                        break;
                    }
                }
            }
        });

        let request = HttpRequest {
            method: Method::Get,
            uri: "/download".to_string(),
            headers: crate::Headers::new(),
            body: None,
        };

        let mut response = client_clone.send_request(request).await.unwrap();
        assert_eq!(response.status, 200);

        let expected_body_clone = file_content.clone();
        let progress_clone_rx = client_progress_clone.clone();

        let body_handle = if let Some(Content::File(client_body_reader)) = response.body.take() {
            tokio::spawn(async move {
                let mut received_body = Vec::new();
                let mut progress_reader =
                    crate::ProgressReader::new(client_body_reader, move |n| {
                        progress_clone_rx.store(n, Ordering::SeqCst);
                    });
                let _ = progress_reader.read_to_end(&mut received_body).await.unwrap();
                assert_eq!(received_body.len(), expected_body_clone.len());
                assert_eq!(received_body, expected_body_clone);
            })
        } else {
            panic!("Expected File body");
        };

        let msg = ctrl_rx.recv().await.unwrap();
        assert_eq!(msg, b"interleaved_response".to_vec());

        body_handle.await.unwrap();
    });

    client_task.await.unwrap();
    server_task.await.unwrap();

    assert_eq!(server_send_progress.load(Ordering::SeqCst), 1024 * 100);
    assert_eq!(client_recv_progress.load(Ordering::SeqCst), 1024 * 100);
}

#[tokio::test]
async fn test_long_polling() {
    let (server, client) = setup_server_and_client_v2();

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        // 2. Server holds the request
        let mut lp1_responder = None;

        // Loop to receive requests
        while let Some(event) = peer_connection.next_event().await {
            if let PeerConnectionEvent::Request { request, responder } = event {
                if request.uri == "/long_poll_1" {
                    // Store the responder for later
                    lp1_responder = Some(responder);
                } else if request.uri == "/normal_req" {
                    // Respond to normal request immediately
                    let response = HttpResponse {
                        status: 200,
                        headers: crate::Headers::new(),
                        body: Some(Content::Bytes(b"Normal response".to_vec())),
                    };
                    responder.respond(response).await.unwrap();

                    // Now respond to the long-polling request
                    if let Some(lp1) = lp1_responder.take() {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let response_lp1 = HttpResponse {
                            status: 408,
                            headers: crate::Headers::new(),
                            body: Some(Content::Bytes(b"Timeout/Long poll data".to_vec())),
                        };
                        lp1.respond(response_lp1).await.unwrap();
                    }
                } else if request.uri == "/long_poll_2" {
                    // Just receive it and finish the task.
                    break;
                } else {
                    panic!("Unexpected request uri: {}", request.uri);
                }
            }
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();

        let bg_client = client_clone.clone();
        let _bg = tokio::spawn(async move {
            while let Some(event) = bg_client.next_event().await {
                if let Http3ClientEvent::OnDisconnected { .. } = event {
                    break;
                }
            }
        });

        // 1. Client sends a long-polling HTTP request
        let request_lp1 = HttpRequest {
            method: Method::Get,
            uri: "/long_poll_1".to_string(),
            headers: crate::Headers::new(),
            body: None,
        };

        let client_clone_for_lp1 = client_clone.clone();
        let response_lp1_task =
            tokio::spawn(
                async move { client_clone_for_lp1.send_request(request_lp1).await.unwrap() },
            );

        // Ensure LP1 is sent first
        tokio::time::sleep(Duration::from_millis(50)).await;

        // 3. Client sends other non-long-polling HTTP requests
        let normal_request = HttpRequest {
            method: Method::Get,
            uri: "/normal_req".to_string(),
            headers: crate::Headers::new(),
            body: None,
        };

        // Wait for the response so we can assert on it.
        let mut response_normal = client_clone.send_request(normal_request).await.unwrap();
        assert_eq!(response_normal.status, 200);

        if let Some(Content::File(mut reader)) = response_normal.body.take() {
            let mut body = Vec::new();
            let _ = reader.read_to_end(&mut body).await.unwrap();
            assert_eq!(body, b"Normal response");
        } else {
            panic!("Expected file body");
        }

        // Await the long-poll response
        let mut response_lp1 = response_lp1_task.await.unwrap();
        assert_eq!(response_lp1.status, 408);

        if let Some(Content::File(mut reader)) = response_lp1.body.take() {
            let mut body = Vec::new();
            let _ = reader.read_to_end(&mut body).await.unwrap();
            assert_eq!(body, b"Timeout/Long poll data");
        } else {
            panic!("Expected file body");
        }

        // 6. Client sends another long-polling HTTP request
        let request_lp3 = HttpRequest {
            method: Method::Get,
            uri: "/long_poll_2".to_string(),
            headers: crate::Headers::new(),
            body: None,
        };

        // Use tokio::spawn for send_request since it returns a Future that we drop if we don't await, causing stream cancellation
        let _ = tokio::spawn(async move {
            let _ = client_clone.send_request(request_lp3).await;
        });

        // Add sleep so request is sent out before process terminates
        tokio::time::sleep(Duration::from_millis(100)).await;
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_server_sends_control_message_to_client() {
    let (server, client) = setup_server_and_client_v2();

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        // 2. Server sends a control message to client
        let message_s2c_1 = b"Control message from server 1".to_vec();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        peer_connection.send_control_message(&message_s2c_1).await.unwrap();

        // 3. Receive client control message
        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::ControlMessageReceived(message)) => {
                assert_eq!(message, b"Control message from client 1".to_vec());
            }
            _ => panic!("Expected ControlMessageReceived 1 (got something else)"),
        }

        // 4. Handle request
        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::Request { request, responder }) => {
                assert_eq!(request.method, Method::Get);
                assert_eq!(request.uri, "/test");
                let response = HttpResponse {
                    status: 200,
                    headers: crate::Headers::new(),
                    body: Some(Content::Bytes(b"HTTP Response".to_vec())),
                };
                responder.respond(response).await.unwrap();
            }
            _ => panic!("Expected Request"),
        }

        // 6. Server sends control message 2
        let message_s2c_2 = b"Control message from server 2".to_vec();
        peer_connection.send_control_message(&message_s2c_2).await.unwrap();

        // 7. Receive client control message 2
        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::ControlMessageReceived(message)) => {
                assert_eq!(message, b"Control message from client 2".to_vec());
            }
            _ => panic!("Expected ControlMessageReceived 2"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();

        // 2. Receive server control message
        match client_clone.next_event().await {
            Some(Http3ClientEvent::OnControlMessageReceived(message)) => {
                assert_eq!(message, b"Control message from server 1".to_vec());
            }
            Some(Http3ClientEvent::OnDisconnected { .. }) => panic!("Got OnDisconnected"),
            None => panic!("Got None"),
        }

        // 3. Client sends control message
        let message_c2s_1 = b"Control message from client 1".to_vec();
        client_clone.send_control_message(&message_c2s_1).await.unwrap();

        // 4. Client sends a normal HTTP request
        let request = HttpRequest {
            method: Method::Get,
            uri: "/test".to_string(),
            headers: crate::Headers::new(),
            body: None,
        };
        let mut response = client_clone.send_request(request).await.unwrap();
        assert_eq!(response.status, 200);

        if let Some(Content::File(mut reader)) = response.body.take() {
            let mut body = Vec::new();
            let _ = reader.read_to_end(&mut body).await.unwrap();
            assert_eq!(body, b"HTTP Response");
        } else {
            panic!("Expected file body");
        }

        // 6. Receive server control message 2
        match client_clone.next_event().await {
            Some(Http3ClientEvent::OnControlMessageReceived(message)) => {
                assert_eq!(message, b"Control message from server 2".to_vec());
            }
            _ => panic!("Expected OnControlMessageReceived 2"),
        }

        // 7. Client sends control message 2
        let message_c2s_2 = b"Control message from client 2".to_vec();
        client_clone.send_control_message(&message_c2s_2).await.unwrap();
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_client_sends_control_message_to_server() {
    let (server, client) = setup_server_and_client_v2();

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        // 2. Receive client control message 1
        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::ControlMessageReceived(message)) => {
                assert_eq!(message, b"Control message from client 1".to_vec());
            }
            _ => panic!("Expected ControlMessageReceived 1 (got something else)"),
        }

        // 3. Server sends control message 1
        let message_s2c_1 = b"Control message from server 1".to_vec();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        peer_connection.send_control_message(&message_s2c_1).await.unwrap();

        // 4. Handle request
        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::Request { request, responder }) => {
                assert_eq!(request.method, Method::Get);
                assert_eq!(request.uri, "/test");
                let response = HttpResponse {
                    status: 200,
                    headers: crate::Headers::new(),
                    body: Some(Content::Bytes(b"HTTP Response".to_vec())),
                };
                responder.respond(response).await.unwrap();
            }
            _ => panic!("Expected Request"),
        }

        // 5. Receive client control message 2
        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::ControlMessageReceived(message)) => {
                assert_eq!(message, b"Control message from client 2".to_vec());
            }
            _ => panic!("Expected ControlMessageReceived 2"),
        }

        // 6. Server sends control message 2
        let message_s2c_2 = b"Control message from server 2".to_vec();
        peer_connection.send_control_message(&message_s2c_2).await.unwrap();
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();

        // 2. Client sends control message 1
        let message_c2s_1 = b"Control message from client 1".to_vec();
        client_clone.send_control_message(&message_c2s_1).await.unwrap();

        // 3. Receive server control message 1
        match client_clone.next_event().await {
            Some(Http3ClientEvent::OnControlMessageReceived(message)) => {
                assert_eq!(message, b"Control message from server 1".to_vec());
            }
            Some(Http3ClientEvent::OnDisconnected { .. }) => panic!("Got OnDisconnected"),
            None => panic!("Got None"),
        }

        // 4. Client sends a normal HTTP request
        let request = HttpRequest {
            method: Method::Get,
            uri: "/test".to_string(),
            headers: crate::Headers::new(),
            body: None,
        };
        let mut response = client_clone.send_request(request).await.unwrap();
        assert_eq!(response.status, 200);

        if let Some(Content::File(mut reader)) = response.body.take() {
            let mut body = Vec::new();
            let _ = reader.read_to_end(&mut body).await.unwrap();
            assert_eq!(body, b"HTTP Response");
        } else {
            panic!("Expected file body");
        }

        // 5. Client sends control message 2
        let message_c2s_2 = b"Control message from client 2".to_vec();
        client_clone.send_control_message(&message_c2s_2).await.unwrap();

        // 6. Receive server control message 2
        match client_clone.next_event().await {
            Some(Http3ClientEvent::OnControlMessageReceived(message)) => {
                assert_eq!(message, b"Control message from server 2".to_vec());
            }
            _ => panic!("Expected OnControlMessageReceived 2"),
        }
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_client_send_connect_request_fails() {
    let (_server, client) = setup_server_and_client_v2();

    let request = HttpRequest {
        method: Method::Connect,
        uri: "/any".to_string(),
        headers: crate::Headers::new(),
        body: None,
    };

    let result = client.send_request(request).await;
    assert!(result.is_err());
    assert!(matches!(result.unwrap_err(), Http3Error::InvalidRequest(_)));
}

#[tokio::test]
async fn test_control_message_coalescing() {
    let (server, client) = setup_server_and_client_v2();

    let server = Arc::new(server);
    let server_clone = server.clone();

    let count = 100;

    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        for i in 0..count {
            let expected_msg = format!("Message {i}").into_bytes();
            match peer_connection.next_event().await {
                Some(PeerConnectionEvent::ControlMessageReceived(message)) => {
                    assert_eq!(message, expected_msg, "Message {i} mismatch");
                }
                _ => panic!("Expected ControlMessageReceived for message {i}"),
            }
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();

        for i in 0..count {
            let msg = format!("Message {i}").into_bytes();
            client_clone.send_control_message(&msg).await.unwrap();
        }
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_control_message_fragmentation() {
    let (server, client) = setup_server_and_client_v2();

    let size = 2000;
    let mut big_msg = Vec::with_capacity(size);
    for i in 0..size {
        big_msg.push((i % 255) as u8);
    }
    let big_msg_clone = big_msg.clone();

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::ControlMessageReceived(message)) => {
                assert_eq!(message.len(), size);
                assert_eq!(message, big_msg_clone);
            }
            _ => panic!("Expected ControlMessageReceived"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();

        client_clone.send_control_message(&big_msg).await.unwrap();
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_control_message_interleaved() {
    let (server, client) = setup_server_and_client_v2();

    let size = 1500;
    let mut big_msg = Vec::with_capacity(size);
    for i in 0..size {
        big_msg.push((i % 255) as u8);
    }
    let small_msg = b"End".to_vec();

    let big_msg_clone = big_msg.clone();
    let small_msg_clone = small_msg.clone();

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::ControlMessageReceived(message)) => {
                assert_eq!(message.len(), size);
                assert_eq!(message, big_msg_clone);
            }
            _ => panic!("Expected ControlMessageReceived for big message"),
        }

        match peer_connection.next_event().await {
            Some(PeerConnectionEvent::ControlMessageReceived(message)) => {
                assert_eq!(message, small_msg_clone);
            }
            _ => panic!("Expected ControlMessageReceived for small message"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();

        client_clone.send_control_message(&big_msg).await.unwrap();
        client_clone.send_control_message(&small_msg).await.unwrap();
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_client_send_control_message_too_large() {
    let (_server, client) = setup_server_and_client_v2();

    let size = 3000;
    let mut big_msg = Vec::with_capacity(size);
    for i in 0..size {
        big_msg.push((i % 255) as u8);
    }

    let result = client.send_control_message(&big_msg).await;
    assert!(result.is_err());
    assert!(matches!(result.unwrap_err(), Http3Error::InvalidRequest(_)));
}

#[tokio::test]
async fn test_server_send_control_message_too_large() {
    let (server, client) = setup_server_and_client_v2();

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        let size = 3000;
        let mut big_msg = Vec::with_capacity(size);
        for i in 0..size {
            big_msg.push((i % 255) as u8);
        }

        let result = peer_connection.send_control_message(&big_msg).await;
        assert!(result.is_err());
        assert!(matches!(result.unwrap_err(), Http3Error::InvalidRequest(_)));
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}
#[tokio::test]
async fn test_client_request_queueing_max_streams() {
    let (server, client) = setup_server_and_client_v2();

    let num_requests = 150; // MAX_CONCURRENT_STREAM_SIZE is 100

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };

        let mut request_count = 0;
        while let Some(event) = peer_connection.next_event().await {
            if let PeerConnectionEvent::Request { responder, .. } = event {
                request_count += 1;
                let response =
                    HttpResponse { status: 200, headers: crate::Headers::new(), body: None };
                responder.respond(response).await.unwrap();
                if request_count == num_requests {
                    break;
                }
            }
        }
    });

    let client = Arc::new(client);
    let client = std::sync::Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();

        let bg_client = client_clone.clone();
        let _bg = tokio::spawn(async move {
            while let Some(event) = bg_client.next_event().await {
                if let Http3ClientEvent::OnDisconnected { .. } = event {
                    break;
                }
            }
        });

        let mut request_tasks = Vec::new();
        for i in 0..num_requests {
            let request = HttpRequest {
                method: Method::Get,
                uri: format!("/test/{i}"),
                headers: crate::Headers::new(),
                body: None,
            };
            let client_c = client_clone.clone();
            request_tasks.push(tokio::spawn(async move {
                let response = client_c.send_request(request).await.unwrap();
                assert_eq!(response.status, 200);
            }));
        }

        let mut received = 0;
        for task in request_tasks {
            task.await.unwrap();
            received += 1;
        }
        assert_eq!(received, num_requests);
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

// TODO: Move export_tls_keying_material tests to auth_tests.rs.
#[cfg(not(feature = "soong"))]
#[tokio::test]
async fn test_handshake_unauthenticated_exports_tls_keying_material_v2() {
    let server_auth = crate::AuthMode::Unauthenticated;
    let client_auth = crate::AuthMode::Unauthenticated;

    #[cfg(feature = "blaze")]
    let expected_identity = PskIdentity(
        crate::implementation::auth::DerivedPsk::derive(
            unified_protocol_common::WELL_KNOWN_PSK_SEED,
        )
        .unwrap()
        .identity,
    );
    #[cfg(not(feature = "blaze"))]
    let expected_identity = PskIdentity([0u8; 8]);

    let (server, client) = setup_server_and_client_with_auth_v2(server_auth, client_auth);

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, auth_status }) => {
                assert_eq!(
                    auth_status,
                    AuthStatus::PskAuthenticated { selected_identity: expected_identity }
                );
                peer_connection.export_tls_keying_material(32, "DDP_PinBinder").await.unwrap()
            }
            _ => panic!("Expected OnPeerConnected"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        let status = client_clone.connect().await.unwrap();
        assert_eq!(status, AuthStatus::PskAuthenticated { selected_identity: expected_identity });
        client_clone.export_tls_keying_material(32, "DDP_PinBinder").await.unwrap()
    });

    let server_keying_material = server_task.await.unwrap();
    let client_keying_material = client_task.await.unwrap();

    assert!(!server_keying_material.is_empty(), "Server keying material is empty");
    assert!(!client_keying_material.is_empty(), "Client keying material is empty");
    assert_eq!(server_keying_material, client_keying_material, "TLS keying materials do not match");
}

// TODO: Delete this test along with `AuthMode::PreSharedKey` deletion.
#[cfg(feature = "blaze")]
#[tokio::test]
async fn test_handshake_preshared_key_v2() {
    let key_seed = vec![0x42; 32];
    let server_auth = crate::AuthMode::PreSharedKey { key_seed: key_seed.clone() };
    let client_auth = crate::AuthMode::PreSharedKey { key_seed: key_seed.clone() };

    let label = crate::implementation::auth::DerivedPsk::derive(&key_seed).unwrap().identity;

    let (server, client) = setup_server_and_client_with_auth_v2(server_auth, client_auth);

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, auth_status }) => {
                assert_eq!(
                    auth_status,
                    AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label) }
                );
                peer_connection.export_tls_keying_material(32, "DDP_PinBinder").await.unwrap()
            }
            _ => panic!("Expected OnPeerConnected"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        let status = client_clone.connect().await.unwrap();
        assert_eq!(status, AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label) });
        client_clone.export_tls_keying_material(32, "DDP_PinBinder").await.unwrap()
    });

    let server_keying_material = server_task.await.unwrap();
    let client_keying_material = client_task.await.unwrap();

    assert!(!server_keying_material.is_empty(), "Server keying material is empty");
    assert!(!client_keying_material.is_empty(), "Client keying material is empty");
    assert_eq!(server_keying_material, client_keying_material, "TLS keying materials do not match");
}

// TODO: Delete this test along with `AuthMode::Unauthenticated` deletion.
#[cfg(feature = "blaze")]
#[tokio::test]
async fn test_handshake_unauthenticated_well_known_psk_v2() {
    let server_auth = crate::AuthMode::PreSharedKey {
        key_seed: unified_protocol_common::WELL_KNOWN_PSK_SEED.to_vec(),
    };
    let client_auth = crate::AuthMode::Unauthenticated;

    let label = crate::implementation::auth::DerivedPsk::derive(
        unified_protocol_common::WELL_KNOWN_PSK_SEED,
    )
    .unwrap()
    .identity;

    let (server, client) = setup_server_and_client_with_auth_v2(server_auth, client_auth);

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, auth_status }) => {
                assert_eq!(
                    auth_status,
                    AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label) }
                );
                peer_connection.export_tls_keying_material(32, "DDP_PinBinder").await.unwrap()
            }
            _ => panic!("Expected OnPeerConnected"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        let status = client_clone.connect().await.unwrap();
        assert_eq!(status, AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label) });
        client_clone.export_tls_keying_material(32, "DDP_PinBinder").await.unwrap()
    });

    let server_keying_material = server_task.await.unwrap();
    let client_keying_material = client_task.await.unwrap();

    assert!(!server_keying_material.is_empty(), "Server keying material is empty");
    assert!(!client_keying_material.is_empty(), "Client keying material is empty");
    assert_eq!(server_keying_material, client_keying_material, "TLS keying materials do not match");
}

#[tokio::test]
async fn test_client_connect_twice_fails() {
    let (server, client) = setup_server_and_client_v2();
    let client = Arc::new(client);
    let client_clone1 = client.clone();
    let client_clone2 = client.clone();

    // Pump server events so it doesn't drop the channel
    let _server_task = tokio::spawn(async move { while server.next_event().await.is_some() {} });

    let connect_task1 = tokio::spawn(async move { client_clone1.connect().await });

    // Give it a moment to grab the deferred worker
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Second connect should fail immediately
    let res = client_clone2.connect().await;
    assert!(res.is_err());
    assert!(matches!(res.unwrap_err(), Http3Error::ConnectError(_)));

    // Clean up
    client.close(Some(b"cancel")).await.unwrap();
    let _ = connect_task1.await.unwrap();
}

#[tokio::test]
async fn test_client_close_before_handshake_start() {
    let (arrived_tx, mut arrived_rx) = mpsc::channel(10);
    let (proceed_tx, proceed_rx) = mpsc::channel(10);

    let (server, client) =
        setup_server_and_client_v2_with_controllable_receiver(arrived_tx, proceed_rx);

    let _server_task = tokio::spawn(async move { while server.next_event().await.is_some() {} });

    let client = Arc::new(client);
    let client_clone = client.clone();
    let connect_task = tokio::spawn(async move { client_clone.connect().await });

    // Wait for 1st packet to arrive at client receiver.
    // At this point, client worker has processed 0 packets.
    let pkt_num = arrived_rx.recv().await.unwrap();
    assert_eq!(pkt_num, 1);

    // Call close.
    client.close(Some(b"cancel")).await.unwrap();

    // Release the packet so receiver task can try to send it (and fail/exit)
    let _ = proceed_tx.send(()).await;

    // Verify connect_task finishes with error (no hang)
    let res = timeout(Duration::from_secs(1), connect_task).await.unwrap().unwrap();
    assert!(matches!(res, Err(Http3Error::ConnectError(_))));
}

#[tokio::test]
async fn test_max_idle_timeout() {
    struct DropPacketSender {
        inner: Box<MockPacketSender>,
        drop_packets: Arc<AtomicBool>,
    }

    #[async_trait]
    impl PacketSender for DropPacketSender {
        async fn send_to(
            &self,
            buf: &[u8],
            target: std::net::SocketAddr,
        ) -> std::io::Result<usize> {
            if self.drop_packets.load(Ordering::SeqCst) {
                // Silently drop
                Ok(buf.len())
            } else {
                self.inner.send_to(buf, target).await
            }
        }
    }

    let client_addr: SocketAddr = "127.0.0.1:2345".parse().unwrap();
    let server_addr: SocketAddr = "127.0.0.1:6789".parse().unwrap();

    let (client_tx, server_rx) = tokio::sync::mpsc::channel(100);
    let (server_tx, client_rx) = tokio::sync::mpsc::channel(100);

    let drop_packets = Arc::new(AtomicBool::new(false));

    let client_sender = Box::new(DropPacketSender {
        inner: Box::new(MockPacketSender {
            peers: std::collections::HashMap::from([(server_addr, client_tx)]),
            source_addr: client_addr,
        }),
        drop_packets: drop_packets.clone(),
    });
    let client_receiver = Box::new(MockPacketReceiver::new(client_rx));

    let server_sender = Box::new(DropPacketSender {
        inner: Box::new(MockPacketSender {
            peers: std::collections::HashMap::from([(client_addr, server_tx)]),
            source_addr: server_addr,
        }),
        drop_packets: drop_packets.clone(),
    });
    let server_receiver = Box::new(MockPacketReceiver::new(server_rx));

    let server = crate::v2::new_server_with_packet_io(
        server_sender,
        server_receiver,
        server_addr,
        crate::AuthMode::Unauthenticated,
    )
    .unwrap();

    let client = crate::v2::new_client_with_packet_io(
        client_sender,
        client_receiver,
        client_addr,
        server_addr,
        crate::AuthMode::Unauthenticated,
    )
    .unwrap();

    let (client_connected_tx, client_connected_rx) = tokio::sync::oneshot::channel();
    let (server_connected_tx, server_connected_rx) = tokio::sync::oneshot::channel();

    let server = std::sync::Arc::new(server);
    let server_clone = server.clone();
    let server_task = tokio::spawn(async move {
        // Wait for connection
        let _peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };
        let _ = server_connected_tx.send(());
        // Wait for disconnect
        match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerDisconnected { .. }) => {}
            _ => panic!("Expected OnPeerDisconnected"),
        }
    });

    let client = std::sync::Arc::new(client);
    let client_clone = client.clone();
    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();
        let _ = client_connected_tx.send(());
        // Wait for disconnect
        match client_clone.next_event().await {
            Some(Http3ClientEvent::OnDisconnected { .. }) => {}
            _ => panic!("Expected OnDisconnected"),
        }
    });

    // Wait for both client and server to be fully connected
    client_connected_rx.await.unwrap();
    server_connected_rx.await.unwrap();

    // Wait 300ms passing in real wall-clock time to ensure a ping (at 250ms) is sent
    // and both sides stay alive because pings are NOT dropped yet.
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Now drop all packets
    drop_packets.store(true, Ordering::SeqCst);

    // Sleep 750ms in real wall-clock time, which triggers the 600ms max idle timeout
    tokio::time::sleep(Duration::from_millis(750)).await;

    // Await tasks to ensure they both see the disconnect events
    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_server_outbound_stall_on_cancel_stream_v2() {
    let client_addr: SocketAddr = "127.0.0.1:2345".parse().unwrap();
    let server_addr: SocketAddr = "127.0.0.1:6789".parse().unwrap();

    let (client_tx, server_rx) = tokio::sync::mpsc::channel(100);
    let (server_tx, client_rx) = tokio::sync::mpsc::channel(100);
    let (server_notify_tx, mut server_notify_rx) = tokio::sync::mpsc::channel(100);

    // Flag to control when the server receiver should stall (block processing incoming packets).
    let server_stalled = Arc::new(AtomicBool::new(false));

    // Client uses standard mock sender/receiver.
    let client_sender = Box::new(MockPacketSender {
        peers: std::collections::HashMap::from([(server_addr, client_tx)]),
        source_addr: client_addr,
    });
    let client_receiver = Box::new(MockPacketReceiver::new(client_rx));

    // Server uses NotifyingPacketSender to intercept and notify when packets are sent,
    // and StallablePacketReceiver to simulate network/processing stalls.
    let server_sender = Box::new(NotifyingPacketSender {
        inner: MockPacketSender {
            peers: std::collections::HashMap::from([(client_addr, server_tx)]),
            source_addr: server_addr,
        },
        notify_tx: server_notify_tx,
    });
    let server_receiver = Box::new(StallablePacketReceiver {
        inner: MockPacketReceiver::new(server_rx),
        stalled: server_stalled.clone(),
    });

    let (server, client) = setup_server_and_client_with_io_v2(
        server_sender,
        server_receiver,
        client_sender,
        client_receiver,
        crate::AuthMode::Unauthenticated,
        crate::AuthMode::Unauthenticated,
    );

    let server = Arc::new(server);
    let server_clone = server.clone();
    let (hold_tx, hold_rx) = tokio::sync::oneshot::channel();

    // Spawn server task to handle the connection and request.
    let server_task = tokio::spawn(async move {
        let peer_connection = match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        };
        if let Some(PeerConnectionEvent::Request { request, responder }) =
            peer_connection.next_event().await
        {
            assert_eq!(request.method, Method::Get);
            // Hold the response until signaled.
            let _ = hold_rx.await;
            // Dropping the responder triggers CancelStream.
            drop(responder);
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();
    client_clone.connect().await.unwrap();

    let request = HttpRequest {
        method: Method::Get,
        uri: "/cancel_test".to_string(),
        headers: crate::Headers::new(),
        body: None,
    };

    // Client sends request in background.
    tokio::spawn(async move {
        let _ = client_clone.send_request(request).await;
    });

    // Wait for handshake and request transmission to settle.
    tokio::time::sleep(Duration::from_millis(100)).await;
    // Clear any packets sent during handshake/request phase.
    while server_notify_rx.try_recv().is_ok() {}

    // Stall the server receiver so it cannot process any incoming packets (e.g. ACKs from client).
    server_stalled.store(true, Ordering::SeqCst);
    // Unblock the server task to drop the responder (triggering CancelStream).
    let _ = hold_tx.send(());

    // Verify that the server immediately sends a packet (CancelStream/RST_STREAM)
    // despite the server receiver being stalled. If it stalls, it means CancelStream
    // did not flush egress immediately and is waiting for some other event (which won't
    // happen because the receiver is stalled).
    let packet_len = tokio::time::timeout(Duration::from_millis(300), server_notify_rx.recv())
        .await
        .expect("Outbound stall: CancelStream did not flush peer egress immediately");
    assert!(packet_len.unwrap() > 0);

    // Cleanup.
    server_stalled.store(false, Ordering::SeqCst);
    server_task.abort();
}

#[derive(Debug)]
struct DummyClientAuthDelegate;
impl ClientAuthDelegate for DummyClientAuthDelegate {
    fn verify_server_identity(
        &self,
        _server_public_key: &SubjectPublicKeyInfo,
        _public_key_identities: &PublicKeyIdentities,
    ) -> Result<(), AuthError> {
        unimplemented!()
    }
    fn resolve_client_identity(
        &self,
        _public_key_identities: &PublicKeyIdentities,
    ) -> Result<(Arc<dyn ClientConnectionAuthSession>, SubjectPublicKeyInfo), AuthError> {
        unimplemented!()
    }
    fn get_auth_offers(&self) -> ClientAuthOffers {
        unimplemented!()
    }
}

#[test]
fn test_worker_init_failure_cleans_up_thread_v2() {
    let auth_mode = AuthMode::Client(Arc::new(DummyClientAuthDelegate));
    let addr = "127.0.0.1:0".parse().unwrap();
    let (_tx, rx) = mpsc::channel(10);

    let server_res = QuicheHttp3Server::new(
        Box::new(MockPacketSender { peers: HashMap::new(), source_addr: addr }),
        Box::new(MockPacketReceiver::new(rx)),
        addr,
        auth_mode,
    );
    match server_res {
        Err(Http3Error::AuthenticationFailed(AuthError::TlsProtocolError(_))) => {}
        _ => panic!("Expected AuthenticationFailed"),
    }
}

#[tokio::test]
async fn test_client_connect_cancellation_safety_v2() {
    let auth_mode = AuthMode::Unauthenticated;
    let client_addr: SocketAddr = "127.0.0.1:1111".parse().unwrap();
    let server_addr: SocketAddr = "127.0.0.1:2222".parse().unwrap();
    let (tx, rx) = mpsc::channel(10);

    let client = QuicheHttp3Client::new(
        Box::new(MockPacketSender {
            peers: HashMap::from([(server_addr, tx)]),
            source_addr: client_addr,
        }),
        Box::new(MockPacketReceiver::new(rx)),
        client_addr,
        server_addr,
        auth_mode,
    )
    .unwrap();

    let res = timeout(Duration::from_millis(50), client.connect()).await;
    assert!(res.is_err(), "Expected timeout during connect handshake");

    client.shutdown();
}

#[tokio::test]
async fn test_client_path_migration_success() {
    init_logger();

    let client_addr_1 = random_ipv6_addr();
    let server_addr_1 = random_ipv6_addr();
    let client_addr_2 = random_ipv6_addr();
    let server_addr_2 = random_ipv6_addr();

    let (
        server,
        client,
        old_client_sender_dropped,
        old_client_receiver_dropped,
        old_server_sender_dropped,
        old_server_receiver_dropped,
    ) = setup_tracked_server_and_tracked_client_with_addrs_v2(client_addr_1, server_addr_1);
    let server = Arc::new(server);
    let client = Arc::new(client);

    assert!(
        !old_client_sender_dropped.load(Ordering::SeqCst),
        "Initial client sender should not be dropped"
    );
    assert!(
        !old_client_receiver_dropped.load(Ordering::SeqCst),
        "Initial client receiver should not be dropped"
    );
    assert!(
        !old_server_sender_dropped.load(Ordering::SeqCst),
        "Initial server sender should not be dropped"
    );
    assert!(
        !old_server_receiver_dropped.load(Ordering::SeqCst),
        "Initial server receiver should not be dropped"
    );

    let client_clone = client.clone();
    let client_connect_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();
    });

    let server_clone = server.clone();
    let server_conn_task = tokio::spawn(async move {
        match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
            _ => panic!("Expected OnPeerConnected"),
        }
    });

    let peer_connection = server_conn_task.await.unwrap();
    client_connect_task.await.unwrap();

    // 1. Send an HTTP request over Path 1 before migration.
    let peer_conn = Arc::new(peer_connection);
    let peer_conn_clone = peer_conn.clone();
    let server_req1_task = tokio::spawn(async move {
        match peer_conn_clone.next_event().await {
            Some(PeerConnectionEvent::Request { request, responder }) => {
                assert_eq!(request.uri, "/before-migration");
                responder
                    .respond(HttpResponse {
                        status: 200,
                        headers: crate::Headers::new(),
                        body: Some(Content::Bytes(b"response-1".to_vec())),
                    })
                    .await
                    .unwrap();
            }
            _ => panic!("Expected Request before migration"),
        }
    });

    let response1 = client
        .send_request(HttpRequest {
            method: Method::Get,
            uri: "/before-migration".to_string(),
            headers: crate::Headers::new(),
            body: None,
        })
        .await
        .unwrap();
    assert_eq!(response1.status, 200);
    server_req1_task.await.unwrap();

    // 2. Setup Socket Pair 2 with distinct random IPv6 addresses.
    let (client2_tx, server2_rx) = mpsc::channel(100);
    let (server2_tx, client2_rx) = mpsc::channel(100);

    let server_sender_2 = Box::new(MockPacketSender {
        peers: HashMap::from([(client_addr_2, server2_tx)]),
        source_addr: server_addr_2,
    });
    let server_receiver_2 = Box::new(MockPacketReceiver::new(server2_rx));

    let client_sender_2 = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr_2, client2_tx)]),
        source_addr: client_addr_2,
    });
    let client_receiver_2 = Box::new(MockPacketReceiver::new(client2_rx));

    // Register new packet I/O on server
    server.add_packet_io(server_sender_2, server_receiver_2, server_addr_2).await.unwrap();

    // Server waits for PathEvent::PeerMigrated
    let peer_conn_clone = peer_conn.clone();
    let server_migrate_task = tokio::spawn(async move {
        match peer_conn_clone.next_event().await {
            Some(PeerConnectionEvent::PathEvent(PathEvent::PeerMigrated {
                local_addr,
                peer_addr,
            })) => {
                assert_eq!(local_addr, server_addr_2);
                assert_eq!(peer_addr, client_addr_2);
            }
            _ => panic!("Expected PeerMigrated"),
        }
    });

    // Client initiates path migration
    let migration_result =
        client.migrate_path(client_sender_2, client_receiver_2, client_addr_2, server_addr_2).await;
    assert!(migration_result.is_ok(), "Path migration failed: {migration_result:?}");

    server_migrate_task.await.unwrap();

    // Old client sender should be dropped immediately after migration switch.
    assert!(
        old_client_sender_dropped.load(Ordering::SeqCst),
        "Old client packet sender should be dropped immediately after migration"
    );

    // 3. Server removes old Path 1 packet I/O.
    server.remove_packet_io(server_addr_1).await.unwrap();

    // Since connection migrated to Path 2, active connections on Path 1 is 0,
    // so server-side Path 1 handles should be dropped.
    timeout(Duration::from_secs(1), async {
        while !old_server_sender_dropped.load(Ordering::SeqCst)
            || !old_server_receiver_dropped.load(Ordering::SeqCst)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Old server packet IO must be dropped after remove_packet_io");

    assert!(
        old_server_sender_dropped.load(Ordering::SeqCst),
        "Old server packet sender must be dropped after remove_packet_io"
    );
    assert!(
        old_server_receiver_dropped.load(Ordering::SeqCst),
        "Old server packet receiver must be dropped after remove_packet_io"
    );

    // 4. Send an HTTP request over Path 2 after migration.
    let peer_conn_clone = peer_conn.clone();
    let server_req2_task = tokio::spawn(async move {
        match peer_conn_clone.next_event().await {
            Some(PeerConnectionEvent::Request { request, responder }) => {
                assert_eq!(request.uri, "/after-migration");
                responder
                    .respond(HttpResponse {
                        status: 200,
                        headers: crate::Headers::new(),
                        body: Some(Content::Bytes(b"response-2".to_vec())),
                    })
                    .await
                    .unwrap();
            }
            _ => panic!("Expected Request after migration"),
        }
    });

    let response2 = client
        .send_request(HttpRequest {
            method: Method::Get,
            uri: "/after-migration".to_string(),
            headers: crate::Headers::new(),
            body: None,
        })
        .await
        .unwrap();
    assert_eq!(response2.status, 200);
    server_req2_task.await.unwrap();

    // 5. Verify old client path receiver is finally dropped after client draining period.
    timeout(Duration::from_secs(2), async {
        while !old_client_receiver_dropped.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Old client packet receiver should be dropped finally after draining period");

    assert!(
        old_client_receiver_dropped.load(Ordering::SeqCst),
        "Old client path receiver must be dropped finally"
    );
}

#[tokio::test]
async fn test_client_path_migration_failure_fallback() {
    init_logger();

    let client_addr_1 = random_ipv6_addr();
    let server_addr_1 = random_ipv6_addr();
    let dead_client_addr = random_ipv6_addr();
    let dead_server_addr = random_ipv6_addr();

    let (server, client) = setup_server_and_client_with_addrs_v2(client_addr_1, server_addr_1);
    let server = Arc::new(server);
    let client = Arc::new(client);

    let client_clone = client.clone();
    tokio::spawn(async move {
        client_clone.connect().await.unwrap();
    });

    let peer_connection = match server.next_event().await {
        Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
        _ => panic!("Expected OnPeerConnected"),
    };
    let peer_conn = Arc::new(peer_connection);

    // Setup an unreachable mock socket pair on client
    let (_dead_tx, dead_rx) = mpsc::channel(10);
    let (dead_client_sender_notifier, dead_client_sender_dropped) = DropNotifier::new();
    let (dead_client_receiver_notifier, dead_client_receiver_dropped) = DropNotifier::new();

    let dead_client_sender = Box::new(TrackedPacketSender {
        inner: MockPacketSender { peers: HashMap::new(), source_addr: dead_client_addr },
        _drop_notifier: dead_client_sender_notifier,
    });
    let dead_client_receiver = Box::new(TrackedPacketReceiver {
        inner: MockPacketReceiver::new(dead_rx),
        _drop_notifier: dead_client_receiver_notifier,
    });

    // Also register candidate dead socket on server with tracked drop notifiers
    let (dead_server_tx, _dead_server_rx) = mpsc::channel(10);
    let (dead_server_sender_notifier, dead_server_sender_dropped) = DropNotifier::new();
    let (dead_server_receiver_notifier, dead_server_receiver_dropped) = DropNotifier::new();

    let dead_server_sender = Box::new(TrackedPacketSender {
        inner: MockPacketSender {
            peers: HashMap::from([(dead_client_addr, dead_server_tx)]),
            source_addr: dead_server_addr,
        },
        _drop_notifier: dead_server_sender_notifier,
    });
    let dead_server_receiver = Box::new(TrackedPacketReceiver {
        inner: MockPacketReceiver::new(_dead_server_rx),
        _drop_notifier: dead_server_receiver_notifier,
    });

    server.add_packet_io(dead_server_sender, dead_server_receiver, dead_server_addr).await.unwrap();

    assert!(
        !dead_client_sender_dropped.load(Ordering::SeqCst),
        "Candidate client sender should not be dropped before migration"
    );
    assert!(
        !dead_client_receiver_dropped.load(Ordering::SeqCst),
        "Candidate client receiver should not be dropped before migration"
    );
    assert!(
        !dead_server_sender_dropped.load(Ordering::SeqCst),
        "Candidate server sender should not be dropped before migration"
    );
    assert!(
        !dead_server_receiver_dropped.load(Ordering::SeqCst),
        "Candidate server receiver should not be dropped before migration"
    );

    // Client attempts migration to unreachable path
    let res = client
        .migrate_path(dead_client_sender, dead_client_receiver, dead_client_addr, dead_server_addr)
        .await;
    assert!(res.is_err(), "Expected migration to fail on unreachable path");

    // Client drops candidate sender and receiver on failure
    assert!(
        dead_client_sender_dropped.load(Ordering::SeqCst),
        "New candidate client sender must be dropped after migration failure"
    );
    assert!(
        dead_client_receiver_dropped.load(Ordering::SeqCst),
        "New candidate client receiver must be dropped after migration failure"
    );

    // Server removes candidate dead socket
    server.remove_packet_io(dead_server_addr).await.unwrap();
    timeout(Duration::from_secs(1), async {
        while !dead_server_sender_dropped.load(Ordering::SeqCst)
            || !dead_server_receiver_dropped.load(Ordering::SeqCst)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Candidate server IO must be dropped after remove_packet_io");

    assert!(
        dead_server_sender_dropped.load(Ordering::SeqCst),
        "Candidate server sender must be dropped after remove_packet_io"
    );
    assert!(
        dead_server_receiver_dropped.load(Ordering::SeqCst),
        "Candidate server receiver must be dropped after remove_packet_io"
    );

    // Verify existing path 1 is still operational
    let peer_conn_clone = peer_conn.clone();
    let server_task = tokio::spawn(async move {
        match peer_conn_clone.next_event().await {
            Some(PeerConnectionEvent::Request { request, responder }) => {
                assert_eq!(request.uri, "/still-alive");
                responder
                    .respond(HttpResponse {
                        status: 200,
                        headers: crate::Headers::new(),
                        body: Some(Content::Bytes(b"ok".to_vec())),
                    })
                    .await
                    .unwrap();
            }
            _ => panic!("Expected Request"),
        }
    });

    let response = client
        .send_request(HttpRequest {
            method: Method::Get,
            uri: "/still-alive".to_string(),
            headers: crate::Headers::new(),
            body: None,
        })
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_server_multi_client_independent_migration() {
    init_logger();

    let client1_addr = random_ipv6_addr();
    let client2_addr = random_ipv6_addr();
    let server_addr = random_ipv6_addr();

    let client1_addr_2 = random_ipv6_addr();
    let server_addr_2 = random_ipv6_addr();

    let (server_tx, client1_rx) = mpsc::channel(100);
    let (server_tx2, client2_rx) = mpsc::channel(100);
    let (clients_to_server_tx, server_rx) = mpsc::channel(100);

    let (server_sender_notifier, server_sender_dropped) = DropNotifier::new();
    let (server_receiver_notifier, server_receiver_dropped) = DropNotifier::new();

    let server_sender = Box::new(TrackedPacketSender {
        inner: MockPacketSender {
            peers: HashMap::from([(client1_addr, server_tx), (client2_addr, server_tx2)]),
            source_addr: server_addr,
        },
        _drop_notifier: server_sender_notifier,
    });
    let server_receiver = Box::new(TrackedPacketReceiver {
        inner: MockPacketReceiver::new(server_rx),
        _drop_notifier: server_receiver_notifier,
    });

    let client1_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, clients_to_server_tx.clone())]),
        source_addr: client1_addr,
    });
    let client1_receiver = Box::new(MockPacketReceiver::new(client1_rx));

    let client2_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr, clients_to_server_tx)]),
        source_addr: client2_addr,
    });
    let client2_receiver = Box::new(MockPacketReceiver::new(client2_rx));

    let server = crate::v2::new_server_with_packet_io(
        server_sender,
        server_receiver,
        server_addr,
        AuthMode::Unauthenticated,
    )
    .unwrap();
    let client1 = crate::v2::new_client_with_packet_io(
        client1_sender,
        client1_receiver,
        client1_addr,
        server_addr,
        AuthMode::Unauthenticated,
    )
    .unwrap();
    let client2 = crate::v2::new_client_with_packet_io(
        client2_sender,
        client2_receiver,
        client2_addr,
        server_addr,
        AuthMode::Unauthenticated,
    )
    .unwrap();

    let server = Arc::new(server);
    let client1 = Arc::new(client1);
    let client2 = Arc::new(client2);

    let c1 = client1.clone();
    tokio::spawn(async move {
        c1.connect().await.unwrap();
    });
    let c2 = client2.clone();
    tokio::spawn(async move {
        c2.connect().await.unwrap();
    });

    let mut peer_conns = HashMap::new();
    for _ in 0..2 {
        if let Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) =
            server.next_event().await
        {
            peer_conns.insert(peer_connection.peer_info().addr, Arc::new(peer_connection));
        }
    }

    let peer1 = peer_conns.remove(&client1_addr).unwrap();
    let peer2 = peer_conns.remove(&client2_addr).unwrap();

    // Register Path 2 on the server
    let (c1_mig_tx, s_mig_rx) = mpsc::channel(100);
    let (s_mig_tx, c1_mig_rx) = mpsc::channel(100);

    let server_sender_2 = Box::new(MockPacketSender {
        peers: HashMap::from([(client1_addr_2, s_mig_tx)]),
        source_addr: server_addr_2,
    });
    let server_receiver_2 = Box::new(MockPacketReceiver::new(s_mig_rx));

    let client1_sender_2 = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr_2, c1_mig_tx)]),
        source_addr: client1_addr_2,
    });
    let client1_receiver_2 = Box::new(MockPacketReceiver::new(c1_mig_rx));

    server.add_packet_io(server_sender_2, server_receiver_2, server_addr_2).await.unwrap();

    // Migrate client 1 to path 2
    let peer1_clone = peer1.clone();
    let server_migrate_task = tokio::spawn(async move {
        match peer1_clone.next_event().await {
            Some(PeerConnectionEvent::PathEvent(PathEvent::PeerMigrated {
                local_addr,
                peer_addr,
            })) => {
                assert_eq!(local_addr, server_addr_2);
                assert_eq!(peer_addr, client1_addr_2);
            }
            _ => panic!("Expected PeerMigrated on peer1"),
        }
    });

    client1
        .migrate_path(client1_sender_2, client1_receiver_2, client1_addr_2, server_addr_2)
        .await
        .unwrap();
    server_migrate_task.await.unwrap();

    // Server marks Path 1 as draining
    server.remove_packet_io(server_addr).await.unwrap();

    // Server should NOT drop Path 1 yet, because Client 2 is still actively connected on Path 1!
    assert!(
        !server_sender_dropped.load(Ordering::SeqCst),
        "Server sender 1 must not be dropped while client 2 is active"
    );
    assert!(
        !server_receiver_dropped.load(Ordering::SeqCst),
        "Server receiver 1 must not be dropped while client 2 is active"
    );

    // Verify client 1 (migrated to path 2) and client 2 (still on draining path 1) both work simultaneously
    let p1 = peer1.clone();
    let s1_task = tokio::spawn(async move {
        if let Some(PeerConnectionEvent::Request { responder, .. }) = p1.next_event().await {
            responder
                .respond(HttpResponse {
                    status: 200,
                    headers: crate::Headers::new(),
                    body: Some(Content::Bytes(b"c1-ok".to_vec())),
                })
                .await
                .unwrap();
        }
    });

    let p2 = peer2.clone();
    let s2_task = tokio::spawn(async move {
        if let Some(PeerConnectionEvent::Request { responder, .. }) = p2.next_event().await {
            responder
                .respond(HttpResponse {
                    status: 200,
                    headers: crate::Headers::new(),
                    body: Some(Content::Bytes(b"c2-ok".to_vec())),
                })
                .await
                .unwrap();
        }
    });

    let r1 = client1
        .send_request(HttpRequest {
            method: Method::Get,
            uri: "/c1".to_string(),
            headers: crate::Headers::new(),
            body: None,
        })
        .await
        .unwrap();
    assert_eq!(r1.status, 200);

    let r2 = client2
        .send_request(HttpRequest {
            method: Method::Get,
            uri: "/c2".to_string(),
            headers: crate::Headers::new(),
            body: None,
        })
        .await
        .unwrap();
    assert_eq!(r2.status, 200);

    s1_task.await.unwrap();
    s2_task.await.unwrap();

    // Now Client 2 closes/disconnects
    let c2_disconnect_server_task = tokio::spawn(async move {
        match server.next_event().await {
            Some(Http3ServerEvent::OnPeerDisconnected { peer_info, .. }) => {
                assert_eq!(peer_info.addr, client2_addr);
            }
            _ => panic!("Expected OnPeerDisconnected for client 2"),
        }
    });

    client2.close(None).await.unwrap();
    c2_disconnect_server_task.await.unwrap();

    // Once Client 2 disconnected, active connections on Path 1 reached 0,
    // so Server Path 1 handles must now be dropped automatically!
    timeout(Duration::from_secs(1), async {
        while !server_sender_dropped.load(Ordering::SeqCst)
            || !server_receiver_dropped.load(Ordering::SeqCst)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Server path 1 IO must be dropped after all clients on it depart");

    assert!(
        server_sender_dropped.load(Ordering::SeqCst),
        "Server sender 1 must be dropped after all clients on it depart"
    );
    assert!(
        server_receiver_dropped.load(Ordering::SeqCst),
        "Server receiver 1 must be dropped after all clients on it depart"
    );
}

#[tokio::test]
async fn test_migration_to_draining_socket_rejected() {
    init_logger();

    let client_addr_1 = random_ipv6_addr();
    let server_addr_1 = random_ipv6_addr();
    let client_addr_2 = random_ipv6_addr();
    let server_addr_2 = random_ipv6_addr();
    let client1_migrated_addr = random_ipv6_addr();

    // 1. Setup Client 1 and Server Socket 1
    let (server, client1) = setup_server_and_client_with_addrs_v2(client_addr_1, server_addr_1);
    let server = Arc::new(server);
    let client1 = Arc::new(client1);

    let client1_clone = client1.clone();
    tokio::spawn(async move {
        client1_clone.connect().await.unwrap();
    });

    let peer_conn1 = match server.next_event().await {
        Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
        _ => panic!("Expected OnPeerConnected for client 1"),
    };
    let _peer_conn1 = Arc::new(peer_conn1);

    // 2. Setup Client 2 and Server Socket 2
    let (server2_input_tx, server2_input_rx) = mpsc::channel(100);
    let (client2_input_tx, client2_input_rx) = mpsc::channel(100);
    let (client1_migrated_input_tx, client1_migrated_input_rx) = mpsc::channel(100);

    let server_sender_2 = Box::new(MockPacketSender {
        peers: HashMap::from([
            (client_addr_2, client2_input_tx),
            (client1_migrated_addr, client1_migrated_input_tx),
        ]),
        source_addr: server_addr_2,
    });
    let server_receiver_2 = Box::new(MockPacketReceiver::new(server2_input_rx));

    let client_sender_2 = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr_2, server2_input_tx.clone())]),
        source_addr: client_addr_2,
    });
    let client_receiver_2 = Box::new(MockPacketReceiver::new(client2_input_rx));

    server.add_packet_io(server_sender_2, server_receiver_2, server_addr_2).await.unwrap();

    let client2 = Arc::new(
        QuicheHttp3Client::new(
            client_sender_2,
            client_receiver_2,
            client_addr_2,
            server_addr_2,
            AuthMode::Unauthenticated,
        )
        .unwrap(),
    );

    let client2_clone = client2.clone();
    tokio::spawn(async move {
        client2_clone.connect().await.unwrap();
    });

    let peer_conn2 = match server.next_event().await {
        Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) => peer_connection,
        _ => panic!("Expected OnPeerConnected for client 2"),
    };
    let _peer_conn2 = Arc::new(peer_conn2);

    // 3. Mark Socket 2 as draining. It has client 2 active, so it remains in server.
    server.remove_packet_io(server_addr_2).await.unwrap();

    // 4. Try to migrate Client 1 to Socket 2.
    let client1_migrated_sender = Box::new(MockPacketSender {
        peers: HashMap::from([(server_addr_2, server2_input_tx.clone())]),
        source_addr: client1_migrated_addr,
    });
    let client1_migrated_receiver = Box::new(MockPacketReceiver::new(client1_migrated_input_rx));

    let migration_result = client1
        .migrate_path(
            client1_migrated_sender,
            client1_migrated_receiver,
            client1_migrated_addr,
            server_addr_2,
        )
        .await;

    // This should FAIL because Socket 2 is draining.
    assert!(migration_result.is_err(), "Migration to draining socket should fail");
}
