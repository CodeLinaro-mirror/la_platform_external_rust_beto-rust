// Copyright 2025 Google LLC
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
//! Test cases for the socket module.

use crate::{
    packet::{ControlCommand, ControlPacket, Packet},
    wrap_client_connection, wrap_server_connection, Connection, ConnectionEvent, SocketEvent,
    SubscribedTwiceError,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use std::io;
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex};

/// A mock connection that allows for testing the socket logic without a real BLE connection.
#[derive(Clone)]
struct MockConnection {
    event_tx: mpsc::UnboundedSender<ConnectionEvent>,
    event_rx: Arc<Mutex<mpsc::UnboundedReceiver<ConnectionEvent>>>,
    transmit_tx: mpsc::UnboundedSender<Vec<u8>>,
    transmit_rx: Arc<Mutex<mpsc::UnboundedReceiver<Vec<u8>>>>,
    max_packet_size: i32,
}

impl MockConnection {
    /// Creates a new pair of mock connections that are connected to each other.
    fn new(max_packet_size: i32) -> (Self, Self) {
        let (client_event_tx, client_event_rx) = mpsc::unbounded_channel();
        let (server_event_tx, server_event_rx) = mpsc::unbounded_channel();
        let (client_transmit_tx, client_transmit_rx) = mpsc::unbounded_channel();
        let (server_transmit_tx, server_transmit_rx) = mpsc::unbounded_channel();

        let client = Self {
            event_tx: server_event_tx,
            event_rx: Arc::new(Mutex::new(client_event_rx)),
            transmit_tx: server_transmit_tx,
            transmit_rx: Arc::new(Mutex::new(client_transmit_rx)),
            max_packet_size,
        };

        let server = Self {
            event_tx: client_event_tx,
            event_rx: Arc::new(Mutex::new(server_event_rx)),
            transmit_tx: client_transmit_tx,
            transmit_rx: Arc::new(Mutex::new(server_transmit_rx)),
            max_packet_size,
        };

        let client_transmit_rx = client.transmit_rx.clone();
        let server_transmit_rx = server.transmit_rx.clone();
        let client_event_tx = client.event_tx.clone();
        let server_event_tx = server.event_tx.clone();

        #[allow(clippy::let_underscore_future)]
        let _handle = tokio::spawn(async move {
            loop {
                let mut client_transmit_rx_lock = client_transmit_rx.lock().await;
                let mut server_transmit_rx_lock = server_transmit_rx.lock().await;
                tokio::select! {
                    Some(packet) = client_transmit_rx_lock.recv() => {
                        if server_event_tx.send(ConnectionEvent::Received(packet)).is_err() {
                            break;
                        }
                    }
                    Some(packet) = server_transmit_rx_lock.recv() => {
                        if client_event_tx.send(ConnectionEvent::Received(packet)).is_err() {
                            break;
                        }
                    }
                    else => break,
                }
            }
        });

        (client, server)
    }

    /// Simulates a disconnection event.
    fn disconnect(&self) {
        let _ = self.event_tx.send(ConnectionEvent::Disconnected);
    }
}

#[async_trait]
impl Connection for MockConnection {
    fn event_stream(
        &mut self,
    ) -> Result<mpsc::UnboundedReceiver<ConnectionEvent>, SubscribedTwiceError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let event_rx = self.event_rx.clone();
        #[allow(clippy::let_underscore_future)]
        let _handle = tokio::spawn(async move {
            while let Some(event) = event_rx.lock().await.recv().await {
                if tx.send(event).is_err() {
                    break;
                }
            }
        });
        Ok(rx)
    }

    fn get_max_packet_size(&self) -> i32 {
        self.max_packet_size
    }

    async fn transmit(&mut self, packet: &[u8]) -> Result<(), io::Error> {
        self.transmit_tx
            .send(packet.to_vec())
            .map_err(|e| io::Error::new(io::ErrorKind::BrokenPipe, e.to_string()))?;
        Ok(())
    }

    async fn close(self: Box<Self>) {}
}

