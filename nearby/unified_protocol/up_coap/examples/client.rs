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
use tokio::net::UdpSocket;
use tokio::runtime::Handle;
use up_coap::*;

const CLIENTS_FOR_DYNAMICALLY_CREATED_TRANSPORTS: usize = 2;
const NUMBER_OF_CONCURRENT_REQUESTS: usize = 10;
const NUMBER_OF_CONTROL_MESSAGES: usize = 1;
const CONTROL_MESSAGE: &str = "control message";

pub const SEND_BYTE_PATTERN: u8 = 0xee;
pub const SEND_BYTE_LENGTH: usize = 1024 * 1024;

#[tokio::main]
async fn main() {
    println!("create a client sending requests from 127.0.0.1:8888 to 127.0.0.1:9999 (a statically created server transport)");
    create_a_client_for_statically_created_transport().await;
    create_clients_for_dynamically_created_transports().await;
    println!("done.");
}

async fn create_clients_for_dynamically_created_transports() {
    let mut handles = vec![];
    for _i in 0..CLIENTS_FOR_DYNAMICALLY_CREATED_TRANSPORTS {
        println!("create a client sending requests to server (the transport at server is dynamically created).");
        let handle = tokio::spawn(async { create_a_client_and_run("127.0.0.1:5683").await });
        handles.push(handle);
    }
    let _ = join_all(handles).await;
}

/// Creates a new CoAP UDP client
pub async fn new_udp_client_with_transport(
    local: &str,
    peer: &str,
) -> std::io::Result<Box<dyn CoapClient>> {
    let socket = UdpSocket::bind(local).await.unwrap();
    let peer_addr = Some(peer.parse::<SocketAddr>().unwrap());
    let transport = UdpClientTransport { socket, peer_addr };
    new_client(Box::new(transport), Role::UdpClient, AuthMode::Unauthenticated)
        .await
        .map_err(std::io::Error::other)
}

async fn create_a_client_and_run(ip_port: &str) {
    let server_addr = ip_port.parse::<SocketAddr>().unwrap();
    let client = Arc::new(new_udp_client(server_addr, AuthMode::Unauthenticated).await.unwrap());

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
            //The server sends back a response with the same payload in the request.
            //Verify the data sent back from server side is the same as we sent.
            let v = vec![SEND_BYTE_PATTERN; SEND_BYTE_LENGTH];
            assert_eq!(response.payload(), Some(v.as_slice()));
            println!(
                "response payload ({} bytes) received correctly.",
                response.payload.unwrap().len()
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

async fn create_a_client_for_statically_created_transport() {
    let client =
        Arc::new(new_udp_client_with_transport("127.0.0.1:8888", "127.0.0.1:9999").await.unwrap());
    let client_clone = client.clone();
    let mut handles = vec![];

    //listen to events
    let handle = tokio::spawn(async move {
        loop {
            println!("waiting for control message.");
            if let Some(CoapClientEvent::OnControlMessage(message)) =
                client_clone.next_event().await
            {
                let msg = String::from_utf8(message).unwrap();
                println!("CoapClientEvent::OnControlMessage - {msg:?}");
                assert_eq!(CONTROL_MESSAGE, &msg);
                println!("received echoed control message successfully.");
                break;
            }
        }
    });
    handles.push(handle);

    //send concurrent requests
    for _i in 0..NUMBER_OF_CONCURRENT_REQUESTS {
        let client_clone = client.clone();
        let payload = Some(vec![SEND_BYTE_PATTERN; SEND_BYTE_LENGTH]);
        let handle = tokio::spawn(async move {
            let request = CoapRequest::new(CoapCode::Get, "uri/path", payload);
            let response = client_clone.send_request(request).await.unwrap();
            assert_eq!(response.code(), CoapResponseCode::Success);
            //The server send back a response with the same payload in the request.
            //Verify the data sent back from server side is the same as we sent.
            let v = vec![SEND_BYTE_PATTERN; SEND_BYTE_LENGTH];
            assert_eq!(response.payload(), Some(v.as_slice()));
            println!(
                "response payload ({} bytes) received correctly.",
                response.payload.unwrap().len()
            );
        });
        handles.push(handle);
    }
    println!("sending control message");
    for _i in 0..NUMBER_OF_CONTROL_MESSAGES {
        if client.send_control_message(CONTROL_MESSAGE.as_bytes()).await.is_err() {
            println!("error sending control message");
        }
    }
    let metrics = Handle::current().metrics();
    println!("Number of alive tasks: {}", metrics.num_alive_tasks());
    let _ = join_all(handles).await;
    println!("Number of alive tasks: {}", metrics.num_alive_tasks());
    println!("done waiting");
}
