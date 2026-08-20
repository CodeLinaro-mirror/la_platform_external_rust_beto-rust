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

#![allow(unused_results, clippy::unwrap_used, clippy::panic, clippy::expect_used)]

use crate::implementation::{
    test_certs, MAX_CONCURRENT_STREAM_SIZE, QUICHE_IDLE_TIMEOUT_MS,
    QUICHE_MAX_INCOMING_BUFFER_SIZE, QUICHE_UDP_PAYLOAD_SIZE, STREAM_CHUNK_SIZE,
    UDP_RECV_BUFFER_SIZE,
};
use crate::{
    AuthMode, BodyReader, Content, Headers, HttpRequest, HttpResponse, Method, ProgressReader,
};
use std::io::Write;
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::net::UdpSocket;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Upload,
    Download,
}

pub(crate) fn create_base_quiche_config() -> quiche::Config {
    let mut config = quiche::Config::new(quiche::PROTOCOL_VERSION).unwrap();
    config.set_application_protos(quiche::h3::APPLICATION_PROTOCOL).unwrap();
    config.set_max_idle_timeout(QUICHE_IDLE_TIMEOUT_MS);
    config.set_max_recv_udp_payload_size(QUICHE_UDP_PAYLOAD_SIZE);
    config.set_max_send_udp_payload_size(QUICHE_UDP_PAYLOAD_SIZE);
    config.set_initial_max_data(QUICHE_MAX_INCOMING_BUFFER_SIZE);
    config.set_initial_max_stream_data_bidi_local(QUICHE_MAX_INCOMING_BUFFER_SIZE);
    config.set_initial_max_stream_data_bidi_remote(QUICHE_MAX_INCOMING_BUFFER_SIZE);
    config.set_initial_max_stream_data_uni(QUICHE_MAX_INCOMING_BUFFER_SIZE);
    config.set_initial_max_streams_bidi(MAX_CONCURRENT_STREAM_SIZE);
    config.set_initial_max_streams_uni(MAX_CONCURRENT_STREAM_SIZE);
    config.set_disable_active_migration(true);
    config
}

fn calculate_mbps(size_bytes: u64, duration: std::time::Duration) -> f64 {
    let throughput = (size_bytes as f64) / duration.as_secs_f64();
    throughput * 8.0 / 1_000_000.0
}

// To ensure accurate throughput measurements, client and server endpoints are run in separate
// OS threads, each with its own single-threaded (current_thread) Tokio runtime.
// This strict isolation prevents user-space work-stealing and relies on the OS scheduler to
// manage CPU contention, exposing true protocol boundaries and scheduling latency.
fn build_current_thread_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Failed to build tokio runtime")
}

struct TestSockets {
    server_socket: UdpSocket,
    server_addr: std::net::SocketAddr,
    client_socket: UdpSocket,
    client_addr: std::net::SocketAddr,
}

fn setup_test_sockets(
    server_rt: &tokio::runtime::Runtime,
    client_rt: &tokio::runtime::Runtime,
) -> TestSockets {
    let (server_socket, server_addr) = server_rt.block_on(async {
        let server_socket =
            UdpSocket::bind("127.0.0.1:0").await.expect("Failed to bind server UDP socket");
        let server_addr = server_socket.local_addr().expect("Failed to get server local address");
        (server_socket, server_addr)
    });

    let (client_socket, client_addr) = client_rt.block_on(async {
        let client_socket =
            UdpSocket::bind("127.0.0.1:0").await.expect("Failed to bind client UDP socket");
        let client_addr = client_socket.local_addr().expect("Failed to get client local address");
        (client_socket, client_addr)
    });

    TestSockets { server_socket, server_addr, client_socket, client_addr }
}

