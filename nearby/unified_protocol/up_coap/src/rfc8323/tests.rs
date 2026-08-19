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

#![allow(clippy::unwrap_used)]
#![allow(clippy::panic)]

use super::*;
use crate::api::{
    AuthMode, CoapCode, CoapResponse, CoapResponseCode, CoapServerEvent, PeerConnectionEvent,
};
use crate::server::new_server;
use crate::transport::{StreamTransport, Transport};
use bytes::Bytes;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::channel;

#[tokio::test]
async fn test_rfc8323_server_get_request() {
    let _ = env_logger::builder().is_test(true).try_init();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();

    let server_addr = listener.local_addr().unwrap();

    let (tx, rx) = channel::<Box<dyn Transport>>(1);

    // Create the server with the stream receiver
    let server = new_server(rx, AuthMode::Unauthenticated).await.unwrap();

    // Client task
    let client_handle = tokio::spawn(async move {
        let stream = TcpStream::connect(server_addr).await.unwrap();
        let (reader, writer) = stream.into_split();
        let wrapper = StreamTransport::new(
            std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
            std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
            Some(server_addr),
        );
        wrapper.authenticate(AuthMode::Unauthenticated).await.unwrap();

        // Construct a GET request for "test/path"
        let mut packet = Packet::new();
        packet.header.code = MessageClass::Request(RequestType::Get);
        packet.add_option(CoapOption::UriPath, b"test".to_vec());
        packet.add_option(CoapOption::UriPath, b"path".to_vec());
        packet.set_token(Bytes::from(vec![0xDE, 0xAD]));

        let req_bytes = packet.to_bytes().unwrap();
        let _ = wrapper.send(&req_bytes).await.unwrap();

        // Wait for response
        let resp_bytes = wrapper.recv().await.unwrap();
        let resp_packet = Packet::from_bytes(Bytes::from(resp_bytes)).unwrap();

        assert_eq!(resp_packet.header.code, MessageClass::Response(ResponseType::Content));
        assert_eq!(resp_packet.get_token(), &[0xDE, 0xAD]);
        assert_eq!(&resp_packet.payload[..], b"hello world");
    });

    // Accept the connection and pass it to the server
    let (server_stream, peer_addr) = listener.accept().await.unwrap();
    let (reader, writer) = server_stream.into_split();
    let transport = Box::new(StreamTransport::new(
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        Some(peer_addr),
    ));
    tx.send(transport).await.unwrap();

    // Handle the events on the server side
    let peer_connection = match server.next_event().await {
        Some(CoapServerEvent::OnPeerConnected { peer_connection }) => peer_connection,
        _ => panic!("Expected OnPeerConnected event"),
    };

    match peer_connection.next_event().await {
        Some(PeerConnectionEvent::OnCoapRequest(handler)) => {
            let req = handler.request();
            assert_eq!(req.code, CoapCode::Get);
            assert_eq!(req.path, "test/path");

            let response =
                CoapResponse::new(CoapResponseCode::Success, Some(b"hello world".to_vec()));
            handler.respond(response).await.unwrap();
        }
        _ => {
            panic!("Expected CoapRequest event");
        }
    }

    client_handle.await.unwrap();
}
