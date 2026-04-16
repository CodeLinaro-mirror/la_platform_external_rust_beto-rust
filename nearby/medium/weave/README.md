# Weave Protocol Implementation

This crate provides a Rust implementation of the Weave Protocol, a message-oriented application protocol designed for reliable, short-burst data exchange over Bluetooth LE.

## Overview

The implementation is based on the [Weave BLE GATT transport](https://goto.google.com/weave-ble-gatt-transport) specification. It provides a high-level `Socket` abstraction that handles the complexities of the Weave protocol, including:

*   Connection handshake
*   Message fragmentation and reassembly
*   Packet sequencing

## Modules

The crate is organized into the following modules:

*   **`packet`**: Defines the structure of Weave packets, including control and data packets.
*   **`packet_processor`**: Handles the processing of incoming and outgoing packets, including fragmentation and reassembly.
*   **`socket`**: Provides the high-level `Socket` abstraction for message-oriented communication.

## Usage

To use the Weave library, you need to create a `Socket` and then use it to connect, send, and receive messages. You can create a client-side socket using `wrap_client_connection` or a server-side socket using `wrap_server_connection`.

### Example

```rust
use weave::{wrap_client_connection, Connection, ConnectionEvent, Socket, SocketEvent, SubscribedTwiceError};
use async_trait::async_trait;
use std::io;
use tokio::sync::mpsc;

// A mock Connection for demonstration purposes.
struct MockConnection;

#[async_trait]
impl Connection for MockConnection {
    fn event_stream(&mut self) -> Result<mpsc::UnboundedReceiver<ConnectionEvent>, SubscribedTwiceError> {
        let (_tx, rx) = mpsc::unbounded_channel();
        Ok(rx)
    }

    fn get_max_packet_size(&self) -> i32 {
        20
    }

    async fn transmit(&mut self, _packet: &[u8]) -> Result<(), io::Error> {
        Ok(())
    }

    async fn close(self: Box<Self>) {}
}

#[tokio::main]
async fn main() {
    let connection = Box::new(MockConnection);
    let socket = wrap_client_connection(connection).unwrap();

    // Connect to the server.
    let mut events = socket.connect(None).await.unwrap();

    // Send a message.
    socket.write(b"hello").await.unwrap();

    // Receive events.
    while let Some(event) = events.recv().await {
        match event {
            SocketEvent::Connected => println!("Connected!"),
            SocketEvent::Disconnected => println!("Disconnected!"),
            SocketEvent::Receive(data) => println!("Received data: {:?}", data),
            _ => {}
        }
    }
}
```

## Dependencies

This library has the following dependencies:

*   `async-trait`
*   `tokio`
*   `byteorder`
*   `nom`

## Testing

To run the tests for this library, use the following command:

```
cargo test
```

## Attention

*   This implementation is currently in a pre-release state and may not be suitable for production use.
*   The API is subject to change in future versions.
*   The library does not yet support all features of the Weave protocol, such as encryption.
