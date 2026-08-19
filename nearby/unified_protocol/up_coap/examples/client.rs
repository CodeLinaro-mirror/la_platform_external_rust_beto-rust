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

//! This program spawns multiple CoAP clients, connects to the CoAP server.
//! The clients send CoAP requests and receive CoAP responses concurrently.

#![allow(clippy::unwrap_used)]
#![allow(missing_docs)]
#![allow(dead_code)]

use futures::future::join_all;
use std::net::SocketAddr;
use std::sync::Arc;
use up_coap::*;

const CLIENTS_FOR_DYNAMICALLY_CREATED_TRANSPORTS: usize = 2;
const NUMBER_OF_CONCURRENT_REQUESTS: usize = 10;
const NUMBER_OF_CONTROL_MESSAGES: usize = 1;
const CONTROL_MESSAGE: &str = "control message";

pub const SEND_BYTE_PATTERN: u8 = 0xee;
pub const SEND_BYTE_LENGTH: usize = 1024 * 1024;

#[tokio::main]
async fn main() {
    let _ = env_logger::try_init();
    // This is a client/server setup and the client is cloned to create multiple client tasks.
    println!("create a client sending requests from 127.0.0.1:8888 to 127.0.0.1:9999");
    create_a_udp_client_and_run("127.0.0.1:8888", "127.0.0.1:9999").await;
    println!("create a TCP client sending requests to 127.0.0.1:5684");
    create_a_tcp_client_and_run("127.0.0.1:5684").await;
    println!("done.");
}

/// Creates a CoAP UDP client
pub async fn new_udp_client_with_transport(
    local: &str,
    peer: &str,
) -> std::io::Result<Box<dyn CoapClient>> {
    let socket = tokio::net::UdpSocket::bind(local).await.unwrap();
    let peer_addr = Some(peer.parse::<SocketAddr>().unwrap());
    let transport = UdpTransport::new(socket, peer_addr);
    new_client(Box::new(transport), AuthMode::Unauthenticated).await.map_err(std::io::Error::other)
}

async fn run_client_logic(client: Arc<dyn CoapClient>) {
    let c = client.clone();
    let mut handles = vec![];

    let handle = tokio::spawn(async move {
        loop {
            if let Some(CoapClientEvent::OnControlMessage(message)) = c.next_event().await {
                let msg = String::from_utf8(message).unwrap();
                println!("CoapClientEvent::OnControlMessage - {msg:?}");
                assert_eq!(CONTROL_MESSAGE, &msg);
                println!("received echoed control message successfully.");
                break;
            }
        }
    });
    handles.push(handle);

    for _i in 0..NUMBER_OF_CONCURRENT_REQUESTS {
        let client_clone = client.clone();
        let payload = Some(vec![SEND_BYTE_PATTERN; SEND_BYTE_LENGTH]);
        let handle = tokio::spawn(async move {
            let request = CoapRequest::new(CoapCode::Get, "uri/path", payload);
            let response = client_clone.send_request(request).await.unwrap();
            assert_eq!(response.code(), CoapResponseCode::Success);
            // The server sends back a response with the same payload in the request.
            // Verify the data sent back from server side is the same as we sent.
            let v = vec![SEND_BYTE_PATTERN; SEND_BYTE_LENGTH];
            assert_eq!(response.payload(), Some(v.as_slice()));
            println!(
                "response payload ({} bytes) received correctly.",
                response.payload.as_ref().unwrap().len()
            );
        });

        handles.push(handle);
    }
    for _i in 0..NUMBER_OF_CONTROL_MESSAGES {
        if client.send_control_message(CONTROL_MESSAGE.as_bytes()).await.is_err() {
            println!("error sending control message");
        }
    }
    let _ = join_all(handles).await;
}

async fn create_a_udp_client_and_run(local: &str, peer: &str) {
    let client: Arc<dyn CoapClient> =
        new_udp_client_with_transport(local, peer).await.unwrap().into();
    run_client_logic(client).await;
}

async fn create_a_tcp_client_and_run(ip_port: &str) {
    let stream = tokio::net::TcpStream::connect(ip_port).await.unwrap();
    let peer_addr = stream.peer_addr().ok();
    let (reader, writer) = stream.into_split();
    let reader: Box<dyn tokio::io::AsyncRead + Unpin + Send> = Box::new(reader);
    let reader = Arc::new(tokio::sync::Mutex::new(reader));
    let writer: Box<dyn tokio::io::AsyncWrite + Unpin + Send> = Box::new(writer);
    let writer = Arc::new(tokio::sync::Mutex::new(writer));
    let transport = Box::new(StreamTransport::new(reader, writer, peer_addr));
    let client: Arc<dyn CoapClient> =
        Arc::from(new_client(transport, AuthMode::Unauthenticated).await.unwrap());

    let mut handles = vec![];
    for _ in 0..NUMBER_OF_CONCURRENT_REQUESTS {
        let client_clone = client.clone();
        let payload = Some(vec![SEND_BYTE_PATTERN; SEND_BYTE_LENGTH]);
        let handle = tokio::spawn(async move {
            let request = CoapRequest::new(CoapCode::Get, "uri/path", payload);
            let response = client_clone.send_request(request).await.unwrap();
            assert_eq!(response.code(), CoapResponseCode::Success);
            let v = vec![SEND_BYTE_PATTERN; SEND_BYTE_LENGTH];
            assert_eq!(response.payload(), Some(v.as_slice()));
            println!("TCP response payload received correctly.");
        });
        handles.push(handle);
    }
    let _ = join_all(handles).await;
}
