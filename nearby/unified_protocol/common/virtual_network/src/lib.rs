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

//! In-memory virtual network routing and UDP socket simulation for tests.

use async_trait::async_trait;
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use tokio::sync::mpsc;
use tokio::sync::Mutex as TokioMutex;
use unified_protocol_common::{NetworkIO, UdpSocket};

static GLOBAL_ROUTINGS: Mutex<Vec<Weak<VirtualNetworkRouting>>> = Mutex::new(Vec::new());
static GLOBAL_IP_SUFFIX: AtomicU32 = AtomicU32::new(1);

type PacketSender = mpsc::Sender<(Vec<u8>, SocketAddr)>;
type UnspecifiedSocketsMap = HashMap<(u64, u16), PacketSender>;

fn get_global_unspecified_sockets() -> &'static Mutex<UnspecifiedSocketsMap> {
    static INSTANCE: OnceLock<Mutex<UnspecifiedSocketsMap>> = OnceLock::new();
    INSTANCE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Coordinates packet routing between in-memory virtual UDP sockets.
#[derive(Debug)]
#[allow(clippy::type_complexity)]
pub struct VirtualNetworkRouting {
    /// Registry of bound sockets: (IP, Port) -> Packet Sender
    pub sockets: Mutex<HashMap<SocketAddr, mpsc::Sender<(Vec<u8>, SocketAddr)>>>,
    /// Allocator for ephemeral ports
    next_ephemeral_port: AtomicU16,
    /// Registry of allocated IP addresses on this routing instance mapped to Device ID
    pub allocated_ips: Mutex<HashMap<IpAddr, u64>>,
    /// Whether this is an IPv6 network
    pub is_ipv6: bool,
}

impl Default for VirtualNetworkRouting {
    fn default() -> Self {
        Self {
            sockets: Mutex::new(HashMap::new()),
            next_ephemeral_port: AtomicU16::new(49152), // Ephemeral port range start
            allocated_ips: Mutex::new(HashMap::new()),
            is_ipv6: false,
        }
    }
}

impl VirtualNetworkRouting {
    /// Creates a new `VirtualNetworkRouting` wrapped in an `Arc`.
    pub fn new() -> Arc<Self> {
        Self::new_with_ipv6(false)
    }

    /// Creates a new `VirtualNetworkRouting` wrapped in an `Arc`, optionally as an IPv6 network.
    pub fn new_with_ipv6(is_ipv6: bool) -> Arc<Self> {
        let routing = Self { is_ipv6, ..Default::default() };
        let routing = Arc::new(routing);
        let mut list = GLOBAL_ROUTINGS.lock().unwrap_or_else(|e| e.into_inner());
        list.push(Arc::downgrade(&routing));
        routing
    }

    /// Allocates a new ephemeral port.
    pub fn allocate_port(&self) -> u16 {
        self.next_ephemeral_port.fetch_add(1, Ordering::SeqCst)
    }

    /// Allocates a unique IP address on this network mapped to a device ID.
    pub fn allocate_ip(&self, device_id: u64) -> IpAddr {
        let suffix = GLOBAL_IP_SUFFIX.fetch_add(1, Ordering::SeqCst);
        let ip = if self.is_ipv6 {
            IpAddr::V6(std::net::Ipv6Addr::new(
                0xfd00,
                0,
                0,
                0,
                0,
                0,
                (suffix >> 16) as u16,
                (suffix & 0xffff) as u16,
            ))
        } else {
            let subnet_octet = ((suffix / 254) + 1) as u8;
            let host_octet = ((suffix % 254) + 1) as u8;
            IpAddr::V4(std::net::Ipv4Addr::new(192, 168, subnet_octet, host_octet))
        };
        let _ = self.allocated_ips.lock().unwrap_or_else(|e| e.into_inner()).insert(ip, device_id);
        ip
    }
}

/// Finds the active VirtualNetworkRouting containing the given IP.
pub fn find_routing_by_ip(ip: IpAddr) -> Option<Arc<VirtualNetworkRouting>> {
    let routings_guard = GLOBAL_ROUTINGS.lock().unwrap_or_else(|e| e.into_inner());
    for weak_routing in routings_guard.iter() {
        if let Some(routing) = weak_routing.upgrade() {
            let is_contained = {
                let allocated = routing.allocated_ips.lock().unwrap_or_else(|e| e.into_inner());
                allocated.contains_key(&ip)
            };
            if is_contained {
                return Some(routing);
            }
        }
    }
    None
}