async fn setup_quiche_server(
    server_socket: &UdpSocket,
    server_addr: std::net::SocketAddr,
) -> (quiche::Connection, quiche::h3::Connection) {
    let mut server_config = create_base_quiche_config();

    let mut cert_file = tempfile::Builder::new().suffix(".crt").tempfile().unwrap();
    cert_file.write_all(test_certs::TEST_SERVER_CERT.as_bytes()).unwrap();
    let cert_path = cert_file.path().to_str().unwrap();
    server_config.load_cert_chain_from_pem_file(cert_path).unwrap();

    let mut key_file = tempfile::Builder::new().suffix(".key").tempfile().unwrap();
    key_file.write_all(test_certs::TEST_SERVER_KEY.as_bytes()).unwrap();
    let key_path = key_file.path().to_str().unwrap();
    server_config.load_priv_key_from_pem_file(key_path).unwrap();

    server_config.enable_early_data();

    let mut server_quiche: Option<quiche::Connection> = None;
    let mut server_h3: Option<quiche::h3::Connection> = None;
    let mut buf = vec![0u8; UDP_RECV_BUFFER_SIZE];

    loop {
        let (len, from) = server_socket.recv_from(&mut buf).await.unwrap();
        let recv_info = quiche::RecvInfo { from, to: server_addr };
        if let Some(s_conn) = server_quiche.as_mut() {
            s_conn.recv(buf.get_mut(..len).unwrap(), recv_info).unwrap();
            if s_conn.is_established() && server_h3.is_none() {
                let h3_cfg = quiche::h3::Config::new().unwrap();
                server_h3 = Some(quiche::h3::Connection::with_transport(s_conn, &h3_cfg).unwrap());
                loop {
                    match s_conn.send(&mut buf) {
                        Ok((len, to_addr)) => {
                            server_socket
                                .send_to(buf.get(..len).unwrap(), to_addr.to)
                                .await
                                .unwrap();
                        }
                        Err(quiche::Error::Done) => break,
                        Err(e) => panic!("server quiche send error: {e:?}"),
                    }
                }
                break;
            }
        } else {
            let mut conn = quiche::accept(
                &quiche::ConnectionId::from_ref(&[0; 16]),
                None,
                server_addr,
                from,
                &mut server_config,
            )
            .unwrap();
            conn.recv(buf.get_mut(..len).unwrap(), recv_info).unwrap();
            server_quiche = Some(conn);
        }

        if let Some(s_conn) = server_quiche.as_mut() {
            loop {
                match s_conn.send(&mut buf) {
                    Ok((len, to_addr)) => {
                        server_socket.send_to(buf.get(..len).unwrap(), to_addr.to).await.unwrap();
                    }
                    Err(quiche::Error::Done) => break,
                    Err(e) => panic!("server quiche send error: {e:?}"),
                }
            }
        }
    }

    (server_quiche.unwrap(), server_h3.unwrap())
}

async fn setup_quiche_client(
    client_socket: &UdpSocket,
    client_addr: std::net::SocketAddr,
    server_addr: std::net::SocketAddr,
) -> (quiche::Connection, quiche::h3::Connection) {
    let mut client_config = create_base_quiche_config();
    client_config.verify_peer(false);

    let mut client_quiche = quiche::connect(
        Some(test_certs::TEST_SERVER_NAME),
        &quiche::ConnectionId::from_ref(&[0; 16]),
        client_addr,
        server_addr,
        &mut client_config,
    )
    .unwrap();

    let mut client_h3: Option<quiche::h3::Connection> = None;
    let mut buf = vec![0u8; UDP_RECV_BUFFER_SIZE];

    let (len, _) = client_quiche.send(&mut buf).unwrap();
    client_socket.send_to(buf.get(..len).unwrap(), server_addr).await.unwrap();

    loop {
        let (len, from) = client_socket.recv_from(&mut buf).await.unwrap();
        let recv_info = quiche::RecvInfo { from, to: client_addr };
        client_quiche.recv(buf.get_mut(..len).unwrap(), recv_info).unwrap();
        if client_quiche.is_established() && client_h3.is_none() {
            let h3_cfg = quiche::h3::Config::new().unwrap();
            client_h3 =
                Some(quiche::h3::Connection::with_transport(&mut client_quiche, &h3_cfg).unwrap());
            break;
        }

        if let Ok((len, _)) = client_quiche.send(&mut buf) {
            if len > 0 {
                client_socket.send_to(buf.get(..len).unwrap(), server_addr).await.unwrap();
            }
        }
    }

    (client_quiche, client_h3.unwrap())
}

