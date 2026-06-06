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
//! Test cases for the weave library.
#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use std::error::Error;
    use std::io;
    use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
    use weave::{
        wrap_client_connection, wrap_server_connection, Connection, ConnectionEvent, SocketEvent,
    };

    // A mock Connection for testing purposes.
    struct MockConnection {
        tx: UnboundedSender<Vec<u8>>,
        rx: Option<UnboundedReceiver<Vec<u8>>>,
        max_packet_size: i32,
    }

    impl MockConnection {
        fn pair(max_packet_size: i32) -> (Self, Self) {
            let (tx1, rx1) = mpsc::unbounded_channel();
            let (tx2, rx2) = mpsc::unbounded_channel();

            let conn1 = Self { tx: tx1, rx: Some(rx2), max_packet_size };
            let conn2 = Self { tx: tx2, rx: Some(rx1), max_packet_size };

            (conn1, conn2)
        }
    }

    #[async_trait]
    impl Connection for MockConnection {
        fn event_stream(
            &mut self,
        ) -> Result<mpsc::UnboundedReceiver<ConnectionEvent>, weave::SubscribedTwiceError> {
            let (tx, rx) = mpsc::unbounded_channel();
            if let Some(mut packet_rx) = self.rx.take() {
                drop(tokio::spawn(async move {
                    while let Some(packet) = packet_rx.recv().await {
                        if tx.send(ConnectionEvent::Received(packet)).is_err() {
                            // Receiver has been dropped, so we can stop.
                            break;
                        }
                    }
                    // The other end has disconnected.
                    let _ = tx.send(ConnectionEvent::Disconnected);
                }));
                Ok(rx)
            } else {
                Err(weave::SubscribedTwiceError)
            }
        }

        fn get_max_packet_size(&self) -> i32 {
            self.max_packet_size
        }

        async fn transmit(&mut self, packet: &[u8]) -> Result<(), io::Error> {
            if self.tx.send(packet.to_vec()).is_err() {
                return Err(io::Error::new(io::ErrorKind::ConnectionReset, "peer disconnected"));
            }
            Ok(())
        }

        async fn close(self: Box<Self>) {}
    }

    /// Verifies that `SocketEvent`s can be compared for equality.
    #[test]
    fn test_socket_event_eq() {
        assert_eq!(SocketEvent::Connected, SocketEvent::Connected);
        assert_eq!(SocketEvent::Disconnected, SocketEvent::Disconnected);
        assert_eq!(SocketEvent::Receive(vec![1, 2]), SocketEvent::Receive(vec![1, 2]));
        assert_eq!(SocketEvent::InitialData(vec![3, 4]), SocketEvent::InitialData(vec![3, 4]));
        assert_ne!(SocketEvent::Connected, SocketEvent::Disconnected);
        assert_ne!(SocketEvent::Receive(vec![1, 2]), SocketEvent::Receive(vec![1, 3]));
    }

    /// Verifies that the `Display` implementation for `SubscribedTwiceError` works correctly.
    #[test]
    fn test_subscribed_twice_error_display() {
        let error = weave::SubscribedTwiceError;
        assert_eq!(format!("{error}"), "cannot subscribe to event stream twice");
    }

    /// Verifies that a message larger than the MTU is correctly fragmented and
    /// reassembled.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_fragmentation() -> Result<(), Box<dyn Error>> {
        let (client_conn, server_conn) = MockConnection::pair(20);

        let client_socket = wrap_client_connection(Box::new(client_conn))?;
        let server_socket = wrap_server_connection(Box::new(server_conn))?;

        let (client_events_res, server_events_res) =
            tokio::join!(client_socket.connect(None), server_socket.connect(None));
        let mut client_events = client_events_res?;
        let mut server_events = server_events_res?;

        // Wait for both sockets to connect.
        assert_eq!(
            client_events.recv().await.ok_or("Client channel closed")?,
            SocketEvent::Connected
        );
        assert_eq!(
            server_events.recv().await.ok_or("Server channel closed")?,
            SocketEvent::Connected
        );

        let message: Vec<u8> = (1..=30).collect();
        client_socket.write(&message).await?;

        let received_event = server_events.recv().await.ok_or("Server channel closed")?;
        assert_eq!(received_event, SocketEvent::Receive(message.clone()));

        // Also test the other direction.
        server_socket.write(&message).await?;
        let received_event = client_events.recv().await.ok_or("Client channel closed")?;
        assert_eq!(received_event, SocketEvent::Receive(message));

        Ok(())
    }
}
