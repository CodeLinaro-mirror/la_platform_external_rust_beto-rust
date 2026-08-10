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

//! HTTP/3 Multi-Process Performance Test Harness
//!
//! # Why We Need This Setup
//!
//! Standard loopback unit tests run the Client and Server in the same OS process,
//! causing them to fight for the same Tokio thread pool. Under heavy traffic, this
//! triggers extreme thread contention (blocking 66% of CPU time on futex calls),
//! throttling loopback speeds to ~400 Mbps regardless of our implementation's speed.
//!
//! This harness is designed to be executed in two completely separate OS processes
//! (different terminals or spawned by a script) using real UDP loopback sockets. This
//! isolates their Tokio executors, eliminates scheduler contention, and allows
//! accurate measurement of the unthrottled throughput of the HTTP/3 wrapper.
//!
//! # How to Run the Test
//!
//! While the automated `./perf_benchmark.sh` script is the preferred way to execute
//! this benchmark, you can also run the Client and Server manually in two separate terminals:
//!
//! 1. Terminal 1 (Start Server):
//!    blaze run //third_party/beto_core/nearby/unified_protocol/http3:perf_harness -- --server 127.0.0.1:8080
//!
//! 2. Terminal 2 (Run Client Benchmark):
//!    blaze run //third_party/beto_core/nearby/unified_protocol/http3:perf_harness -- --client 127.0.0.1:8080 <SIZE_MB>

use http3::{AuthMode, BodyReader, Content, Headers, HttpRequest, HttpResponse, Method};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;
use tokio::io::AsyncReadExt;
use tokio::net::UdpSocket;

fn print_usage() {
    println!("Usage:");
    println!("  perf_harness --server <BIND_ADDR>");
    println!("  perf_harness --client <SERVER_ADDR> <SIZE_MB>");
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        print_usage();
        return;
    }

    let mode = &args[1];
    let addr_str = &args[2];
    let addr: SocketAddr = addr_str.parse().expect("Invalid SocketAddr");

    if mode == "--server" {
        run_server_v2(addr).await;
    } else if mode == "--client" {
        let size_mb: u64 = args.get(3).map(|s| s.parse().expect("Invalid size")).unwrap_or(100);
        run_client_v2(addr, size_mb).await;
    } else {
        print_usage();
    }
}

// ============================================================================
// HTTP/3 V2 (Pull-Based) Implementations
// ============================================================================

async fn run_server_v2(addr: SocketAddr) {
    println!("Starting v2 Server on {addr}...");
    let socket = UdpSocket::bind(addr).await.unwrap();
    let server =
        http3::v2::new_server_with_socket(Arc::new(socket), AuthMode::Unauthenticated).unwrap();

    println!("Waiting for client connection...");
    loop {
        match server.next_event().await {
            Some(http3::v2::Http3ServerEvent::OnPeerConnected { peer_connection, auth_status }) => {
                println!(
                    "Client connected: {:?} (auth: {:?})",
                    peer_connection.peer_info(),
                    auth_status
                );

                // Handle the peer connection in-line for the benchmark
                loop {
                    match peer_connection.next_event().await {
                        Some(http3::v2::PeerConnectionEvent::Request { request, responder }) => {
                            println!("Received request, draining body...");
                            let start = Instant::now();

                            if let Some(Content::File(mut reader)) = request.body {
                                let mut buf = vec![0u8; 128 * 1024]; // 128KB buffer
                                let mut bytes_received = 0;
                                loop {
                                    let n = reader.read(&mut buf).await.unwrap();
                                    if n == 0 {
                                        break;
                                    }
                                    bytes_received += n as u64;
                                }
                                let elapsed = start.elapsed();
                                let mbps = (bytes_received as f64 * 8.0)
                                    / (elapsed.as_secs_f64() * 1_000_000.0);
                                println!(
                                    "Upload Complete: Received {} bytes in {:.2?} ({:.2} Mbps)",
                                    bytes_received, elapsed, mbps
                                );
                            } else {
                                println!("Warning: Request had no body or invalid body type.");
                            }

                            // Send 200 OK response using the responder FFI object
                            let response =
                                HttpResponse { status: 200, headers: Headers::new(), body: None };
                            responder.respond(response).await.unwrap();
                            tokio::time::sleep(std::time::Duration::from_millis(100)).await; // Allow worker to flush
                            println!("Sent response 200 OK. Exiting.");
                            return;
                        }
                        Some(http3::v2::PeerConnectionEvent::ControlMessageReceived(_)) => {}
                        Some(http3::v2::PeerConnectionEvent::PathEvent(_)) => {}
                        Some(http3::v2::PeerConnectionEvent::OnDisconnected { reason }) => {
                            println!("Peer disconnected: {reason:?}. Exiting.");
                            return;
                        }
                        None => {
                            println!("Peer connection closed. Exiting.");
                            return;
                        }
                    }
                }
            }
            Some(http3::v2::Http3ServerEvent::OnPeerDisconnected { peer_info, .. }) => {
                println!("Peer disconnected: {peer_info:?}");
                return;
            }
            None => {
                println!("Server closed. Exiting.");
                return;
            }
        }
    }
}

async fn run_client_v2(server_addr: SocketAddr, size_mb: u64) {
    let size_bytes = size_mb * 1024 * 1024;
    println!("Starting v2 Client, connecting to {server_addr} (Transfer size: {size_mb} MB)...");

    let local_addr: SocketAddr = if server_addr.is_ipv4() {
        "0.0.0.0:0".parse().unwrap()
    } else {
        "[::]:0".parse().unwrap()
    };
    let socket = UdpSocket::bind(local_addr).await.unwrap();
    socket.connect(server_addr).await.unwrap();

    let client =
        http3::v2::new_client_with_socket(Arc::new(socket), AuthMode::Unauthenticated).unwrap();

    // Establish connection explicitly in v2
    println!("Establishing connection...");
    let auth_status = client.connect().await.unwrap();
    println!("Handshake connected! (v2, auth: {auth_status:?})");

    // Send upload request with repeat(0) body reader
    println!("Sending upload request...");
    let start = Instant::now();
    let reader = tokio::io::repeat(0).take(size_bytes);
    let request = HttpRequest {
        method: Method::Post,
        uri: "/upload".to_string(),
        headers: Headers::new(),
        body: Some(Content::File(BodyReader(Box::pin(reader)))),
    };

    // v2 client send_request returns the HttpResponse directly
    let response = client.send_request(request).await.unwrap();
    println!("Received response status: {}", response.status);
    assert_eq!(response.status, 200);

    let elapsed = start.elapsed();
    let mbps = (size_bytes as f64 * 8.0) / (elapsed.as_secs_f64() * 1_000_000.0);
    println!("Client Upload Complete: Sent {} MB in {:.2?} ({:.2} Mbps)", size_mb, elapsed, mbps);
}
