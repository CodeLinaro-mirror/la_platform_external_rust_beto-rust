// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! BLE-specific network emulation running over a physical point-to-point connection.
//!
//! Implements version and flags negotiation (setup protocol), random IPv6 ULA generation,
//! and UDP packet multiplexing/demultiplexing over the physical socket.

use crate::medium::{
    ConnectionMedium, MediumWriter, Network, NetworkInfo, NetworkRole, NetworkType, PhysicalSocket,
};
use async_trait::async_trait;
use rand::Rng;
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, Weak};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use unified_protocol_common::UdpSocket;

pub(crate) const DEFAULT_BLE_SERVER_PORT: u16 = 443;

/// A map of active virtual UDP sockets registered by their local port.
type SocketsMap = HashMap<u16, mpsc::Sender<(Vec<u8>, SocketAddr)>>;

/// Shared thread-safe state representing active sockets and IP configuration on the BLE network.
struct BleNetworkShared {
    /// Registry of all virtual sockets created on this network.
    sockets: Mutex<SocketsMap>,
    /// Local randomly generated IPv6 ULA address.
    local_ip: IpAddr,
    /// Remote randomly generated IPv6 ULA address.
    remote_ip: IpAddr,
}

/// A BLE network wrapper that runs over a `PhysicalSocket` (L2CAP CoC or GATT).
///
/// It handles setup protocol negotiation, generates IPv6 local/remote addresses, and
/// multiplexes/demultiplexes UDP packets.
#[allow(dead_code)]
pub struct BleNetwork {
    /// Shared state across the network and its spawned sockets.
    shared: Arc<BleNetworkShared>,
    /// Thread-safe reference to the physical socket writer.
    writer: MediumWriter,
    /// Ownership of the underlying physical connection to keep it alive.
    socket: Option<Box<dyn PhysicalSocket>>,
    network_role: NetworkRole,
    /// Background packet reading task.
    read_task: JoinHandle<()>,
}