fn run_http3_v2_throughput_test(size_bytes: u64, direction: Direction, name: &str) {
    use crate::v2::{Http3ClientEvent, Http3ServerEvent, PeerConnectionEvent};

    let server_rt = build_current_thread_runtime();
    let client_rt = build_current_thread_runtime();

    let TestSockets { server_socket, server_addr, client_socket, .. } =
        setup_test_sockets(&server_rt, &client_rt);

    let server_handle = std::thread::Builder::new()
        .name("h3-v2-server".to_string())
        .spawn(move || {
            server_rt.block_on(async move {
                let server = crate::v2::new_server_with_socket(
                    Arc::new(server_socket),
                    AuthMode::Unauthenticated,
                )
                .expect("Failed to create HTTP/3 server");

                let Some(Http3ServerEvent::OnPeerConnected { peer_connection, .. }) =
                    server.next_event().await
                else {
                    panic!("Expected OnPeerConnected");
                };

                let (done_tx, mut done_rx) = tokio::sync::oneshot::channel();
                let mut done_tx = Some(done_tx);

                let peer_conn_handle = tokio::spawn(async move {
                    let Some(PeerConnectionEvent::Request { mut request, responder }) =
                        peer_connection.next_event().await
                    else {
                        panic!("Expected Request");
                    };
                    let start = std::time::Instant::now();
                    match direction {
                        Direction::Upload => {
                            if let Some(Content::File(mut reader)) = request.body.take() {
                                let mut sink = tokio::io::sink();
                                let _ = tokio::io::copy(&mut reader, &mut sink)
                                    .await
                                    .expect("Failed to copy body to sink");
                            } else {
                                panic!("Expected File body");
                            }

                            let mbps = calculate_mbps(size_bytes, start.elapsed());
                            let response =
                                HttpResponse { status: 200, headers: Headers::new(), body: None };
                            responder.respond(response).await.expect("Failed to respond");
                            if let Some(tx) = done_tx.take() {
                                let _ = tx.send(mbps);
                            }
                        }
                        Direction::Download => {
                            assert_eq!(request.method, Method::Get);
                            let (tx, rx) = tokio::sync::oneshot::channel();
                            let mut tx = Some(tx);
                            let reader = tokio::io::repeat(0).take(size_bytes);
                            let progress_reader = ProgressReader::new(reader, move |read| {
                                if read >= size_bytes {
                                    if let Some(tx) = tx.take() {
                                        let _ = tx.send(());
                                    }
                                }
                            });

                            let response = HttpResponse {
                                status: 200,
                                headers: Headers::new(),
                                body: Some(Content::File(BodyReader(Box::pin(progress_reader)))),
                            };
                            responder.respond(response).await.expect("Failed to respond");
                            let _ = rx.await;
                            let mbps = calculate_mbps(size_bytes, start.elapsed());
                            if let Some(tx) = done_tx.take() {
                                let _ = tx.send(mbps);
                            }
                        }
                    }
                });

                let mut mbps = None;
                loop {
                    tokio::select! {
                        res = &mut done_rx, if mbps.is_none() => {
                            if let Ok(m) = res {
                                mbps = Some(m);
                            }
                        }
                        event = server.next_event() => {
                            match event {
                                Some(Http3ServerEvent::OnPeerDisconnected { .. }) => {
                                    break;
                                }
                                Some(_) => {}
                                None => {
                                    break;
                                }
                            }
                        }
                    }
                }
                let _ = peer_conn_handle.await;
                mbps.unwrap_or(0.0)
            })
        })
        .expect("Failed to spawn server thread");

    let client_handle = std::thread::Builder::new()
        .name("h3-v2-client".to_string())
        .spawn(move || {
            client_rt.block_on(async move {
                client_socket.connect(server_addr).await.expect("Failed to connect client socket");
                let client = Arc::new(
                    crate::v2::new_client_with_socket(
                        Arc::new(client_socket),
                        AuthMode::Unauthenticated,
                    )
                    .expect("Failed to create HTTP/3 client"),
                );

                client.connect().await.expect("Failed to connect client");

                let bg_client = client.clone();
                let bg_handle = tokio::spawn(async move {
                    while let Some(event) = bg_client.next_event().await {
                        if let Http3ClientEvent::OnDisconnected { .. } = event {
                            break;
                        }
                    }
                });

                let start = std::time::Instant::now();
                match direction {
                    Direction::Upload => {
                        let reader = tokio::io::repeat(0).take(size_bytes);
                        let request = HttpRequest {
                            method: Method::Post,
                            uri: "/upload".to_string(),
                            headers: Headers::new(),
                            body: Some(Content::File(BodyReader(Box::pin(reader)))),
                        };
                        let response =
                            client.send_request(request).await.expect("Failed to send request");
                        assert_eq!(response.status, 200);
                    }
                    Direction::Download => {
                        let request = HttpRequest {
                            method: Method::Get,
                            uri: "/download".to_string(),
                            headers: Headers::new(),
                            body: None,
                        };
                        let mut response =
                            client.send_request(request).await.expect("Failed to send request");
                        assert_eq!(response.status, 200);

                        if let Some(Content::File(mut reader)) = response.body.take() {
                            let mut sink = tokio::io::sink();
                            let _ = tokio::io::copy(&mut reader, &mut sink)
                                .await
                                .expect("Failed to copy body to sink");
                        } else {
                            panic!("Expected File body");
                        }
                    }
                }
                let mbps = calculate_mbps(size_bytes, start.elapsed());
                let _ = client.close(None).await;
                let _ = bg_handle.await;
                mbps
            })
        })
        .expect("Failed to spawn client thread");

    let s_mbps = server_handle.join().expect("Server thread panicked");
    let c_mbps = client_handle.join().expect("Client thread panicked");

    println!("{name} Throughput: Server {s_mbps:.2} Mbps, Client {c_mbps:.2} Mbps");
}