/// Verifies that the client and server can complete the handshake successfully.
#[tokio::test]
async fn test_handshake() -> Result<()> {
    let (client_conn, server_conn) = MockConnection::new(20);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;
    let server_socket = wrap_server_connection(Box::new(server_conn))?;

    let client_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut client_events =
            client_socket.connect(None).await.context("Client failed to connect")?;
        assert!(matches!(client_events.recv().await, Some(SocketEvent::Connected)));
        Ok(())
    });

    let server_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut server_events =
            server_socket.connect(None).await.context("Server failed to connect")?;
        assert!(matches!(server_events.recv().await, Some(SocketEvent::Connected)));
        Ok(())
    });

    client_handle.await.context("Client handshake test failed")??;
    server_handle.await.context("Server handshake test failed")??;
    Ok(())
}

/// Verifies that the client and server can exchange initial data during the handshake.
#[tokio::test]
async fn test_handshake_with_initial_data() -> Result<()> {
    let (client_conn, server_conn) = MockConnection::new(100);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;
    let server_socket = wrap_server_connection(Box::new(server_conn))?;
    let client_data = b"client_hello".to_vec();
    let server_data = b"server_hello".to_vec();

    let client_handle: tokio::task::JoinHandle<Result<()>> = {
        let client_data = client_data.clone();
        let server_data = server_data.clone();
        tokio::spawn(async move {
            let mut client_events = client_socket
                .connect(Some(client_data))
                .await
                .context("Client failed to connect with initial data")?;
            assert!(matches!(
                client_events.recv().await,
                Some(SocketEvent::InitialData(data)) if data == server_data
            ));
            assert!(matches!(client_events.recv().await, Some(SocketEvent::Connected)));
            Ok(())
        })
    };

    let server_handle: tokio::task::JoinHandle<Result<()>> = {
        let client_data = client_data.clone();
        let server_data = server_data.clone();
        tokio::spawn(async move {
            let mut server_events = server_socket
                .connect(Some(server_data))
                .await
                .context("Server failed to connect with initial data")?;
            assert!(matches!(
                server_events.recv().await,
                Some(SocketEvent::InitialData(data)) if data == client_data
            ));
            assert!(matches!(server_events.recv().await, Some(SocketEvent::Connected)));
            Ok(())
        })
    };

    client_handle.await.context("Client initial data handshake failed")??;
    server_handle.await.context("Server initial data handshake failed")??;
    Ok(())
}

/// Verifies that data can be transferred from the client to the server.
#[tokio::test]
async fn test_data_transfer() -> Result<()> {
    let (client_conn, server_conn) = MockConnection::new(20);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;
    let server_socket = wrap_server_connection(Box::new(server_conn))?;

    let client_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut client_events = client_socket
            .connect(None)
            .await
            .context("Client failed to connect for data transfer")?;
        assert!(matches!(client_events.recv().await, Some(SocketEvent::Connected)));
        client_socket.write(b"hello").await.context("Client failed to write")?;
        Ok(())
    });

    let server_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut server_events = server_socket
            .connect(None)
            .await
            .context("Server failed to connect for data transfer")?;
        assert!(matches!(server_events.recv().await, Some(SocketEvent::Connected)));
        assert!(
            matches!(server_events.recv().await, Some(SocketEvent::Receive(x)) if x == b"hello")
        );
        Ok(())
    });

    client_handle.await.context("Client data transfer test failed")??;
    server_handle.await.context("Server data transfer test failed")??;
    Ok(())
}

