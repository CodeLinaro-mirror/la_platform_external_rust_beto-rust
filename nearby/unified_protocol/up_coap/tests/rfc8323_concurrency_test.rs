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
#![allow(missing_docs)]
#![allow(clippy::expect_used)]

use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::channel;
use tokio::time::{timeout, Duration};
use up_coap::*;

async fn setup_server(
) -> (SocketAddr, Box<dyn CoapServer>, tokio::sync::mpsc::Sender<Box<dyn Transport>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_addr = listener.local_addr().unwrap();
    let (stream_tx, stream_rx) = channel::<Box<dyn Transport>>(10);

    let server = new_server(stream_rx, AuthMode::Unauthenticated).await.unwrap();

    let stream_tx_clone = stream_tx.clone();
    std::mem::drop(tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (reader, writer) = stream.into_split();
            let transport = Box::new(StreamTransport::new(
                Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
                Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
                None,
            ));
            let _ = stream_tx_clone.send(transport).await;
        }
    }));

    (server_addr, server, stream_tx)
}

#[tokio::test]
async fn test_rfc8323_concurrent_bert_uploads() {
    let _ = env_logger::try_init();
    let (server_addr, server, _stream_tx) = setup_server().await;

    // Start server event loop in background
    let server_handle = tokio::spawn(async move {
        while let Some(event) = server.next_event().await {
            match event {
                CoapServerEvent::OnPeerConnected { peer_connection } => {
                    let peer_conn = peer_connection;
                    std::mem::drop(tokio::spawn(async move {
                        while let Some(event) = peer_conn.next_event().await {
                            if let PeerConnectionEvent::OnCoapRequest(handler) = event {
                                let req = handler.request();
                                let payload = req.payload().map(|p| p.to_vec());
                                let resp = CoapResponse::new(CoapResponseCode::Success, payload);
                                handler.respond(resp).await.unwrap();
                            }
                        }
                    }));
                }
            }
        }
    });

    // Client connection
    let client_stream = TcpStream::connect(server_addr).await.unwrap();
    let (reader, writer) = client_stream.into_split();
    let transport = Box::new(StreamTransport::new(
        Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
        Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
        Some(server_addr),
    ));
    let client: Arc<dyn CoapClient> =
        new_client(transport, AuthMode::Unauthenticated).await.unwrap().into();

    // Send CSM to trigger negotiation (done automatically in new_client for reliable transports?
    // new_client calls client.send_csm() if transport is reliable in `client.rs` `new_client`:
    // if transport.get_type() == TransportType::Reliable {
    //     let client = crate::rfc8323::Rfc8323Client::new(transport);
    //     client.send_csm().await?;
    //     ...
    // }
    // So CSM is already sent.

    // Start concurrent BERT uploads
    let num_tasks = 10;
    let upload_size = 2048 * 1024; // 2048 KB (should trigger BERT if remote_max is 48KB)
    let mut handles = vec![];

    for i in 0..num_tasks {
        let client_clone = client.clone();
        handles.push(tokio::spawn(async move {
            let pattern = 0x10 + i;
            let data = vec![pattern as u8; upload_size];
            let request = CoapRequest::new(CoapCode::Put, "echo", Some(data.clone()));

            // Use a timeout to avoid hanging forever if it deadlocks
            let response = timeout(Duration::from_secs(10), client_clone.send_request(request))
                .await
                .expect("Request timed out")
                .expect("Request failed");

            assert_eq!(response.code(), CoapResponseCode::Success);
            assert_eq!(response.payload(), Some(data.as_slice()));
        }));
    }

    for h in handles {
        h.await.unwrap();
    }

    // Cleanup
    let _ = client.release().await;
    server_handle.abort();
}