#[allow(dead_code)]
impl BleNetwork {
    /// Creates a new `BleNetwork` wrapping the given physical socket.
    ///
    /// Runs the BLE setup protocol (negotiating version and flags), generates
    /// random ULA IPv6 addresses for local and remote devices, and spawns the background
    /// read loop to multiplex UDP datagrams.
    pub async fn new(
        socket: Box<dyn PhysicalSocket>,
        network_role: NetworkRole,
    ) -> Result<Self, io::Error> {
        let reader = socket.reader();
        let writer = socket.writer();

        // 1. Perform BLE Setup Protocol Handshake
        {
            let mut reader_guard = reader.0.lock().await;
            let mut writer_guard = writer.0.lock().await;

            match network_role {
                NetworkRole::Client => {
                    // Send supported version: version 0, flags 0
                    // Framed with a 2-byte big-endian length prefix (value 4)
                    let mut client_msg = Vec::with_capacity(6);
                    client_msg.extend_from_slice(&4u16.to_be_bytes());
                    client_msg.extend_from_slice(&0x00_00_00_00u32.to_be_bytes());
                    writer_guard.write_all(&client_msg).await?;
                    writer_guard.flush().await?;

                    // Read server's 32-bit response
                    let mut server_resp = [0u8; 4];
                    let _ = reader_guard.read_exact(&mut server_resp).await?;
                    let resp_val = u32::from_be_bytes(server_resp);
                    let chosen_version = (resp_val >> 24) as u8;
                    let chosen_flags = resp_val & 0xFFFFFF;

                    if chosen_version != 0 || chosen_flags != 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!(
                                "Unsupported version/flags chosen by server: version={chosen_version}, flags={chosen_flags}",
                            ),
                        ));
                    }
                }
                NetworkRole::Host => {
                    // Read 2-byte length prefix
                    let mut len_bytes = [0u8; 2];
                    let _ = reader_guard.read_exact(&mut len_bytes).await?;
                    let length = u16::from_be_bytes(len_bytes) as usize;

                    if length == 0 || length % 4 != 0 || length > 1024 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("Invalid setup protocol message length: {length}",),
                        ));
                    }

                    // Read client supported versions/flags
                    let mut payload = vec![0u8; length];
                    let _ = reader_guard.read_exact(&mut payload).await?;

                    // Find version 0
                    let mut found_v0 = false;
                    for chunk in payload.chunks_exact(4) {
                        #[allow(clippy::indexing_slicing)]
                        let val = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                        let version = (val >> 24) as u8;
                        if version == 0 {
                            found_v0 = true;
                            break;
                        }
                    }

                    if !found_v0 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "Client does not support setup protocol version 0",
                        ));
                    }

                    // Respond with version 0, flags 0
                    let server_resp = 0x00_00_00_00u32.to_be_bytes();
                    writer_guard.write_all(&server_resp).await?;
                    writer_guard.flush().await?;
                }
            }
        }

        // 2. Generate IPv6 ULA Addresses (fd00::/8 range)
        let mut rng = rand::thread_rng();
        let mut global_id = [0u8; 5];
        rng.fill(&mut global_id);

        let mut local_interface_id = [0u8; 8];
        rng.fill(&mut local_interface_id);

        let mut remote_interface_id = [0u8; 8];
        rng.fill(&mut remote_interface_id);

        let local_ip = generate_ula(&global_id, &local_interface_id);
        let remote_ip = generate_ula(&global_id, &remote_interface_id);

        let shared =
            Arc::new(BleNetworkShared { sockets: Mutex::new(HashMap::new()), local_ip, remote_ip });

        // 3. Spawn Background Read Task for Datagram Dispatching
        let shared_clone = shared.clone();
        let read_task = tokio::spawn(async move {
            let mut reader_guard = reader.0.lock().await;
            loop {
                let res = Self::read_and_dispatch(&mut *reader_guard, &shared_clone).await;
                if let Err(e) = res {
                    log::warn!("BleNetwork read loop error: {e:?}");
                    break;
                }
            }
            let mut sockets = shared_clone.sockets.lock().unwrap_or_else(|p| p.into_inner());
            sockets.clear();
        });

        Ok(Self { shared, writer, socket: Some(socket), network_role, read_task })
    }

    pub fn take_socket(&mut self) -> Option<Box<dyn PhysicalSocket>> {
        self.socket.take()
    }

    /// Reads exactly one UDP-wrapped packet from the physical stream and dispatches it.
    async fn read_and_dispatch<R: tokio::io::AsyncRead + Unpin + ?Sized>(
        reader: &mut R,
        shared: &Arc<BleNetworkShared>,
    ) -> io::Result<()> {
        // Read 8-byte UDP header
        let mut header = [0u8; 8];
        let _ = reader.read_exact(&mut header).await?;

        let source_port = u16::from_be_bytes([header[0], header[1]]);
        let dest_port = u16::from_be_bytes([header[2], header[3]]);
        let length = u16::from_be_bytes([header[4], header[5]]);

        if length < 8 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid UDP packet length: {length}"),
            ));
        }

        let payload_len = (length - 8) as usize;
        let mut payload = vec![0u8; payload_len];
        let _ = reader.read_exact(&mut payload).await?;

        let sockets = shared.sockets.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(tx) = sockets.get(&dest_port).cloned() {
            let source_addr = SocketAddr::new(shared.remote_ip, source_port);
            let _ = tx.try_send((payload, source_addr));
        }

        Ok(())
    }
}

impl std::fmt::Debug for BleNetwork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BleNetwork").finish()
    }
}

#[async_trait]
impl Network for BleNetwork {
    fn network_info(&self) -> NetworkInfo {
        let network_type = if let Some(socket) = self.socket.as_ref() {
            match socket.medium() {
                ConnectionMedium::BleGatt => NetworkType::Gatt,
                _ => NetworkType::L2cap,
            }
        } else {
            NetworkType::L2cap
        };
        NetworkInfo {
            network_type,
            network_role: self.network_role,
            ip_address: self.shared.local_ip,
            scope_id: None,
        }
    }