/// Verifies that data can be transferred from the server to the client.
#[tokio::test]
async fn test_data_transfer_server_to_client() -> Result<()> {
    let (client_conn, server_conn) = MockConnection::new(20);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;
    let server_socket = wrap_server_connection(Box::new(server_conn))?;

    let client_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut client_events = client_socket
            .connect(None)
            .await
            .context("Client failed to connect for server-to-client data transfer")?;
        assert!(matches!(client_events.recv().await, Some(SocketEvent::Connected)));
        assert!(
            matches!(client_events.recv().await, Some(SocketEvent::Receive(x)) if x == b"world")
        );
        Ok(())
    });

    let server_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut server_events = server_socket
            .connect(None)
            .await
            .context("Server failed to connect for server-to-client data transfer")?;
        assert!(matches!(server_events.recv().await, Some(SocketEvent::Connected)));
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        server_socket.write(b"world").await.context("Server failed to write")?;
        Ok(())
    });

    client_handle.await.context("Client data transfer (server to client) test failed")??;
    server_handle.await.context("Server data transfer (server to client) test failed")??;
    Ok(())
}

/// Verifies that the client and server can disconnect gracefully.
#[tokio::test]
async fn test_disconnect() -> Result<()> {
    let (client_conn, server_conn) = MockConnection::new(20);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;
    let server_socket = wrap_server_connection(Box::new(server_conn))?;

    let client_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut client_events = client_socket
            .connect(None)
            .await
            .context("Client failed to connect for disconnect test")?;
        assert!(matches!(client_events.recv().await, Some(SocketEvent::Connected)));
        client_socket.disconnect().await;
        assert!(matches!(client_events.recv().await, Some(SocketEvent::Disconnected)));
        Ok(())
    });

    let server_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut server_events = server_socket
            .connect(None)
            .await
            .context("Server failed to connect for disconnect test")?;
        assert!(matches!(server_events.recv().await, Some(SocketEvent::Connected)));
        assert!(matches!(server_events.recv().await, Some(SocketEvent::Disconnected)));
        Ok(())
    });

    client_handle.await.context("Client disconnect test failed")??;
    server_handle.await.context("Server disconnect test failed")??;
    Ok(())
}

/// Verifies that writing to a socket before it is connected results in an error.
#[tokio::test]
async fn test_write_before_connect() -> Result<()> {
    let (client_conn, _) = MockConnection::new(20);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;
    let result = client_socket.write(b"hello").await;
    let err = result.err().context("Expected write to fail before connect")?;
    assert_eq!(err.kind(), io::ErrorKind::NotConnected);
    Ok(())
}

/// Verifies that writing an empty message is handled correctly.
#[tokio::test]
async fn test_write_empty_message() -> Result<()> {
    let (client_conn, server_conn) = MockConnection::new(20);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;
    let server_socket = wrap_server_connection(Box::new(server_conn))?;

    let client_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut client_events = client_socket
            .connect(None)
            .await
            .context("Client failed to connect for empty message test")?;
        assert!(matches!(client_events.recv().await, Some(SocketEvent::Connected)));
        client_socket.write(b"").await.context("Client failed to write empty message")?;
        Ok(())
    });

    let server_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut server_events = server_socket
            .connect(None)
            .await
            .context("Server failed to connect for empty message test")?;
        assert!(matches!(server_events.recv().await, Some(SocketEvent::Connected)));
        assert!(
            matches!(server_events.recv().await, Some(SocketEvent::Receive(x)) if x.is_empty())
        );
        Ok(())
    });

    client_handle.await.context("Client empty message test failed")??;
    server_handle.await.context("Server empty message test failed")??;
    Ok(())
}

/// Verifies that the handshake fails if an unexpected packet is received.
#[tokio::test]
async fn test_handshake_unexpected_packet() -> Result<()> {
    let (mut client_conn, server_conn) = MockConnection::new(20);
    let server_socket = wrap_server_connection(Box::new(server_conn))?;

    let server_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let result = server_socket.connect(None).await;
        assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::ConnectionAborted));
        Ok(())
    });

    // Manually send a data packet from the client side *before* handshake.
    let data_packet = Packet::Data(crate::packet::DataPacket {
        first_packet: true,
        last_packet: true,
        payload: b"unexpected".to_vec(),
    });
    let bytes = data_packet.to_bytes(0).context("Failed to serialize data packet")?;
    client_conn.transmit(&bytes).await.context("Failed to transmit unexpected packet")?;

    server_handle.await.context("Server handle failed for unexpected packet test")??;
    Ok(())
}

