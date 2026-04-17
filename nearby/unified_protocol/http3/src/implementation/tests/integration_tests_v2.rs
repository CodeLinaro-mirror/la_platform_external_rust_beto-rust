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

use crate::{new_client, new_client_with_socket, new_server, new_server_with_socket};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::time::{timeout, Duration};

// TODO: Fix the test on macOS.
#[tokio::test]
#[ignore]
async fn test_handshake_with_socket_address() {
    use crate::api::Http3ServerEvent;

    let server_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 9005);
    let server = new_server(server_addr, crate::AuthMode::Unauthenticated).await.unwrap();
    let client = new_client(server_addr, None, crate::AuthMode::Unauthenticated).await.unwrap();

    let client = Arc::new(client);
    let client_clone = client.clone();
    tokio::spawn(async move {
        let _ = timeout(Duration::from_secs(1), client_clone.connect()).await.unwrap().unwrap();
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
    use crate::api::Http3ServerEvent;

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
        let _ = timeout(Duration::from_secs(1), client_clone.connect()).await.unwrap().unwrap();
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
    use crate::api::Http3ServerEvent;

    let (server, client) = setup_server_and_client();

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
        let _ = timeout(Duration::from_secs(1), client_clone.connect()).await.unwrap().unwrap();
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
    use crate::api::{
        Content, Http3ClientEvent, Http3ServerEvent, HttpRequest, HttpResponse, Method,
        PeerConnectionEvent,
    };
    use std::sync::Arc;

    let (server, client) = setup_server_and_client();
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
                    headers: crate::api::Headers::new(),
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
        let _ = client_clone.connect().await.unwrap();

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
            headers: crate::api::Headers::new(),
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
    use crate::api::{
        Content, Http3ClientEvent, Http3ServerEvent, HttpRequest, HttpResponse, Method,
        PeerConnectionEvent,
    };
    use std::sync::Arc;

    let (server, client) = setup_server_and_client();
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
                    headers: crate::api::Headers::new(),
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
        let _ = client_clone.connect().await.unwrap();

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
            headers: crate::api::Headers::new(),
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
    use crate::api::{
        Content, Http3ClientEvent, Http3ServerEvent, HttpRequest, HttpResponse, Method,
        PeerConnectionEvent,
    };
    use std::sync::Arc;

    let (server, client) = setup_server_and_client();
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
                        headers: crate::api::Headers::new(),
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
                        headers: crate::api::Headers::new(),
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
        let _ = client_clone.connect().await.unwrap();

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
            headers: crate::api::Headers::new(),
            body: None,
        };

        // Second Request
        let req2_body = b"Hello from client post".to_vec();
        let req2 = HttpRequest {
            method: Method::Post,
            uri: "/req2_post".to_string(),
            headers: crate::api::Headers::new(),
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
    use crate::api::{Http3ClientEvent, Http3ServerEvent};

    let (server, client) = setup_server_and_client();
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
        let _ = timeout(Duration::from_secs(1), client_clone.connect()).await.unwrap().unwrap();
    });

    let server_event = server_task.await.unwrap();
    match server_event {
        Http3ServerEvent::OnPeerConnected { peer_connection: _, .. } => {}
        _ => panic!("Expected OnPeerConnected"),
    }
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
    use crate::api::{Http3ClientEvent, Http3ServerEvent};

    let (server, client1, client2) = setup_server_and_two_clients();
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
        let _ = timeout(Duration::from_secs(1), client1_clone.connect()).await.unwrap().unwrap();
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
        let _ = timeout(Duration::from_secs(1), client2_clone.connect()).await.unwrap().unwrap();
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
    use crate::api::{
        Content, Http3ClientEvent, Http3ServerEvent, HttpRequest, HttpResponse, Method,
        PeerConnectionEvent,
    };
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::AsyncReadExt;

    let (server, client) = setup_server_and_client();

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
                                crate::api::ProgressReader::new(server_body_reader, move |n| {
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
                    if body_handle.is_some() {
                        break;
                    }
                }
            }
        }

        if let Some(handle) = body_handle {
            handle.await.unwrap();
        }

        if let Some(responder) = responder_opt {
            let response =
                HttpResponse { status: 200, headers: crate::api::Headers::new(), body: None };
            responder.respond(response).await.unwrap();
        }

        assert!(ctrl_msg_received, "Did not receive control message");
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        let _ = client_clone.connect().await.unwrap();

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

        let progress_reader = crate::api::ProgressReader::new(reader, move |n| {
            progress_clone.store(n, Ordering::SeqCst);
        });

        let request = HttpRequest {
            method: Method::Post,
            uri: "/upload_progress".to_string(),
            headers: crate::api::Headers::new(),
            body: Some(Content::File(crate::api::BodyReader(Box::pin(progress_reader)))),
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
    use crate::api::{
        Content, Http3ClientEvent, Http3ServerEvent, HttpRequest, HttpResponse, Method,
        PeerConnectionEvent,
    };
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::AsyncReadExt;

    let (server, client) = setup_server_and_client();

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

                let progress_reader = crate::api::ProgressReader::new(reader, move |n| {
                    server_progress_clone.store(n, Ordering::SeqCst);
                });

                let response = HttpResponse {
                    status: 200,
                    headers: crate::api::Headers::new(),
                    body: Some(Content::File(crate::api::BodyReader(Box::pin(progress_reader)))),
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
        let _ = client_clone.connect().await.unwrap();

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
            headers: crate::api::Headers::new(),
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
                    crate::api::ProgressReader::new(client_body_reader, move |n| {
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
    use crate::api::{
        Content, Http3ClientEvent, Http3ServerEvent, HttpRequest, HttpResponse, Method,
        PeerConnectionEvent,
    };
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::AsyncReadExt;

    let (server, client) = setup_server_and_client();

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
                        headers: crate::api::Headers::new(),
                        body: Some(Content::Bytes(b"Normal response".to_vec())),
                    };
                    responder.respond(response).await.unwrap();

                    // Now respond to the long-polling request
                    if let Some(lp1) = lp1_responder.take() {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let response_lp1 = HttpResponse {
                            status: 408,
                            headers: crate::api::Headers::new(),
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
        let _ = client_clone.connect().await.unwrap();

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
            headers: crate::api::Headers::new(),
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
            headers: crate::api::Headers::new(),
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
            headers: crate::api::Headers::new(),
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
    use crate::api::{
        Content, Http3ClientEvent, Http3ServerEvent, HttpRequest, HttpResponse, Method,
        PeerConnectionEvent,
    };
    use std::sync::Arc;
    use tokio::io::AsyncReadExt;

    let (server, client) = setup_server_and_client();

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
                    headers: crate::api::Headers::new(),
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
        let _ = client_clone.connect().await.unwrap();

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
            headers: crate::api::Headers::new(),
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
    use crate::api::{
        Content, Http3ClientEvent, Http3ServerEvent, HttpRequest, HttpResponse, Method,
        PeerConnectionEvent,
    };
    use std::sync::Arc;
    use tokio::io::AsyncReadExt;

    let (server, client) = setup_server_and_client();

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
                    headers: crate::api::Headers::new(),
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
        let _ = client_clone.connect().await.unwrap();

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
            headers: crate::api::Headers::new(),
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
    use crate::api::{Http3Error, HttpRequest, Method};

    let (_server, client) = setup_server_and_client();

    let request = HttpRequest {
        method: Method::Connect,
        uri: "/any".to_string(),
        headers: crate::api::Headers::new(),
        body: None,
    };

    let result = client.send_request(request).await;
    assert!(result.is_err());
    assert!(matches!(result.unwrap_err(), Http3Error::InvalidRequest(_)));
}

#[tokio::test]
async fn test_control_message_coalescing() {
    use crate::api::{Http3ServerEvent, PeerConnectionEvent};
    use std::sync::Arc;

    let (server, client) = setup_server_and_client();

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
        let _ = client_clone.connect().await.unwrap();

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
    use crate::api::{Http3ServerEvent, PeerConnectionEvent};
    use std::sync::Arc;

    let (server, client) = setup_server_and_client();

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
        let _ = client_clone.connect().await.unwrap();

        client_clone.send_control_message(&big_msg).await.unwrap();
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_control_message_interleaved() {
    use crate::api::{Http3ServerEvent, PeerConnectionEvent};
    use std::sync::Arc;

    let (server, client) = setup_server_and_client();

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
        let _ = client_clone.connect().await.unwrap();

        client_clone.send_control_message(&big_msg).await.unwrap();
        client_clone.send_control_message(&small_msg).await.unwrap();
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}

#[tokio::test]
async fn test_client_send_control_message_too_large() {
    use crate::api::Http3Error;

    let (_server, client) = setup_server_and_client();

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
    use crate::api::{Http3Error, Http3ServerEvent};
    use std::sync::Arc;

    let (server, client) = setup_server_and_client();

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
        let _ = client_clone.connect().await.unwrap();
    });

    client_task.await.unwrap();
    server_task.await.unwrap();
}
#[tokio::test]
async fn test_client_request_queueing_max_streams() {
    use crate::api::{
        Http3ClientEvent, Http3ServerEvent, HttpRequest, HttpResponse, Method, PeerConnectionEvent,
    };
    use std::sync::Arc;

    let (server, client) = setup_server_and_client();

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
                    HttpResponse { status: 200, headers: crate::api::Headers::new(), body: None };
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
        let _ = client_clone.connect().await.unwrap();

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
                headers: crate::api::Headers::new(),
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

#[tokio::test]
async fn test_handshake_unauthenticated_exports_tls_keying_material_v2() {
    use crate::api::Http3ServerEvent;
    use std::sync::Arc;

    let server_auth = crate::AuthMode::Unauthenticated;
    let client_auth = crate::AuthMode::Unauthenticated;

    let (server, client) = setup_server_and_client_with_auth(server_auth, client_auth);

    let server = Arc::new(server);
    let server_clone = server.clone();

    let server_task = tokio::spawn(async move {
        match server_clone.next_event().await {
            Some(Http3ServerEvent::OnPeerConnected { peer_connection }) => {
                peer_connection.export_tls_keying_material(32, "DDP_PinBinder").await.unwrap()
            }
            _ => panic!("Expected OnPeerConnected"),
        }
    });

    let client = Arc::new(client);
    let client_clone = client.clone();

    let client_task = tokio::spawn(async move {
        client_clone.connect().await.unwrap();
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
    use crate::api::Http3Error;
    let (server, client) = setup_server_and_client();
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
async fn test_client_connect_failure_by_close() {
    use crate::api::Http3Error;
    let (server, client) = setup_server_and_client();
    let client = Arc::new(client);
    let client_clone = client.clone();

    // Pump server events so it doesn't drop the channel
    let _server_task = tokio::spawn(async move { while server.next_event().await.is_some() {} });

    let connect_task = tokio::spawn(async move { client_clone.connect().await });

    // We yield a tiny bit so the worker is spawned but likely hasn't finished the full QUIC handshake.
    // If it *has* finished, close() still terminates the worker loop cleanly.
    tokio::time::sleep(Duration::from_millis(10)).await;

    // Explicitly cancel/close the client while it's connecting
    let _ = client.close(Some(b"cancel")).await;

    // The connect task should exit. If the handshake hadn't completed, it returns an error.
    let res = connect_task.await.unwrap();
    // In CI this is a race between Quiche handshake completing in 10ms vs close().
    // We just want to ensure it doesn't deadlock or panic. If it finishes first, it's Ok.
    if let Err(e) = res {
        assert!(matches!(e, Http3Error::ConnectError(_) | Http3Error::ProtocolSpecificError(_)));
    }
}