    fn create_udp_socket(&self, port: u16) -> io::Result<Arc<dyn UdpSocket>> {
        let (tx, rx) = mpsc::channel(100);
        {
            let mut sockets = self.shared.sockets.lock().unwrap_or_else(|p| p.into_inner());
            let _ = sockets.insert(port, tx);
        }

        Ok(Arc::new(BleUdpSocket {
            local_port: port,
            writer: self.writer.clone(),
            rx: tokio::sync::Mutex::new(rx),
            peer_addr: Mutex::new(None),
            shared: Arc::downgrade(&self.shared),
        }))
    }

    async fn teardown(&mut self) {
        self.read_task.abort();
        let _ = self.socket.take();
    }
}

impl Drop for BleNetwork {
    fn drop(&mut self) {
        self.read_task.abort();
    }
}

/// Helper to generate a Unique Local IPv6 Address (ULA) in the fd00::/8 range.
#[allow(dead_code)]
fn generate_ula(global_id: &[u8; 5], interface_id: &[u8; 8]) -> IpAddr {
    let mut bytes = [0u8; 16];
    bytes[0] = 0xfd;
    bytes[1..6].copy_from_slice(global_id);
    bytes[6..8].copy_from_slice(&[0u8; 2]); // Subnet ID is zero
    bytes[8..16].copy_from_slice(interface_id);
    IpAddr::V6(std::net::Ipv6Addr::from(bytes))
}

/// Concrete implementation of `UdpSocket` for the BleNetwork.
struct BleUdpSocket {
    local_port: u16,
    writer: MediumWriter,
    rx: tokio::sync::Mutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
    peer_addr: Mutex<Option<SocketAddr>>,
    shared: Weak<BleNetworkShared>,
}

impl std::fmt::Debug for BleUdpSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BleUdpSocket").field("local_port", &self.local_port).finish()
    }
}

#[async_trait]
impl UdpSocket for BleUdpSocket {
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> io::Result<usize> {
        if buf.len() > 1200 {
            // Silently dropped and not sent over the BLE link.
            return Ok(buf.len());
        }

        *self.peer_addr.lock().unwrap_or_else(|p| p.into_inner()) = Some(target);

        let mut packet = Vec::with_capacity(8 + buf.len());
        packet.extend_from_slice(&self.local_port.to_be_bytes());
        packet.extend_from_slice(&target.port().to_be_bytes());
        packet.extend_from_slice(&((8 + buf.len()) as u16).to_be_bytes());
        packet.extend_from_slice(&0u16.to_be_bytes());
        packet.extend_from_slice(buf);

        let mut writer_guard = self.writer.0.lock().await;
        writer_guard.write_all(&packet).await?;
        writer_guard.flush().await?;
        Ok(buf.len())
    }

    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let mut rx = self.rx.lock().await;
        if let Some((payload, addr)) = rx.recv().await {
            *self.peer_addr.lock().unwrap_or_else(|p| p.into_inner()) = Some(addr);
            let len = std::cmp::min(buf.len(), payload.len());
            if let (Some(b_slice), Some(p_slice)) = (buf.get_mut(..len), payload.get(..len)) {
                b_slice.copy_from_slice(p_slice);
            }
            Ok((len, addr))
        } else {
            Err(io::Error::new(io::ErrorKind::ConnectionAborted, "Socket closed"))
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        let shared = self
            .shared
            .upgrade()
            .ok_or_else(|| io::Error::new(io::ErrorKind::AddrNotAvailable, "Network dropped"))?;
        Ok(SocketAddr::new(shared.local_ip, self.local_port))
    }

    fn peer_addr(&self) -> io::Result<SocketAddr> {
        let shared = self
            .shared
            .upgrade()
            .ok_or_else(|| io::Error::new(io::ErrorKind::AddrNotAvailable, "Network dropped"))?;
        if let Some(addr) = *self.peer_addr.lock().unwrap_or_else(|p| p.into_inner()) {
            Ok(addr)
        } else {
            Ok(SocketAddr::new(shared.remote_ip, DEFAULT_BLE_SERVER_PORT))
        }
    }
}

impl Drop for BleUdpSocket {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade() {
            let mut sockets = shared.sockets.lock().unwrap_or_else(|p| p.into_inner());
            let _ = sockets.remove(&self.local_port);
        }
    }
}