/// Verifies that the handshake fails if the client and server have no common protocol version.
#[tokio::test]
async fn test_handshake_version_mismatch() -> Result<()> {
    let (mut client_conn, server_conn) = MockConnection::new(20);
    let server_socket = wrap_server_connection(Box::new(server_conn))?;

    let server_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let result = server_socket.connect(None).await;
        assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::ConnectionRefused));
        Ok(())
    });

    // Manually send a ConnectionRequest with an unsupported version.
    let bad_request = Packet::Control(ControlPacket {
        command: ControlCommand::ConnectionRequest {
            min_version: 99,
            max_version: 100,
            max_packet_size: 20,
            data: vec![],
        },
    });
    let bytes = bad_request.to_bytes(0).context("Failed to serialize bad request")?;
    client_conn.transmit(&bytes).await.context("Failed to transmit bad request")?;

    server_handle.await.context("Server handle failed for version mismatch test")??;
    Ok(())
}

/// Verifies that the handshake fails if the initiator receives an unexpected control packet.
#[tokio::test]
async fn test_handshake_initiator_unexpected_control_packet() -> Result<()> {
    let (client_conn, mut server_conn) = MockConnection::new(20);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;

    let client_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let result = client_socket.connect(None).await;
        let err = result.err().context("Expected connect to fail")?;
        assert_eq!(err.kind(), io::ErrorKind::ConnectionAborted);
        Ok(())
    });

    // Wait for the client to send its ConnectionRequest.
    let _request_bytes = server_conn
        .transmit_rx
        .lock()
        .await
        .recv()
        .await
        .context("Failed to receive client connection request")?;

    // Server sends back another ConnectionRequest instead of a ConnectionConfirm.
    let unexpected_packet = Packet::Control(ControlPacket {
        command: ControlCommand::ConnectionRequest {
            min_version: 1,
            max_version: 1,
            max_packet_size: 20,
            data: vec![],
        },
    });
    let bytes = unexpected_packet.to_bytes(0).context("Failed to serialize unexpected packet")?;
    server_conn.transmit(&bytes).await.context("Failed to transmit unexpected packet")?;

    client_handle
        .await
        .context("Client handle failed for initiator unexpected control packet test")??;
    Ok(())
}

/// Verifies that fragmented data can be transferred correctly.
#[tokio::test]
async fn test_fragmented_data_transfer() -> Result<()> {
    // Use a small packet size to force fragmentation.
    let (client_conn, server_conn) = MockConnection::new(10);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;
    let server_socket = wrap_server_connection(Box::new(server_conn))?;
    let long_message = b"this is a long message that will be fragmented".to_vec();

    let client_handle: tokio::task::JoinHandle<Result<()>> = {
        let long_message = long_message.clone();
        tokio::spawn(async move {
            let mut client_events = client_socket
                .connect(None)
                .await
                .context("Client failed to connect for fragmented data transfer")?;
            assert!(matches!(client_events.recv().await, Some(SocketEvent::Connected)));
            client_socket
                .write(&long_message)
                .await
                .context("Client failed to write fragmented message")?;
            Ok(())
        })
    };

    let server_handle: tokio::task::JoinHandle<Result<()>> = {
        let long_message = long_message.clone();
        tokio::spawn(async move {
            let mut server_events = server_socket
                .connect(None)
                .await
                .context("Server failed to connect for fragmented data transfer")?;
            assert!(matches!(server_events.recv().await, Some(SocketEvent::Connected)));
            assert!(
                matches!(server_events.recv().await, Some(SocketEvent::Receive(x)) if x == long_message)
            );
            Ok(())
        })
    };

    client_handle.await.context("Client fragmented data transfer test failed")??;
    server_handle.await.context("Server fragmented data transfer test failed")??;
    Ok(())
}

