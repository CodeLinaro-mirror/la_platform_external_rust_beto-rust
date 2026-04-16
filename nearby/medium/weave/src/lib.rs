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
//
//
//! Implements the Weave Protocol, a message-oriented application protocol
//! designed for reliable, short-burst data exchange over Bluetooth LE.
//!
//! This crate provides a high-level `Socket` abstraction that wraps a low-level
//! `Connection` (e.g., a BLE GATT or L2CAP link). It handles the Weave
//! protocol's connection handshake, message fragmentation and reassembly, and
//! packet sequencing, exposing a simple interface for sending and receiving
//! whole messages.
//!
//! The implementation is based on the [Weave BLE GATT transport](https://goto.google.com/weave-ble-gatt-transport)
//! specification.
//!
//! # Key Components
//!
//! - [`Socket`]: A high-level, message-oriented interface for a Weave connection.
//!   This is the primary entry point for applications.
//! - [`Connection`]: A low-level, packet-oriented trait representing the underlying
//!   transport (e.g., a BLE connection).
//! - [`wrap_client_connection`]: A function to wrap a `Connection` and create a
//!   client-side `Socket`.
//! - [`wrap_server_connection`]: A function to wrap a `Connection` and create a
//!   server-side `Socket`.

use crate::socket::WeaveSocket;
use async_trait::async_trait;
use std::io;
use tokio::sync::mpsc;

mod packet;
mod packet_processor;
mod socket;

/// A high-level, message-oriented abstraction for a network connection that
/// speaks the Weave protocol.
///
/// This trait provides the core asynchronous operations for establishing a
/// connection, sending whole messages, and disconnecting. It hides the
/// complexity of the underlying Weave protocol, such as fragmentation and
/// packet counters.
#[async_trait]
pub trait Socket: Send + Sync {
    /// Asynchronously establishes a Weave connection.
    ///
    /// This method initiates the Weave handshake. For a client, it sends a
    /// `ConnectionRequest`; for a server, it awaits one.
    ///
    /// # Arguments
    /// * `initial_data`: Optional data to send with the connection request.
    ///
    /// # Returns
    /// A `Result` containing a `Receiver` for `SocketEvent`s. The caller
    /// should listen on this receiver for connection status changes and
    /// incoming messages. An `Err` is returned if the initial handshake fails.
    async fn connect(
        &self,
        initial_data: Option<Vec<u8>>,
    ) -> Result<mpsc::Receiver<SocketEvent>, io::Error>;

    /// Asynchronously disconnects the socket, consuming it in the process.
    ///
    /// This will attempt to send a `Close` control packet to the peer before
    /// closing the underlying connection.
    async fn disconnect(self: Box<Self>);

    /// Asynchronously writes a single message to the socket.
    ///
    /// This method takes a complete message, which will be fragmented into
    /// one or more Weave data packets according to the negotiated MTU.
    ///
    /// # Arguments
    /// * `message`: A slice containing the complete message to be sent.
    ///
    /// # Returns
    /// A `Result` which is `Ok(())` on success or an `Err` containing an
    /// `io::Error` on failure.
    async fn write(&self, message: &[u8]) -> Result<(), io::Error>;
}

/// Events emitted by a `Socket` to its owner.
#[derive(Debug)]
pub enum SocketEvent {
    /// The Weave connection has been successfully established and is ready for
    /// data transmission.
    Connected,
    /// The connection has been terminated, either gracefully or due to an error.
    Disconnected,
    /// A complete message has been received from the peer.
    Receive(Vec<u8>),
    /// An unrecoverable error has occurred.
    Error(io::Error),
    /// Initial data received during the handshake.
    InitialData(Vec<u8>),
}

impl PartialEq for SocketEvent {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (SocketEvent::Connected, SocketEvent::Connected) => true,
            (SocketEvent::Disconnected, SocketEvent::Disconnected) => true,
            (SocketEvent::Receive(a), SocketEvent::Receive(b)) => a == b,
            (SocketEvent::InitialData(a), SocketEvent::InitialData(b)) => a == b,
            _ => false,
        }
    }
}

/// Events that can be emitted by an active `Connection`.
#[derive(Debug)]
pub enum ConnectionEvent {
    /// A single data packet was received from the remote peer.
    Received(Vec<u8>),
    /// The underlying connection was lost.
    Disconnected,
}

/// An error returned when `event_stream` is called more than once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubscribedTwiceError;

impl std::fmt::Display for SubscribedTwiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot subscribe to event stream twice")
    }
}

impl std::error::Error for SubscribedTwiceError {}

/// A trait abstracting over a low-level, packet-based communication link.
///
/// This represents an already-established, packet-oriented connection (e.g., a
/// BLE L2CAP channel or a pair of GATT characteristics). The `WeaveSocket`
/// builds upon this trait to implement the Weave protocol.
#[async_trait]
pub trait Connection: Send + Sync {
    /// Returns a stream of incoming events from this connection.
    ///
    /// This stream emits raw packets as they arrive, and disconnection events.
    fn event_stream(
        &mut self,
    ) -> Result<mpsc::UnboundedReceiver<ConnectionEvent>, SubscribedTwiceError>;

    /// Returns the maximum size, in bytes, of a single packet that can be sent
    /// over the underlying transport.
    fn get_max_packet_size(&self) -> i32;

    /// Asynchronously transmits a single raw packet to the remote peer.
    async fn transmit(&mut self, packet: &[u8]) -> Result<(), io::Error>;

    /// Asynchronously closes the underlying connection.
    async fn close(self: Box<Self>);
}

/// Wraps a `Connection` and exposes it as a client-side `Socket`.
///
/// This function is the entry point for creating a Weave client. It takes a
/// concrete `Connection` implementation and returns a `Socket` that will
/// initiate the Weave handshake.
pub fn wrap_client_connection(
    connection: Box<dyn Connection>,
) -> Result<Box<dyn Socket>, SubscribedTwiceError> {
    Ok(Box::new(WeaveSocket::new(connection, true)?))
}

/// Wraps a `Connection` and exposes it as a server-side `Socket`.
///
/// This function is the entry point for creating a Weave server. It takes a
/// concrete `Connection` implementation and returns a `Socket` that will
/// wait for a client to initiate the Weave handshake.
pub fn wrap_server_connection(
    connection: Box<dyn Connection>,
) -> Result<Box<dyn Socket>, SubscribedTwiceError> {
    Ok(Box::new(WeaveSocket::new(connection, false)?))
}

/// The minimum protocol version supported by the lib.
pub const MIN_SUPPORTED_VERSION: u16 = 1;
/// The maximum protocol version supported by the lib.
pub const MAX_SUPPORTED_VERSION: u16 = 1;
