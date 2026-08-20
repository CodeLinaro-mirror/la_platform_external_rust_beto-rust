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

//! A server accepts CoAP requests from multiple clients.
//! Demonstrates RFC 8323 features including BERT reassembly.

#![allow(clippy::unwrap_used)]
#![allow(missing_docs)]

use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::sync::mpsc::channel;
use up_coap::*;

const SEND_BYTE_PATTERN: u8 = 0xBB;
const LARGE_RESOURCE_LENGTH: usize = 10 * 1024 * 1024; // 10 MB for benchmarking

async fn new_udp_transport(ip_port: &str) -> Box<dyn Transport> {
    let socket_addr = ip_port.parse::<SocketAddr>().unwrap();
    let socket = UdpSocket::bind(socket_addr).await.unwrap();
    let peer_addr = Some("127.0.0.1:8888".parse::<SocketAddr>().unwrap());
    let udp_transport = UdpTransport::new(socket, peer_addr);
    Box::new(udp_transport)
}

#[tokio::main]
async fn main() {
    let _ = env_logger::try_init();

    let (tx, rx) = channel::<Box<dyn Transport>>(10);

    let udp_transport = new_udp_transport("127.0.0.1:9999").await;
    let server = new_server(rx, AuthMode::Unauthenticated).await.unwrap();

    // Start a TCP listener for reliable transports
    let tcp_listener = tokio::net::TcpListener::bind("0.0.0.0:5684").await.unwrap();
    println!("RFC 8323 (TCP) server listening on 0.0.0.0:5684");
    let tx_clone = tx.clone();
    std::mem::drop(tokio::spawn(async move {
        while let Ok((stream, _)) = tcp_listener.accept().await {
            let (reader, writer) = stream.into_split();
            let transport = Box::new(StreamTransport::new(
                Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
                Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
                None,
            ));
            let _ = tx_clone.send(transport).await;
        }
    }));

    let _ = tx.send(udp_transport).await;
    while let Some(CoapServerEvent::OnPeerConnected { peer_connection }) = server.next_event().await
    {
        println!("CoapServerEvent::OnPeerConnected");
        match peer_connection.export_tls_keying_material(16, "test").await {
            Ok(key) => {
                println!("Exported Server Keying Material (len=16, label='test'): {key:x?}");
            }
            Err(e) => println!("Failed to export Server Keying Material: {e:?}"),
        }
        drop(tokio::spawn(async move {
            while let Some(event) = peer_connection.next_event().await {
                match event {
                    PeerConnectionEvent::OnCoapRequest(handler) => {
                        let req = handler.request();
                        let path = req.path();
                        let payload_len = req.payload().map(|p| p.len()).unwrap_or(0);

                        println!("--- Incoming Request ---");
                        println!("Path: {path}");
                        println!("Method: {:?}", req.code());
                        println!("Payload Size: {payload_len} bytes");

                        let response = match path {
                            "large" => {
                                println!(
                                    "Serving large resource ({LARGE_RESOURCE_LENGTH} bytes)..."
                                );
                                let data = vec![SEND_BYTE_PATTERN; LARGE_RESOURCE_LENGTH];
                                CoapResponse::new(CoapResponseCode::Success, Some(data))
                            }
                            _ => {
                                println!("Echoing back payload...");
                                CoapResponse::new(
                                    CoapResponseCode::Success,
                                    req.payload().map(|p| p.to_vec()),
                                )
                            }
                        };

                        if let Err(e) = handler.respond(response).await {
                            println!("Error sending response: {e:?}");
                        }
                        println!("--- Request Handled ---");
                    }
                    PeerConnectionEvent::OnControlMessage(message) => {
                        let msg = String::from_utf8_lossy(&message);
                        println!("Control Message: {msg}");
                        let _ = peer_connection.send_control_message(&message).await;
                    }
                }
            }
        }));
    }
}