async fn spawn_quiche_server_task(
    server_socket: UdpSocket,
    server_addr: std::net::SocketAddr,
    size_bytes: u64,
    direction: Direction,
    mut client_done_rx: Option<tokio::sync::oneshot::Receiver<()>>,
) -> f64 {
    let (mut s_conn, mut server_h3) = setup_quiche_server(&server_socket, server_addr).await;
    let mut buf = vec![0u8; UDP_RECV_BUFFER_SIZE];

    let mut start = None;
    let mut recv_bytes = 0u64;
    let mut sent_bytes = 0u64;
    let mut recv_buf = vec![0u8; UDP_RECV_BUFFER_SIZE];
    let chunk_data = vec![0u8; STREAM_CHUNK_SIZE];
    let mut request_stream_id: Option<u64> = None;
    let mut response_sent_or_headers_recv = false;
    let mut fin_sent = false;

    loop {
        let mut progress = false;

        loop {
            match s_conn.send(&mut buf) {
                Ok((len, to_addr)) => {
                    server_socket.send_to(buf.get(..len).unwrap(), to_addr.to).await.unwrap();
                    progress = true;
                }
                Err(quiche::Error::Done) => break,
                Err(e) => panic!("server quiche send error: {e:?}"),
            }
        }

        match direction {
            Direction::Upload => {
                if response_sent_or_headers_recv {
                    break;
                }

                loop {
                    match server_h3.poll(&mut s_conn) {
                        Ok((s_id, quiche::h3::Event::Headers { .. })) => {
                            request_stream_id = Some(s_id);
                            start = Some(std::time::Instant::now());
                        }
                        Ok((s_id, quiche::h3::Event::Data)) => loop {
                            match server_h3.recv_body(&mut s_conn, s_id, &mut recv_buf) {
                                Ok(len) => {
                                    if len == 0 {
                                        break;
                                    }
                                    recv_bytes += len as u64;
                                    progress = true;
                                }
                                Err(quiche::h3::Error::Done) => break,
                                Err(e) => panic!("Server recv body error: {e:?}"),
                            }
                        },
                        Ok((_, _)) => {}
                        Err(quiche::h3::Error::Done) => break,
                        Err(e) => panic!("Server poll error: {e:?}"),
                    }
                }

                if recv_bytes >= size_bytes && !response_sent_or_headers_recv {
                    if let Some(s_id) = request_stream_id {
                        let headers = vec![quiche::h3::Header::new(b":status", b"200")];
                        match server_h3.send_response(&mut s_conn, s_id, &headers, true) {
                            Ok(_) => {
                                response_sent_or_headers_recv = true;
                                progress = true;
                            }
                            Err(quiche::h3::Error::Done) => {}
                            Err(e) => panic!("Server send response error: {e:?}"),
                        }
                    }
                }
            }
            Direction::Download => {
                if fin_sent
                    && match client_done_rx.as_mut().unwrap().try_recv() {
                        Ok(_) | Err(tokio::sync::oneshot::error::TryRecvError::Closed) => true,
                        Err(tokio::sync::oneshot::error::TryRecvError::Empty) => false,
                    }
                {
                    break;
                }

                if !response_sent_or_headers_recv {
                    loop {
                        match server_h3.poll(&mut s_conn) {
                            Ok((s_id, quiche::h3::Event::Headers { .. })) => {
                                request_stream_id = Some(s_id);
                                response_sent_or_headers_recv = true;
                                start = Some(std::time::Instant::now());
                                progress = true;
                                let headers = vec![quiche::h3::Header::new(b":status", b"200")];
                                server_h3
                                    .send_response(&mut s_conn, s_id, &headers, false)
                                    .unwrap();
                            }
                            Ok((_, _)) => {}
                            Err(quiche::h3::Error::Done) => break,
                            Err(e) => panic!("Server poll error: {e:?}"),
                        }
                    }
                }

                if response_sent_or_headers_recv {
                    let stream_id = request_stream_id.unwrap();
                    if sent_bytes < size_bytes {
                        let to_send =
                            std::cmp::min(chunk_data.len() as u64, size_bytes - sent_bytes);
                        match server_h3.send_body(
                            &mut s_conn,
                            stream_id,
                            chunk_data.get(..to_send as usize).unwrap(),
                            false,
                        ) {
                            Ok(sent) => {
                                sent_bytes += sent as u64;
                                progress = true;
                            }
                            Err(quiche::h3::Error::Done) => {}
                            Err(e) => panic!("Server send body error: {e:?}"),
                        }
                    } else if !fin_sent {
                        match server_h3.send_body(&mut s_conn, stream_id, &[], true) {
                            Ok(_) => {
                                fin_sent = true;
                                progress = true;
                            }
                            Err(quiche::h3::Error::Done) => {}
                            Err(e) => panic!("Server send FIN error: {e:?}"),
                        }
                    }
                }
            }
        }

        loop {
            match server_socket.try_recv_from(&mut buf) {
                Ok((len, from)) => {
                    let recv_info = quiche::RecvInfo { from, to: server_addr };
                    s_conn.recv(buf.get_mut(..len).unwrap(), recv_info).unwrap();
                    progress = true;
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("server try_recv_from error: {e:?}"),
            }
        }

        if !progress {
            match s_conn.timeout() {
                Some(timeout) => {
                    tokio::select! {
                        _ = tokio::time::sleep(timeout) => {
                            s_conn.on_timeout();
                        }
                        _ = server_socket.readable() => {}
                    }
                }
                None => {
                    let _ = server_socket.readable().await;
                }
            }
        }
    }

    calculate_mbps(size_bytes, start.unwrap().elapsed())
}

async fn spawn_quiche_client_task(
    client_socket: UdpSocket,
    client_addr: std::net::SocketAddr,
    server_addr: std::net::SocketAddr,
    size_bytes: u64,
    direction: Direction,
    client_done_tx: Option<tokio::sync::oneshot::Sender<()>>,
) -> f64 {
    let (mut client_quiche, mut client_h3) =
        setup_quiche_client(&client_socket, client_addr, server_addr).await;
    let mut buf = vec![0u8; UDP_RECV_BUFFER_SIZE];

    let method: &[u8] = match direction {
        Direction::Upload => b"POST",
        Direction::Download => b"GET",
    };
    let path: &[u8] = match direction {
        Direction::Upload => b"/upload",
        Direction::Download => b"/download",
    };
    let headers = vec![
        quiche::h3::Header::new(b":method", method),
        quiche::h3::Header::new(b":path", path),
        quiche::h3::Header::new(b":scheme", b"https"),
    ];

    let start = std::time::Instant::now();
    let stream_id = client_h3
        .send_request(&mut client_quiche, &headers, direction == Direction::Download)
        .unwrap();

    let mut sent_bytes = 0u64;
    let mut recv_bytes = 0u64;
    let mut fin_sent = false;
    let chunk_data = vec![0u8; STREAM_CHUNK_SIZE];
    let mut recv_buf = vec![0u8; UDP_RECV_BUFFER_SIZE];
    let mut response_received = false;

    loop {
        let mut progress = false;

        loop {
            match client_quiche.send(&mut buf) {
                Ok((len, _)) => {
                    client_socket.send_to(buf.get(..len).unwrap(), server_addr).await.unwrap();
                    progress = true;
                }
                Err(quiche::Error::Done) => break,
                Err(e) => panic!("client quiche send error: {e:?}"),
            }
        }

        match direction {
            Direction::Upload => {
                if sent_bytes < size_bytes {
                    let to_send = std::cmp::min(chunk_data.len() as u64, size_bytes - sent_bytes);
                    match client_h3.send_body(
                        &mut client_quiche,
                        stream_id,
                        chunk_data.get(..to_send as usize).unwrap(),
                        false,
                    ) {
                        Ok(sent) => {
                            sent_bytes += sent as u64;
                            progress = true;
                        }
                        Err(quiche::h3::Error::Done) => {}
                        Err(e) => panic!("Client send body error: {e:?}"),
                    }
                } else if !fin_sent {
                    match client_h3.send_body(&mut client_quiche, stream_id, &[], true) {
                        Ok(_) => {
                            fin_sent = true;
                            progress = true;
                        }
                        Err(quiche::h3::Error::Done) => {}
                        Err(e) => panic!("Client send FIN error: {e:?}"),
                    }
                }

                loop {
                    match client_h3.poll(&mut client_quiche) {
                        Ok((_s_id, quiche::h3::Event::Headers { .. })) => {
                            response_received = true;
                            progress = true;
                        }
                        Ok((_, _)) => {}
                        Err(quiche::h3::Error::Done) => break,
                        Err(e) => panic!("Client poll error: {e:?}"),
                    }
                }

                if response_received {
                    break;
                }
            }
            Direction::Download => {
                if recv_bytes >= size_bytes {
                    if let Some(tx) = client_done_tx {
                        let _ = tx.send(());
                    }
                    break;
                }

                loop {
                    match client_h3.poll(&mut client_quiche) {
                        Ok((s_id, quiche::h3::Event::Headers { .. })) => {
                            assert_eq!(s_id, stream_id);
                            progress = true;
                        }
                        Ok((s_id, quiche::h3::Event::Data)) => loop {
                            match client_h3.recv_body(&mut client_quiche, s_id, &mut recv_buf) {
                                Ok(len) => {
                                    if len == 0 {
                                        break;
                                    }
                                    recv_bytes += len as u64;
                                    progress = true;
                                }
                                Err(quiche::h3::Error::Done) => break,
                                Err(e) => panic!("Client recv body error: {e:?}"),
                            }
                        },
                        Ok((_, _)) => {}
                        Err(quiche::h3::Error::Done) => break,
                        Err(e) => panic!("Client poll error: {e:?}"),
                    }
                }

                if recv_bytes >= size_bytes {
                    if let Some(tx) = client_done_tx {
                        let _ = tx.send(());
                    }
                    break;
                }
            }
        }

        loop {
            match client_socket.try_recv_from(&mut buf) {
                Ok((len, from)) => {
                    let recv_info = quiche::RecvInfo { from, to: client_addr };
                    client_quiche.recv(buf.get_mut(..len).unwrap(), recv_info).unwrap();
                    progress = true;
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("client try_recv_from error: {e:?}"),
            }
        }

        if !progress {
            match client_quiche.timeout() {
                Some(timeout) => {
                    tokio::select! {
                        _ = tokio::time::sleep(timeout) => {
                            client_quiche.on_timeout();
                        }
                        _ = client_socket.readable() => {}
                    }
                }
                None => {
                    let _ = client_socket.readable().await;
                }
            }
        }
    }

    calculate_mbps(size_bytes, start.elapsed())
}

fn run_quiche_throughput_test(size_bytes: u64, direction: Direction, name: &str) {
    let server_rt = build_current_thread_runtime();
    let client_rt = build_current_thread_runtime();

    let TestSockets { server_socket, server_addr, client_socket, client_addr } =
        setup_test_sockets(&server_rt, &client_rt);

    let (tx, rx) = match direction {
        Direction::Upload => (None, None),
        Direction::Download => {
            let (tx, rx) = tokio::sync::oneshot::channel();
            (Some(tx), Some(rx))
        }
    };

    let server_handle = std::thread::Builder::new()
        .name("quiche-server".to_string())
        .spawn(move || {
            server_rt.block_on(spawn_quiche_server_task(
                server_socket,
                server_addr,
                size_bytes,
                direction,
                rx,
            ))
        })
        .expect("Failed to spawn server thread");

    let client_handle = std::thread::Builder::new()
        .name("quiche-client".to_string())
        .spawn(move || {
            client_rt.block_on(spawn_quiche_client_task(
                client_socket,
                client_addr,
                server_addr,
                size_bytes,
                direction,
                tx,
            ))
        })
        .expect("Failed to spawn client thread");

    let s_mbps = server_handle.join().expect("Server thread panicked");
    let c_mbps = client_handle.join().expect("Client thread panicked");

    println!("{name} Throughput: Server {s_mbps:.2} Mbps, Client {c_mbps:.2} Mbps");
}

#[test]
#[ignore]
fn test_http3_v2_upload_10mb() {
    run_http3_v2_throughput_test(10 * 1024 * 1024, Direction::Upload, "HTTP/3 v2 UL 10MB");
}

#[test]
#[ignore]
fn test_http3_v2_upload_500mb() {
    run_http3_v2_throughput_test(500 * 1024 * 1024, Direction::Upload, "HTTP/3 v2 UL 500MB");
}

#[test]
#[ignore]
fn test_quiche_upload_10mb() {
    run_quiche_throughput_test(10 * 1024 * 1024, Direction::Upload, "Quiche UL 10MB");
}

#[test]
#[ignore]
fn test_quiche_upload_500mb() {
    run_quiche_throughput_test(500 * 1024 * 1024, Direction::Upload, "Quiche UL 500MB");
}

#[test]
#[ignore]
fn test_http3_v2_download_10mb() {
    run_http3_v2_throughput_test(10 * 1024 * 1024, Direction::Download, "HTTP/3 v2 DL 10MB");
}

#[test]
#[ignore]
fn test_http3_v2_download_500mb() {
    run_http3_v2_throughput_test(500 * 1024 * 1024, Direction::Download, "HTTP/3 v2 DL 500MB");
}

#[test]
#[ignore]
fn test_quiche_download_10mb() {
    run_quiche_throughput_test(10 * 1024 * 1024, Direction::Download, "Quiche DL 10MB");
}

#[test]
#[ignore]
fn test_quiche_download_500mb() {
    run_quiche_throughput_test(500 * 1024 * 1024, Direction::Download, "Quiche DL 500MB");
}
