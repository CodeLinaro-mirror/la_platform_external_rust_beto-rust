// Copyright 2026 Google LLC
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

mod auth;
mod client_v1;
mod client_v2;
mod connection;
mod server_v1;
mod server_v2;
#[cfg(any(feature = "blaze", feature = "soong"))]
mod test_certs;

#[allow(missing_docs)]
pub mod v1 {
    use crate::v1::{Http3Client, Http3Server};
    use crate::{Http3Error, PacketReceiver, PacketSender};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    use std::sync::Arc;
    use unified_protocol_common::get_network_io;
    use unified_protocol_common::UdpSocket;

    pub async fn new_client(
        socket_addr: SocketAddr,
        local_addr: Option<IpAddr>,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Client>, Http3Error> {
        let bind_addr = if let Some(ip) = local_addr {
            SocketAddr::new(ip, 0)
        } else if socket_addr.is_ipv4() {
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)), 0)
        } else {
            SocketAddr::new(IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0)), 0)
        };
        let socket = get_network_io().bind_and_connect(bind_addr, socket_addr).await?;
        new_client_with_socket(socket, auth_mode)
    }

    pub fn new_client_with_socket(
        socket: Arc<dyn UdpSocket>,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Client>, Http3Error> {
        let peer_addr = socket.peer_addr()?;
        let local_addr = socket.local_addr()?;
        let sender = Box::new(socket.clone());
        let receiver = Box::new(socket);
        new_client_with_packet_io(sender, receiver, local_addr, peer_addr, auth_mode)
    }

    pub fn new_client_with_packet_io(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        peer_addr: SocketAddr,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Client>, Http3Error> {
        let client = super::client_v1::QuicheHttp3Client::new(
            packet_sender,
            packet_receiver,
            local_addr,
            peer_addr,
            auth_mode,
        )?;
        Ok(Box::new(client))
    }

    pub async fn new_server(
        socket_addr: SocketAddr,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Server>, Http3Error> {
        let socket = get_network_io().bind_udp_socket(socket_addr).await?;
        new_server_with_socket(socket, auth_mode)
    }

    pub fn new_server_with_socket(
        socket: Arc<dyn UdpSocket>,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Server>, Http3Error> {
        let local_addr = socket.local_addr()?;
        let sender = Box::new(socket.clone());
        let receiver = Box::new(socket);
        new_server_with_packet_io(sender, receiver, local_addr, auth_mode)
    }

    pub fn new_server_with_packet_io(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Server>, Http3Error> {
        let server = super::server_v1::QuicheHttp3Server::new(
            packet_sender,
            packet_receiver,
            local_addr,
            auth_mode,
        )?;
        Ok(Box::new(server))
    }
}

#[allow(missing_docs)]
pub mod v2 {
    use crate::v2::{Http3Client, Http3Server};
    use crate::{Http3Error, PacketReceiver, PacketSender};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
    use std::sync::Arc;
    use unified_protocol_common::get_network_io;
    use unified_protocol_common::UdpSocket;

    // TODO: For authentication and dedupping, pass the following as 0-RTT data.
    //   1) Session ID (right now it's called dedupe hint)
    //   2) identity hint
    //   3) Encrypted identity token (A byte array)
    //   4) device name + device type
    /// Creates a new QuicheHttp3Client to connect to the specified remote peer address.
    ///
    /// # Arguments
    ///
    /// * `socket_addr` - The address of the remote peer to connect to.
    pub async fn new_client(
        socket_addr: SocketAddr,
        local_addr: Option<IpAddr>,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Client>, Http3Error> {
        let bind_addr = if let Some(ip) = local_addr {
            SocketAddr::new(ip, 0)
        } else if socket_addr.is_ipv4() {
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)), 0)
        } else {
            SocketAddr::new(IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0)), 0)
        };
        let socket = get_network_io().bind_and_connect(bind_addr, socket_addr).await?;
        new_client_with_socket(socket, auth_mode)
    }

    /// Creates a new QuicheHttp3Client using an existing UDP socket.
    ///
    /// The socket must be **bound** to a local address and **connected** to a remote peer address.
    ///
    /// # Arguments
    ///
    /// * `socket` - The connected UDP socket.
    pub fn new_client_with_socket(
        socket: Arc<dyn UdpSocket>,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Client>, Http3Error> {
        let peer_addr = socket.peer_addr()?;
        let local_addr = socket.local_addr()?;
        let sender = Box::new(socket.clone());
        let receiver = Box::new(socket);
        new_client_with_packet_io(sender, receiver, local_addr, peer_addr, auth_mode)
    }

    /// Creates a new QuicheHttp3Client with custom packet I/O.
    ///
    /// # Arguments
    ///
    /// * `packet_sender` - The interface for sending packets.
    /// * `packet_receiver` - The interface for receiving packets.
    /// * `local_addr` - The local address of the client.
    /// * `peer_addr` - The address of the remote peer.
    pub fn new_client_with_packet_io(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        peer_addr: SocketAddr,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Client>, Http3Error> {
        let client = super::client_v2::QuicheHttp3Client::new(
            packet_sender,
            packet_receiver,
            local_addr,
            peer_addr,
            auth_mode,
        )?;
        Ok(Box::new(client))
    }

    /// Creates a new QuicheHttp3Server bound to the specified local address.
    ///
    /// # Arguments
    ///
    /// * `socket_addr` - The local address to bind to.
    pub async fn new_server(
        socket_addr: SocketAddr,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Server>, Http3Error> {
        let socket = get_network_io().bind_udp_socket(socket_addr).await?;
        new_server_with_socket(socket, auth_mode)
    }

    /// Creates a new QuicheHttp3Server using an existing UDP socket.
    ///
    /// The socket must be **bound** to a local address.
    ///
    /// # Arguments
    ///
    /// * `socket` - The bound UDP socket.
    pub fn new_server_with_socket(
        socket: Arc<dyn UdpSocket>,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Server>, Http3Error> {
        // Ensure the socket is bound.
        let local_addr = socket.local_addr()?;
        let sender = Box::new(socket.clone());
        let receiver = Box::new(socket);
        new_server_with_packet_io(sender, receiver, local_addr, auth_mode)
    }

    /// Creates a new QuicheHttp3Server with custom packet I/O.
    ///
    /// # Arguments
    ///
    /// * `packet_sender` - The interface for sending packets.
    /// * `packet_receiver` - The interface for receiving packets.
    /// * `local_addr` - The local address the server is bound to.
    pub fn new_server_with_packet_io(
        packet_sender: Box<dyn PacketSender>,
        packet_receiver: Box<dyn PacketReceiver>,
        local_addr: SocketAddr,
        auth_mode: crate::AuthMode,
    ) -> Result<Box<dyn Http3Server>, Http3Error> {
        let server = super::server_v2::QuicheHttp3Server::new(
            packet_sender,
            packet_receiver,
            local_addr,
            auth_mode,
        )?;
        Ok(Box::new(server))
    }
}

use crate::Http3Error;

/// Default value for max_idle_timeout transport parameter.
const QUICHE_IDLE_TIMEOUT_MS: u64 = 300_000;

/// Default value for these transport parameters:
/// - initial_max_data
/// - initial_max_stream_data_bidi_local
/// - initial_max_stream_data_bidi_remote
/// - initial_max_stream_data_uni
const QUICHE_MAX_INCOMING_BUFFER_SIZE: u64 = 1000000;

/// Default value for initial_max_streams_bidi transport parameter.
const MAX_CONCURRENT_STREAM_SIZE: u64 = 100;

const QUICHE_UDP_PAYLOAD_SIZE: usize = 1452;

/// The size of the buffer used to receive individual UDP packets from the network.
/// Should be safely larger than the expected MTU (QUICHE_UDP_PAYLOAD_SIZE).
const UDP_RECV_BUFFER_SIZE: usize = 8 * 1024;

/// The size of buffer used to stream chunks of HTTP bodies (like files) into the QUIC layer.
/// Larger chunks increase throughput at the cost of higher memory usage per active stream.
const STREAM_CHUNK_SIZE: usize = 64 * 1024;

impl From<quiche::Error> for Http3Error {
    fn from(e: quiche::Error) -> Self {
        Http3Error::ProtocolSpecificError(e.to_string())
    }
}

impl From<quiche::h3::Error> for Http3Error {
    fn from(e: quiche::h3::Error) -> Self {
        match e {
            quiche::h3::Error::StreamBlocked => Http3Error::StreamBlocked,
            quiche::h3::Error::TransportError(quiche::Error::StreamLimit) => {
                Http3Error::StreamLimit
            }
            _ => Http3Error::ProtocolSpecificError(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests;

/// Maximum size of a control message in bytes.
pub const MAX_CONTROL_MESSAGE_SIZE: usize = 2048;