/// Verifies that an abrupt disconnection is handled correctly.
#[tokio::test]
async fn test_abrupt_disconnect() -> Result<()> {
    let (client_conn, server_conn) = MockConnection::new(20);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;
    let server_socket = wrap_server_connection(Box::new(server_conn.clone()))?;

    let client_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut client_events =
            client_socket.connect(None).await.context("Client failed to connect")?;
        assert!(matches!(client_events.recv().await, Some(SocketEvent::Connected)));
        // Server-side disconnect
        assert!(matches!(client_events.recv().await, Some(SocketEvent::Disconnected)));
        Ok(())
    });

    let server_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let mut server_events =
            server_socket.connect(None).await.context("Server failed to connect")?;
        assert!(matches!(server_events.recv().await, Some(SocketEvent::Connected)));
        // Simulate an abrupt disconnection from the client side of the mock
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        server_conn.disconnect();
        Ok(())
    });

    client_handle.await.context("Client abrupt disconnect test failed")??;
    server_handle.await.context("Server abrupt disconnect test failed")??;
    Ok(())
}

/// Verifies that the client handles receiving data during the handshake correctly.
#[tokio::test]
async fn test_client_receives_data_during_handshake() -> Result<()> {
    let (client_conn, mut server_conn) = MockConnection::new(20);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;

    let client_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let result = client_socket.connect(None).await;
        let err = result.err().context("Expected connect to fail")?;
        assert_eq!(err.kind(), io::ErrorKind::ConnectionAborted);
        Ok(())
    });

    // Server sends a data packet during the handshake.
    let data_packet = Packet::Data(crate::packet::DataPacket {
        first_packet: true,
        last_packet: true,
        payload: b"unexpected".to_vec(),
    });
    let bytes = data_packet.to_bytes(0).context("Failed to serialize data packet")?;
    server_conn.transmit(&bytes).await.context("Failed to transmit unexpected data packet")?;

    client_handle.await.context("Client handle failed for data during handshake test")??;
    Ok(())
}

/// Verifies that a closed connection during the handshake is handled correctly.
#[tokio::test]
async fn test_connection_closed_during_handshake() -> Result<()> {
    let (client_conn, server_conn) = MockConnection::new(20);
    let client_socket = wrap_client_connection(Box::new(client_conn))?;

    let client_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let result = client_socket.connect(None).await;
        let err = result.err().context("Expected connect to fail")?;
        assert_eq!(err.kind(), io::ErrorKind::ConnectionAborted);
        Ok(())
    });

    // Drop the server connection to simulate a closed connection.
    drop(server_conn);

    client_handle
        .await
        .context("Client handle failed for connection closed during handshake test")??;
    Ok(())
}

/// Verifies that a version negotiation failure during the handshake is handled correctly.
#[tokio::test]
async fn test_handshake_version_negotiation_failure() -> Result<()> {
    let (mut client_conn, server_conn) = MockConnection::new(20);
    let server_socket = wrap_server_connection(Box::new(server_conn))?;

    let server_handle: tokio::task::JoinHandle<Result<()>> = tokio::spawn(async move {
        let result = server_socket.connect(None).await;
        assert!(matches!(result, Err(e) if e.kind() == io::ErrorKind::ConnectionRefused));
        Ok(())
    });

    // Manually send a ConnectionRequest with a version range that does not overlap
    // with the server's supported versions (e.g., MIN=2, MAX=2 vs server's MIN=1, MAX=1).
    let bad_request = Packet::Control(ControlPacket {
        command: ControlCommand::ConnectionRequest {
            min_version: 2,
            max_version: 2,
            max_packet_size: 20,
            data: vec![],
        },
    });
    let bytes = bad_request.to_bytes(0).context("Failed to serialize bad request")?;
    client_conn.transmit(&bytes).await.context("Failed to transmit bad request")?;

    server_handle.await.context("Server handle failed for version negotiation failure test")??;
    Ok(())
}