/// In-memory UDP socket implementing `crate::UdpSocket`.
#[derive(Debug)]
pub struct VirtualUdpSocket {
    routing: Arc<VirtualNetworkRouting>,
    local_addr: SocketAddr,
    peer_addr: Mutex<Option<SocketAddr>>,
    receiver: TokioMutex<mpsc::Receiver<(Vec<u8>, SocketAddr)>>,
    device_id: Option<u64>,
}

#[async_trait]
impl UdpSocket for VirtualUdpSocket {
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> io::Result<usize> {
        let dest = if let Some(peer) = *self.peer_addr.lock().unwrap_or_else(|e| e.into_inner()) {
            if target != peer {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Socket is connected to a different peer",
                ));
            }
            peer
        } else {
            target
        };

        let routing = find_routing_by_ip(dest.ip());
        let Some(routing) = routing else {
            // Simulate packet drop if the destination IP is not part of any virtual network routing instance
            return Ok(buf.len());
        };

        #[allow(clippy::expect_used)]
        let device_id = {
            let allocated = routing.allocated_ips.lock().unwrap_or_else(|e| e.into_inner());
            allocated.get(&dest.ip()).cloned()
        }
        .expect("The destination IP must have been allocated a device ID if find_routing_by_ip returned Some(routing)");

        let sender = {
            let sockets = routing.sockets.lock().unwrap_or_else(|e| e.into_inner());
            sockets.get(&dest).cloned()
        };

        let sender = sender.or_else(|| {
            let unspecified =
                get_global_unspecified_sockets().lock().unwrap_or_else(|e| e.into_inner());
            let s = unspecified.get(&(device_id, dest.port())).cloned();
            eprintln!(
                "[VirtualNetwork] Lookup unspecified socket: device_id={}, port={}, found={}",
                device_id,
                dest.port(),
                s.is_some()
            );
            s
        });

        if let Some(sender) = sender {
            let from_addr = if self.local_addr.ip().is_unspecified() {
                let our_ip = if let Some(dev_id) = self.device_id {
                    let routing_ip = {
                        let allocated =
                            routing.allocated_ips.lock().unwrap_or_else(|e| e.into_inner());
                        allocated.iter().find(|(_, &id)| id == dev_id).map(|(&ip, _)| ip)
                    };
                    routing_ip.or_else(|| {
                        let allocated =
                            self.routing.allocated_ips.lock().unwrap_or_else(|e| e.into_inner());
                        allocated.iter().find(|(_, &id)| id == dev_id).map(|(&ip, _)| ip)
                    })
                } else {
                    None
                };
                SocketAddr::new(our_ip.unwrap_or(self.local_addr.ip()), self.local_addr.port())
            } else {
                self.local_addr
            };

            let packet = buf.to_vec();
            eprintln!(
                "[VirtualNetwork] send_to: from={}, to={}, len={}",
                from_addr,
                dest,
                packet.len()
            );
            let _ = sender.send((packet, from_addr)).await;
            Ok(buf.len())
        } else {
            // Simulate packet drop
            eprintln!(
                "[VirtualNetwork] send_to DROP: from={}, to={}, len={}",
                self.local_addr,
                dest,
                buf.len()
            );
            Ok(buf.len())
        }
    }

    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let mut rx = self.receiver.lock().await;
        loop {
            if let Some((packet, sender_addr)) = rx.recv().await {
                {
                    let peer_addr_lock = self.peer_addr.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(peer) = *peer_addr_lock {
                        if sender_addr != peer {
                            eprintln!("[VirtualNetwork] recv_from DISCARD (peer mismatch): local={}, sender={}, peer={}", self.local_addr, sender_addr, peer);
                            continue; // Discard packet from other sender and keep waiting
                        }
                    }
                }
                let len = std::cmp::min(buf.len(), packet.len());
                if let (Some(dest_slice), Some(src_slice)) = (buf.get_mut(..len), packet.get(..len))
                {
                    dest_slice.copy_from_slice(src_slice);
                }
                eprintln!(
                    "[VirtualNetwork] recv_from: local={}, remote={}, len={}",
                    self.local_addr, sender_addr, len
                );
                return Ok((len, sender_addr));
            } else {
                return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "Socket closed"));
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.local_addr)
    }

    fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.peer_addr
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "Socket not connected"))
    }
}

