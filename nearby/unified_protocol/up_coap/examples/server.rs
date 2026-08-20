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
//! The server processes the request and responds to the individual client.

#![allow(clippy::unwrap_used)]
#![allow(missing_docs)]
#![allow(dead_code)]

use std::net::SocketAddr;
use tokio::net::UdpSocket;
use tokio::sync::mpsc::channel;
use up_coap::*;

const SEND_BYTE_PATTERN: u8 = 0xee;
const SEND_BYTE_LENGTH: usize = 1024 * 1024;

async fn new_udp_transport(local_ip_port: &str) -> Box<dyn Transport> {
    let socket_addr = local_ip_port.parse::<SocketAddr>().unwrap();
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
    println!("TCP server listening on 0.0.0.0:5684");
    let tx_clone = tx.clone();
    let _tcp_handle = tokio::spawn(async move {
        while let Ok((stream, _)) = tcp_listener.accept().await {
            let peer_addr = stream.peer_addr().ok();
            let (reader, writer) = stream.into_split();
            let reader: Box<dyn tokio::io::AsyncRead + Unpin + Send> = Box::new(reader);
            let reader = std::sync::Arc::new(tokio::sync::Mutex::new(reader));
            let writer: Box<dyn tokio::io::AsyncWrite + Unpin + Send> = Box::new(writer);
            let writer = std::sync::Arc::new(tokio::sync::Mutex::new(writer));
            let transport = Box::new(StreamTransport::new(reader, writer, peer_addr));
            let _ = tx_clone.send(transport).await;
        }
    });

    let _ = tx.send(udp_transport).await;
    while let Some(CoapServerEvent::OnPeerConnected { peer_connection }) = server.next_event().await
    {
        println!("CoapServerEvent::OnPeerConnected");
        drop(tokio::spawn(async move {
            while let Some(event) = peer_connection.next_event().await {
                match event {
                    PeerConnectionEvent::OnCoapRequest(handler) => {
                        let req = handler.request();
                        let payload = req.payload().map(|data| data.to_vec());
                        let v = vec![SEND_BYTE_PATTERN; SEND_BYTE_LENGTH];
                        assert_eq!(payload, Some(v));
                        println!("CoAP request received successfully.");
                        // Now we send back the same data
                        let resp = CoapResponse::new(CoapResponseCode::Success, payload);
                        let _ = handler.respond(resp).await;
                    }
                    PeerConnectionEvent::OnControlMessage(message) => {
                        let msg = String::from_utf8(message).unwrap();
                        println!("PeerConnectionEvent::OnControlMessage - {msg:?}");
                        // Echos the control message via the control channel
                        match peer_connection.send_control_message(msg.as_bytes()).await {
                            Ok(()) => {}
                            Err(e) => {
                                println!("error sending control message {e:?}")
                            }
                        }
                    }
                }
            }
        }));
    }
}
