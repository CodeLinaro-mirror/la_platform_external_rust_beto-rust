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

mod coap_client;
mod coap_server;
mod utils;

pub use coap::client::ClientTransport;
pub use coap_client::UpCoapClient;
pub use coap_server::UpCoapServer;

use crate::{CoapClient, CoapServer};
use async_trait::async_trait;
use log::*;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::sync::mpsc::{Receiver, UnboundedReceiver, UnboundedSender};
use tokio::sync::Mutex as AsyncMutex;
use unified_protocol_common::AuthMode;

/// The sender at UDP packet receiver to send packets to UDP transport
pub type UdpPacketSender = UnboundedSender<(Vec<u8>, SocketAddr)>;
/// The receiver at the UDP transport to receive packets sent from UDP packet receiver
pub type UdpPacketReceiver = UnboundedReceiver<(Vec<u8>, SocketAddr)>;

/// The control message observe path
pub(crate) const COAP_CONTROL_OBSERVE_PATH: &str = "control_observer";

/// The control message path
pub(crate) const COAP_CONTROL_MESSAGE_PATH: &str = "control";

/// Creates a new CoAP UDP client
pub async fn new_udp_client(
    peer_addr: SocketAddr,
    _auth_mode: AuthMode,
) -> std::io::Result<Box<dyn CoapClient>> {
    // let the OS choose the port
    let socket = match peer_addr {
        SocketAddr::V6(_) => UdpSocket::bind("[::]:0").await?,
        SocketAddr::V4(_) => UdpSocket::bind("0.0.0.0:0").await?,
    };
    let transport = UdpClientTransport { socket, peer_addr: Some(peer_addr) };
    new_client(Box::new(transport), Role::UdpClient, _auth_mode)
        .await
        .map_err(std::io::Error::other)
}

/// Creates a new CoAP client
pub async fn new_client(
    transport: Box<dyn Transport>,
    role: Role,
    _auth_mode: AuthMode,
) -> Result<Box<dyn CoapClient>, String> {
    // TODO: handle _auth_mode
    Ok(Box::new(UpCoapClient::new(transport, role).await?))
}

/// Creates a new CoAP server which supports both UDP and customized transports
pub async fn new_server(
    addr: SocketAddr,
    socket_receiver: Option<Receiver<Box<dyn Transport>>>,
    _auth_mode: AuthMode,
) -> Result<Box<dyn CoapServer>, String> {
    // TODO: handle _auth_mode
    Ok(Box::new(UpCoapServer::new(Some(addr), socket_receiver).await?))
}

/// The media the server read from
#[derive(Debug, Clone, Copy)]
pub enum Role {
    /// UDP client
    UdpClient,
    /// UDP server
    UdpServer,
    /// Bluetooth l2cap client
    L2capClient,
    /// Bluetooth l2cap server
    L2capServer,
}

/// For wrapping UDP and L2CAP sockets
#[async_trait]
pub trait Transport: Send + Sync + 'static {
    /// Send a raw datagram to the specified target address.
    async fn send(&self, buf: &[u8]) -> std::io::Result<usize>;
    /// Receive a raw datagram.
    async fn recv(&self) -> std::io::Result<Vec<u8>>;
    /// Peer address
    fn peer_addr(&self) -> Option<SocketAddr> {
        None
    }
}

/// A UdpTransport for Unified Protocol
pub struct UdpClientTransport {
    /// A tokio UdpSocket
    pub socket: UdpSocket,
    /// Peer address
    pub peer_addr: Option<SocketAddr>,
}

#[async_trait]
impl Transport for UdpClientTransport {
    async fn recv(&self) -> std::io::Result<Vec<u8>> {
        let mut buf = Vec::with_capacity(u16::MAX as usize);
        let (_len, _addr) = self.socket.recv_buf_from(&mut buf).await?;
        let l = if buf.len() > 32 { 32 } else { buf.len() };
        trace!("received from {_addr:?}, {} bytes - {:?}", buf.len(), buf.get(..l));
        Ok(buf)
    }

    async fn send(&self, buf: &[u8]) -> std::io::Result<usize> {
        let target = self.peer_addr().ok_or("no peer_addr").map_err(std::io::Error::other)?;
        let l = if buf.len() > 32 { 32 } else { buf.len() };
        trace!("sending to {target:?}, {} bytes - {:?}", buf.len(), buf.get(..l));
        self.socket.send_to(buf, target).await
    }

    fn peer_addr(&self) -> Option<SocketAddr> {
        self.peer_addr
    }
}

/// A UdpServerTransport receives packets from a Receiver, used in server code.
pub struct UdpServerTransport {
    // TODO: AsyncMutex is to make UdpPacketReceiver mutable, check if there is other way to workaround.
    /// The receiver receives packets from the underlying layer which read packets from the UDP socket
    pub receiver: AsyncMutex<UdpPacketReceiver>,
    /// The UDP socket for sending packets
    pub socket: Arc<UdpSocket>,
    /// Peer address
    pub peer_addr: Option<SocketAddr>,
}

impl UdpServerTransport {
    async fn new(
        receiver: UdpPacketReceiver,
        socket: Arc<UdpSocket>,
        peer_addr: Option<SocketAddr>,
    ) -> Self {
        Self { receiver: AsyncMutex::new(receiver), socket, peer_addr }
    }
}

#[async_trait]
impl Transport for UdpServerTransport {
    async fn recv(&self) -> std::io::Result<Vec<u8>> {
        match self.receiver.lock().await.recv().await {
            Some((packet, _addr)) => {
                let l = if packet.len() > 32 { 32 } else { packet.len() };
                trace!("received from {_addr:?}, {} bytes - {:?}", packet.len(), packet.get(..l));
                Ok(packet)
            }
            None => Err(std::io::Error::other("channel closed")),
        }
    }

    async fn send(&self, buf: &[u8]) -> std::io::Result<usize> {
        let target = self.peer_addr().ok_or("no peer_addr").map_err(std::io::Error::other)?;
        let l = if buf.len() > 32 { 32 } else { buf.len() };
        trace!("sending to {target:?}, {} bytes - {:?}", buf.len(), buf.get(..l));
        self.socket.send_to(buf, target).await
    }

    fn peer_addr(&self) -> Option<SocketAddr> {
        self.peer_addr
    }
}