impl Drop for VirtualUdpSocket {
    fn drop(&mut self) {
        let mut sockets = self.routing.sockets.lock().unwrap_or_else(|e| e.into_inner());
        let _ = sockets.remove(&self.local_addr);
        drop(sockets);

        if self.local_addr.ip().is_unspecified() {
            if let Some(dev_id) = self.device_id {
                let mut unspecified =
                    get_global_unspecified_sockets().lock().unwrap_or_else(|e| e.into_inner());
                let _ = unspecified.remove(&(dev_id, self.local_addr.port()));
            }
        }
    }
}

/// In-memory network IO implementing `crate::NetworkIO`.
#[derive(Debug, Clone)]
pub struct VirtualNetworkIO {
    routing: Arc<VirtualNetworkRouting>,
    device_id: u64,
}

impl VirtualNetworkIO {
    /// Creates a new `VirtualNetworkIO` instance.
    pub fn new(routing: Arc<VirtualNetworkRouting>, device_id: u64) -> Self {
        Self { routing, device_id }
    }
}

impl NetworkIO for VirtualNetworkIO {
    fn bind_udp_socket(&self, addr: SocketAddr) -> Result<Arc<dyn UdpSocket>, io::Error> {
        let mut sockets = self.routing.sockets.lock().unwrap_or_else(|e| e.into_inner());

        let port = if addr.port() == 0 { self.routing.allocate_port() } else { addr.port() };
        let bound_addr = SocketAddr::new(addr.ip(), port);

        if sockets.contains_key(&bound_addr) {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, "Address already in use"));
        }

        let device_id = self.device_id;
        eprintln!("[VirtualNetwork] bind_udp_socket: addr={addr:?}, device_id={device_id}");

        if bound_addr.ip().is_unspecified() {
            let unspecified =
                get_global_unspecified_sockets().lock().unwrap_or_else(|e| e.into_inner());
            if unspecified.contains_key(&(device_id, port)) {
                return Err(io::Error::new(io::ErrorKind::AddrInUse, "Address already in use"));
            }
        }

        let (tx, rx) = mpsc::channel(100);
        let _ = sockets.insert(bound_addr, tx.clone());

        if bound_addr.ip().is_unspecified() {
            let mut unspecified =
                get_global_unspecified_sockets().lock().unwrap_or_else(|e| e.into_inner());
            let _ = unspecified.insert((device_id, port), tx);
            eprintln!(
                "[VirtualNetwork] Bound unspecified socket: device_id={device_id}, port={port}"
            );
        }

        Ok(Arc::new(VirtualUdpSocket {
            routing: self.routing.clone(),
            local_addr: bound_addr,
            peer_addr: Mutex::new(None),
            receiver: TokioMutex::new(rx),
            device_id: Some(device_id),
        }))
    }

    fn bind_and_connect(
        &self,
        local_addr: SocketAddr,
        remote_addr: SocketAddr,
    ) -> Result<Arc<dyn UdpSocket>, io::Error> {
        let mut sockets = self.routing.sockets.lock().unwrap_or_else(|e| e.into_inner());

        let port =
            if local_addr.port() == 0 { self.routing.allocate_port() } else { local_addr.port() };
        let bound_addr = SocketAddr::new(local_addr.ip(), port);

        if sockets.contains_key(&bound_addr) {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, "Address already in use"));
        }

        let device_id = self.device_id;
        eprintln!(
            "[VirtualNetwork] bind_and_connect: local_addr={local_addr:?}, remote_addr={remote_addr:?}, device_id={device_id}"
        );

        if bound_addr.ip().is_unspecified() {
            let unspecified =
                get_global_unspecified_sockets().lock().unwrap_or_else(|e| e.into_inner());
            if unspecified.contains_key(&(device_id, port)) {
                return Err(io::Error::new(io::ErrorKind::AddrInUse, "Address already in use"));
            }
        }

        let (tx, rx) = mpsc::channel(100);
        let _ = sockets.insert(bound_addr, tx.clone());

        if bound_addr.ip().is_unspecified() {
            let mut unspecified =
                get_global_unspecified_sockets().lock().unwrap_or_else(|e| e.into_inner());
            let _ = unspecified.insert((device_id, port), tx);
            eprintln!(
                "[VirtualNetwork] Bound unspecified socket (connected): device_id={device_id}, port={port}"
            );
        }

        Ok(Arc::new(VirtualUdpSocket {
            routing: self.routing.clone(),
            local_addr: bound_addr,
            peer_addr: Mutex::new(Some(remote_addr)),
            receiver: TokioMutex::new(rx),
            device_id: Some(device_id),
        }))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn test_allocate_ip_v4_by_default() {
        let routing = VirtualNetworkRouting::new();
        let ip1 = routing.allocate_ip(1);
        let ip2 = routing.allocate_ip(2);
        assert!(ip1.is_ipv4());
        assert!(ip2.is_ipv4());
        assert_ne!(ip1, ip2);
    }

    #[test]
    fn test_allocate_ip_v6_when_configured() {
        let routing = VirtualNetworkRouting::new_with_ipv6(true);
        let ip1 = routing.allocate_ip(1);
        let ip2 = routing.allocate_ip(2);
        assert!(ip1.is_ipv6());
        assert!(ip2.is_ipv6());
        assert_ne!(ip1, ip2);
    }

    #[test]
    fn test_cross_routing_ip_uniqueness() {
        let routing1 = VirtualNetworkRouting::new();
        let routing2 = VirtualNetworkRouting::new();
        let ip1 = routing1.allocate_ip(1);
        let ip2 = routing2.allocate_ip(2);
        assert_ne!(ip1, ip2);
    }

    #[tokio::test]
    async fn test_send_to_allocated_ip_works() {
        let routing = VirtualNetworkRouting::new();
        let ip1 = routing.allocate_ip(1);
        let ip2 = routing.allocate_ip(2);
        let io1 = VirtualNetworkIO::new(routing.clone(), 1);
        let io2 = VirtualNetworkIO::new(routing, 2);

        let socket1 = io1.bind_udp_socket(SocketAddr::new(ip1, 0)).unwrap();
        let socket2 = io2.bind_udp_socket(SocketAddr::new(ip2, 0)).unwrap();
        let socket2_addr = socket2.local_addr().unwrap();

        let data = b"hello";
        let _ = socket1.send_to(data, socket2_addr).await.unwrap();

        let mut buf = [0u8; 10];
        let (len, sender) = socket2.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..len], data);
        assert_eq!(sender, socket1.local_addr().unwrap());
    }

    #[tokio::test]
    async fn test_network_isolation_send_to() {
        let routing1 = VirtualNetworkRouting::new();
        let ip1 = routing1.allocate_ip(1); // 192.168.1.1
        let io1 = VirtualNetworkIO::new(routing1, 1);
        let socket1 = io1.bind_udp_socket(SocketAddr::new(ip1, 0)).unwrap();

        let routing2 = VirtualNetworkRouting::new();
        let _unused_ip = routing2.allocate_ip(1); // 192.168.1.1
        let ip2 = routing2.allocate_ip(2); // 192.168.1.2
        let io2 = VirtualNetworkIO::new(routing2, 2);
        let socket2 = io2.bind_udp_socket(SocketAddr::new(ip2, 0)).unwrap();
        let socket2_addr = socket2.local_addr().unwrap();

        // Even if we register a sender for socket2_addr in routing1's sockets map manually,
        // because ip2 is not in routing1's allocated_ips, the packet must be dropped in send_to.
        let (tx, mut rx) = mpsc::channel(100);
        {
            let mut sockets = io1.routing.sockets.lock().unwrap_or_else(|e| e.into_inner());
            let _ = sockets.insert(socket2_addr, tx);
        }

        let data = b"isolated";
        let sent = socket1.send_to(data, socket2_addr).await.unwrap();
        assert_eq!(sent, data.len());

        // Ensure receiver rx gets nothing because of the allocated_ips check dropping it.
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn test_send_to_fallback_allocated_ips() {
        let routing1 = VirtualNetworkRouting::new_with_ipv6(false);
        let routing2 = VirtualNetworkRouting::new_with_ipv6(false);

        let ip1 = routing1.allocate_ip(1);
        let ip2 = routing2.allocate_ip(2);

        let io1 = VirtualNetworkIO::new(routing1, 1);
        let io2 = VirtualNetworkIO::new(routing2, 2);

        let socket1 = io1
            .bind_udp_socket(SocketAddr::new(
                std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
                0,
            ))
            .unwrap();
        let socket1_port = socket1.local_addr().unwrap().port();

        let socket2 = io2.bind_udp_socket(SocketAddr::new(ip2, 0)).unwrap();
        let socket2_addr = socket2.local_addr().unwrap();

        let data = b"multi-homed-packet";
        let _ = socket1.send_to(data, socket2_addr).await.unwrap();

        let mut buf = [0u8; 32];
        let (len, sender) = socket2.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..len], data);
        assert_eq!(sender, SocketAddr::new(ip1, socket1_port));
    }
}
