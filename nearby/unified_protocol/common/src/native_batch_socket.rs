// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![allow(unsafe_code)]

use crate::UdpSocket;
use async_trait::async_trait;
use crossbeam_queue::ArrayQueue;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

const MAX_BATCH_PACKETS: usize = 64;
const MAX_PACKET_SIZE: usize = 2048;
const BUFFER_POOL_SIZE: usize = 1024;
static SOCKET_BUFFER_SIZE: libc::c_int = 4 * 1024 * 1024;

/// Thread-safe, lock-free packet buffer pool backed by crossbeam_queue::ArrayQueue.
#[derive(Debug, Clone)]
pub struct PacketPool {
    pool: Arc<ArrayQueue<Vec<u8>>>,
}

impl PacketPool {
    /// Creates a new `PacketPool` with the specified capacity.
    pub fn new(capacity: usize) -> Self {
        let queue = ArrayQueue::new(capacity * 2);
        for _ in 0..capacity {
            let _ = queue.push(vec![0u8; MAX_PACKET_SIZE]);
        }
        Self { pool: Arc::new(queue) }
    }

    /// Acquires a packet buffer from the pool, allocating a new one if empty.
    pub fn acquire(&self) -> Vec<u8> {
        if let Some(buf) = self.pool.pop() {
            return buf;
        }
        vec![0u8; MAX_PACKET_SIZE]
    }

    /// Releases a packet buffer back to the pool.
    pub fn release(&self, mut buf: Vec<u8>) {
        if buf.capacity() < MAX_PACKET_SIZE {
            buf.resize(MAX_PACKET_SIZE, 0);
        }
        let _ = self.pool.push(buf);
    }
}

#[cfg(unix)]
fn set_socket_buffers(socket: &std::net::UdpSocket) {
    use std::os::unix::io::AsRawFd;
    let fd = socket.as_raw_fd();
    // SAFETY: `fd` is a valid open socket descriptor.
    // `SO_SNDBUF` and `SO_RCVBUF` expect `optval` to point to an integer buffer
    // size and `optlen` to match its size. `SOCKET_BUFFER_SIZE` is a valid integer
    // and its pointer and length are valid for the duration of the `setsockopt`
    // call.
    unsafe {
        let _ = libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            std::ptr::addr_of!(SOCKET_BUFFER_SIZE).cast(),
            std::mem::size_of_val(&SOCKET_BUFFER_SIZE) as libc::socklen_t,
        );
        let _ = libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVBUF,
            std::ptr::addr_of!(SOCKET_BUFFER_SIZE).cast(),
            std::mem::size_of_val(&SOCKET_BUFFER_SIZE) as libc::socklen_t,
        );
    }
}

#[cfg(windows)]
fn set_socket_buffers(socket: &std::net::UdpSocket) {
    use std::os::windows::io::{AsRawSocket, RawSocket};
    let handle = socket.as_raw_socket();
    // SAFETY: `handle` is a valid open socket handle. `ws2_32.dll` exports `setsockopt` matching
    // the system signature. Winsock `SO_SNDBUF` and `SO_RCVBUF` expect `optval` to point to
    // a `c_int` and `optlen` to equal `sizeof(c_int)`. `buf_size` is a valid `c_int` whose pointer
    // and size are valid for the duration of the call.
    unsafe {
        #[link(name = "ws2_32")]
        extern "system" {
            fn setsockopt(
                s: RawSocket,
                level: i32,
                optname: i32,
                optval: *const i8,
                optlen: i32,
            ) -> i32;
        }
        let buf_size = SOCKET_BUFFER_SIZE;
        let optval = std::ptr::addr_of!(buf_size).cast();
        let optlen = std::mem::size_of_val(&buf_size) as i32;
        const SOL_SOCKET: i32 = 0xffff;
        const SO_SNDBUF: i32 = 0x1001;
        const SO_RCVBUF: i32 = 0x1002;
        let _ = setsockopt(handle, SOL_SOCKET, SO_SNDBUF, optval, optlen);
        let _ = setsockopt(handle, SOL_SOCKET, SO_RCVBUF, optval, optlen);
    }
}

#[cfg(not(any(unix, windows)))]
fn set_socket_buffers(_socket: &std::net::UdpSocket) {}

/// Packet container containing a reusable buffer, data length, and socket address.
pub struct PacketItem {
    /// Reusable packet payload buffer.
    pub buffer: Vec<u8>,
    /// Length of valid payload data in buffer.
    pub len: usize,
    /// Destination or source socket address.
    pub addr: SocketAddr,
}

/// High-performance native batched UDP socket implementation.
///
/// On Linux and Android, this socket uses high-efficiency `sendmmsg` and `recvmmsg`
/// system calls to process multiple UDP packets per system call.
/// On other platforms, it falls back to std `recv_from` and `send_to` loops
/// backed by a zero-allocation `PacketPool`.
#[derive(Debug)]
pub struct NativeBatchUdpSocket {
    socket: Arc<std::net::UdpSocket>,
    closed: Arc<AtomicBool>,
    send_tx: UnboundedSender<PacketItem>,
    recv_rx: Arc<tokio::sync::Mutex<UnboundedReceiver<PacketItem>>>,
    pool: PacketPool,
    send_thread: Option<std::thread::JoinHandle<()>>,
    recv_thread: Option<std::thread::JoinHandle<()>>,
}

impl NativeBatchUdpSocket {
    /// Binds a `NativeBatchUdpSocket` to the given local address.
    pub fn bind(addr: SocketAddr) -> io::Result<Self> {
        let std_socket = std::net::UdpSocket::bind(addr)?;
        set_socket_buffers(&std_socket);

        let socket = Arc::new(std_socket);
        let closed = Arc::new(AtomicBool::new(false));
        let (send_tx, send_rx) = unbounded_channel::<PacketItem>();
        let (recv_tx, recv_rx) = unbounded_channel::<PacketItem>();
        let recv_rx = Arc::new(tokio::sync::Mutex::new(recv_rx));
        let pool = PacketPool::new(BUFFER_POOL_SIZE);

        // Spawn sendmmsg TX background worker thread
        let send_thread = {
            let socket_clone = socket.clone();
            let closed_clone = closed.clone();
            let pool_clone = pool.clone();
            std::thread::Builder::new().name("native-batch-tx".to_string()).spawn(move || {
                Self::send_worker_loop(socket_clone, send_rx, closed_clone, pool_clone);
            })?
        };

        // Spawn recvmmsg RX background worker thread
        let recv_thread = {
            let socket_clone = socket.clone();
            let closed_clone = closed.clone();
            let pool_clone = pool.clone();
            std::thread::Builder::new().name("native-batch-rx".to_string()).spawn(move || {
                Self::recv_worker_loop(socket_clone, recv_tx, closed_clone, pool_clone);
            })?
        };

        Ok(Self {
            socket,
            closed,
            send_tx,
            recv_rx,
            pool,
            send_thread: Some(send_thread),
            recv_thread: Some(recv_thread),
        })
    }

    /// Binds a `NativeBatchUdpSocket` to `local_addr` and connects to `remote_addr`.
    pub fn bind_and_connect(local_addr: SocketAddr, remote_addr: SocketAddr) -> io::Result<Self> {
        let std_socket = std::net::UdpSocket::bind(local_addr)?;
        std_socket.connect(remote_addr)?;
        set_socket_buffers(&std_socket);

        let socket = Arc::new(std_socket);
        let closed = Arc::new(AtomicBool::new(false));
        let (send_tx, send_rx) = unbounded_channel::<PacketItem>();
        let (recv_tx, recv_rx) = unbounded_channel::<PacketItem>();
        let recv_rx = Arc::new(tokio::sync::Mutex::new(recv_rx));
        let pool = PacketPool::new(BUFFER_POOL_SIZE);

        // Spawn sendmmsg TX background worker thread
        let send_thread = {
            let socket_clone = socket.clone();
            let closed_clone = closed.clone();
            let pool_clone = pool.clone();
            std::thread::Builder::new().name("native-batch-tx".to_string()).spawn(move || {
                Self::send_worker_loop(socket_clone, send_rx, closed_clone, pool_clone);
            })?
        };

        // Spawn recvmmsg RX background worker thread
        let recv_thread = {
            let socket_clone = socket.clone();
            let closed_clone = closed.clone();
            let pool_clone = pool.clone();
            std::thread::Builder::new().name("native-batch-rx".to_string()).spawn(move || {
                Self::recv_worker_loop(socket_clone, recv_tx, closed_clone, pool_clone);
            })?
        };

        Ok(Self {
            socket,
            closed,
            send_tx,
            recv_rx,
            pool,
            send_thread: Some(send_thread),
            recv_thread: Some(recv_thread),
        })
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn send_worker_loop(
        socket: Arc<std::net::UdpSocket>,
        mut send_rx: UnboundedReceiver<PacketItem>,
        closed: Arc<AtomicBool>,
        pool: PacketPool,
    ) {
        use std::os::unix::io::AsRawFd;
        let fd = socket.as_raw_fd();
        let is_connected = socket.peer_addr().is_ok();

        // SAFETY: `iovec`, `sockaddr_storage`, and `mmsghdr` POD structs are safe to zero-initialize.
        let mut iovecs: [libc::iovec; MAX_BATCH_PACKETS] = unsafe { std::mem::zeroed() };
        let mut sockaddrs: [libc::sockaddr_storage; MAX_BATCH_PACKETS] =
            unsafe { std::mem::zeroed() };
        let mut mmsg_vec: [libc::mmsghdr; MAX_BATCH_PACKETS] = unsafe { std::mem::zeroed() };

        for (mmsg, iovec) in mmsg_vec.iter_mut().zip(iovecs.iter_mut()) {
            mmsg.msg_hdr.msg_iov = std::ptr::addr_of_mut!(*iovec).cast();
            mmsg.msg_hdr.msg_iovlen = 1;
        }

        let mut batch: Vec<PacketItem> = Vec::with_capacity(MAX_BATCH_PACKETS);

        while !closed.load(Ordering::Relaxed) {
            batch.clear();
            match send_rx.blocking_recv() {
                Some(first) => {
                    batch.push(first);
                    while batch.len() < MAX_BATCH_PACKETS {
                        if let Ok(next) = send_rx.try_recv() {
                            batch.push(next);
                        } else {
                            break;
                        }
                    }
                }
                None => break,
            }

            if batch.is_empty() {
                continue;
            }

            let batch_len = batch.len();
            for (((item, sockaddr), iovec), mmsg) in batch
                .iter()
                .zip(sockaddrs.iter_mut())
                .zip(iovecs.iter_mut())
                .zip(mmsg_vec.iter_mut())
            {
                let addr_len = match item.addr {
                    SocketAddr::V4(v4) => {
                        let sin = storage_as_sin(sockaddr);
                        sin.sin_family = libc::AF_INET as libc::sa_family_t;
                        sin.sin_port = v4.port().to_be();
                        sin.sin_addr.s_addr = u32::from(*v4.ip()).to_be();
                        std::mem::size_of::<libc::sockaddr_in>()
                    }
                    SocketAddr::V6(v6) => {
                        let sin6 = storage_as_sin6(sockaddr);
                        sin6.sin6_family = libc::AF_INET6 as libc::sa_family_t;
                        sin6.sin6_port = v6.port().to_be();
                        sin6.sin6_addr.s6_addr = v6.ip().octets();
                        sin6.sin6_scope_id = v6.scope_id();
                        std::mem::size_of::<libc::sockaddr_in6>()
                    }
                };

                iovec.iov_base = item.buffer.as_ptr() as *mut libc::c_void;
                iovec.iov_len = item.len;

                mmsg.msg_hdr.msg_iov = std::ptr::addr_of_mut!(*iovec).cast();
                mmsg.msg_hdr.msg_iovlen = 1;
                if !is_connected {
                    mmsg.msg_hdr.msg_name = std::ptr::addr_of_mut!(*sockaddr).cast();
                    mmsg.msg_hdr.msg_namelen = addr_len as libc::socklen_t;
                } else {
                    mmsg.msg_hdr.msg_name = std::ptr::null_mut();
                    mmsg.msg_hdr.msg_namelen = 0;
                }
            }

            // SAFETY: `fd` is a valid socket descriptor and `mmsg_vec` contains valid batch message headers.
            let res = unsafe { libc::sendmmsg(fd, mmsg_vec.as_mut_ptr(), batch_len as u32, 0) };
            if res < 0 {
                let err = std::io::Error::last_os_error();
                log::warn!("NativeBatchUdpSocket sendmmsg error: {err:?}");
            } else if (res as usize) < batch_len {
                log::warn!("NativeBatchUdpSocket sendmmsg sent partial batch: {res}/{batch_len}");
            }

            for item in batch.drain(..) {
                pool.release(item.buffer);
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    fn send_worker_loop(
        socket: Arc<std::net::UdpSocket>,
        mut send_rx: UnboundedReceiver<PacketItem>,
        closed: Arc<AtomicBool>,
        pool: PacketPool,
    ) {
        let is_connected = socket.peer_addr().is_ok();
        let mut batch: Vec<PacketItem> = Vec::with_capacity(MAX_BATCH_PACKETS);

        while !closed.load(Ordering::Relaxed) {
            batch.clear();
            match send_rx.blocking_recv() {
                Some(first) => {
                    batch.push(first);
                    while batch.len() < MAX_BATCH_PACKETS {
                        if let Ok(next) = send_rx.try_recv() {
                            batch.push(next);
                        } else {
                            break;
                        }
                    }
                }
                None => break,
            }

            for item in batch.drain(..) {
                if let Some(buf) = item.buffer.get(..item.len) {
                    if is_connected {
                        let _ = socket.send(buf);
                    } else {
                        let _ = socket.send_to(buf, item.addr);
                    }
                }
                pool.release(item.buffer);
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn recv_worker_loop(
        socket: Arc<std::net::UdpSocket>,
        recv_tx: UnboundedSender<PacketItem>,
        closed: Arc<AtomicBool>,
        pool: PacketPool,
    ) {
        use std::os::unix::io::AsRawFd;
        let fd = socket.as_raw_fd();
        let peer_addr_opt = socket.peer_addr().ok();

        // SAFETY: `iovec`, `sockaddr_storage`, and `mmsghdr` POD structs are safe to zero-initialize.
        let mut iovecs: [libc::iovec; MAX_BATCH_PACKETS] = unsafe { std::mem::zeroed() };
        let mut sockaddrs: [libc::sockaddr_storage; MAX_BATCH_PACKETS] =
            unsafe { std::mem::zeroed() };
        let mut mmsg_vec: [libc::mmsghdr; MAX_BATCH_PACKETS] = unsafe { std::mem::zeroed() };

        for ((iovec, mmsg), sockaddr) in
            iovecs.iter_mut().zip(mmsg_vec.iter_mut()).zip(sockaddrs.iter_mut())
        {
            iovec.iov_len = MAX_PACKET_SIZE;
            mmsg.msg_hdr.msg_iov = std::ptr::addr_of_mut!(*iovec).cast();
            mmsg.msg_hdr.msg_iovlen = 1;
            mmsg.msg_hdr.msg_name = std::ptr::addr_of_mut!(*sockaddr).cast();
        }

        let mut pooled_bufs: Vec<Vec<u8>> = Vec::with_capacity(MAX_BATCH_PACKETS);

        while !closed.load(Ordering::Relaxed) {
            pooled_bufs.clear();
            for (iovec, mmsg) in iovecs.iter_mut().zip(mmsg_vec.iter_mut()) {
                let mut buf = pool.acquire();
                if buf.len() < MAX_PACKET_SIZE {
                    buf.resize(MAX_PACKET_SIZE, 0);
                }
                iovec.iov_base = buf.as_mut_ptr() as *mut libc::c_void;
                mmsg.msg_hdr.msg_namelen =
                    std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
                pooled_bufs.push(buf);
            }

            // SAFETY: `fd` is a valid socket descriptor and `mmsg_vec` contains valid target buffer headers.
            let ret = unsafe {
                libc::recvmmsg(
                    fd,
                    mmsg_vec.as_mut_ptr(),
                    MAX_BATCH_PACKETS as u32,
                    libc::MSG_WAITFORONE,
                    std::ptr::null_mut(),
                )
            };

            if ret > 0 {
                let count = ret as usize;

                for (buf, (mmsg, sockaddr)) in
                    pooled_bufs.drain(..count).zip(mmsg_vec.iter().zip(sockaddrs.iter()))
                {
                    let bytes_len = mmsg.msg_len as usize;
                    if bytes_len > 0 {
                        let addr = if let Some(peer) = peer_addr_opt {
                            peer
                        } else {
                            parse_sockaddr_storage(sockaddr, mmsg.msg_hdr.msg_namelen as usize)
                                .unwrap_or(SocketAddr::from(([0, 0, 0, 0], 0)))
                        };
                        match recv_tx.send(PacketItem { buffer: buf, len: bytes_len, addr }) {
                            Ok(_) => {}
                            Err(err) => pool.release(err.0.buffer),
                        }
                    } else {
                        pool.release(buf);
                    }
                }

                for buf in pooled_bufs.drain(..) {
                    pool.release(buf);
                }
            } else {
                for buf in pooled_bufs.drain(..) {
                    pool.release(buf);
                }

                if closed.load(Ordering::Relaxed) {
                    break;
                }

                if ret < 0 {
                    let err = std::io::Error::last_os_error();
                    eprintln!("NativeBatchUdpSocket recvmmsg error: {err:?}, exiting recv loop");
                    break;
                }

                std::thread::yield_now();
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    fn recv_worker_loop(
        socket: Arc<std::net::UdpSocket>,
        recv_tx: UnboundedSender<PacketItem>,
        closed: Arc<AtomicBool>,
        pool: PacketPool,
    ) {
        while !closed.load(Ordering::Relaxed) {
            let mut buf = pool.acquire();
            if let Ok((n, addr)) = socket.recv_from(&mut buf) {
                let _ = recv_tx.send(PacketItem { buffer: buf, len: n, addr });
            } else {
                pool.release(buf);
            }
        }
    }
}

#[async_trait]
impl UdpSocket for NativeBatchUdpSocket {
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> io::Result<usize> {
        let len = buf.len();
        if len > MAX_PACKET_SIZE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("packet size {} exceeds MAX_PACKET_SIZE {}", buf.len(), MAX_PACKET_SIZE),
            ));
        }
        let mut packet_buf = self.pool.acquire();
        if let Some(dest) = packet_buf.get_mut(..len) {
            dest.copy_from_slice(buf);
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "packet buffer acquired from pool is smaller than packet size",
            ));
        }

        self.send_tx
            .send(PacketItem { buffer: packet_buf, len, addr: target })
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "send worker closed"))?;
        Ok(len)
    }

    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let mut rx_guard = self.recv_rx.lock().await;
        match rx_guard.recv().await {
            Some(packet) => {
                let to_copy = std::cmp::min(buf.len(), packet.len);
                if let (Some(dest), Some(src)) =
                    (buf.get_mut(..to_copy), packet.buffer.get(..to_copy))
                {
                    dest.copy_from_slice(src);
                }
                self.pool.release(packet.buffer);
                Ok((to_copy, packet.addr))
            }
            None => Err(io::Error::new(io::ErrorKind::BrokenPipe, "recv worker closed")),
        }
    }

    fn try_recv_from(&self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        if let Ok(mut guard) = self.recv_rx.try_lock() {
            if let Ok(packet) = guard.try_recv() {
                let to_copy = std::cmp::min(buf.len(), packet.len);
                if let (Some(dest), Some(src)) =
                    (buf.get_mut(..to_copy), packet.buffer.get(..to_copy))
                {
                    dest.copy_from_slice(src);
                }
                self.pool.release(packet.buffer);
                return Ok(Some((to_copy, packet.addr)));
            }
        }
        Ok(None)
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.socket.peer_addr()
    }
}

#[cfg(unix)]
fn shutdown_socket(socket: &std::net::UdpSocket) {
    use std::os::unix::io::AsRawFd;
    // SAFETY: `socket.as_raw_fd()` is a valid open socket descriptor.
    unsafe {
        let _ = libc::shutdown(socket.as_raw_fd(), libc::SHUT_RDWR);
    }
}

#[cfg(windows)]
fn shutdown_socket(socket: &std::net::UdpSocket) {
    use std::os::windows::io::{AsRawSocket, RawSocket};
    // SAFETY: `socket.as_raw_socket()` is a valid open socket handle.
    unsafe {
        #[link(name = "ws2_32")]
        extern "system" {
            fn shutdown(s: RawSocket, how: i32) -> i32;
        }
        let _ = shutdown(socket.as_raw_socket(), 2 /* SD_BOTH */);
    }
}

#[cfg(not(any(unix, windows)))]
fn shutdown_socket(_socket: &std::net::UdpSocket) {}

#[cfg(unix)]
fn disconnect_socket(socket: &std::net::UdpSocket) {
    use std::os::unix::io::AsRawFd;
    // SAFETY: `socket.as_raw_fd()` is a valid open socket descriptor.
    // Calling `connect` with `AF_UNSPEC` disassociates a connected UDP socket in POSIX.
    unsafe {
        let mut addr: libc::sockaddr = std::mem::zeroed();
        addr.sa_family = libc::AF_UNSPEC as libc::sa_family_t;
        let _ = libc::connect(
            socket.as_raw_fd(),
            std::ptr::addr_of!(addr),
            std::mem::size_of::<libc::sockaddr>() as libc::socklen_t,
        );
    }
}

#[cfg(windows)]
fn disconnect_socket(socket: &std::net::UdpSocket) {
    use std::os::windows::io::{AsRawSocket, RawSocket};
    // SAFETY: `socket.as_raw_socket()` is a valid open socket handle.
    // Calling `connect` with `AF_UNSPEC` (0) disassociates a connected UDP socket in Winsock.
    unsafe {
        #[link(name = "ws2_32")]
        extern "system" {
            fn connect(s: RawSocket, name: *const i8, namelen: i32) -> i32;
        }
        let addr: [u8; 16] = [0; 16];
        let _ = connect(socket.as_raw_socket(), addr.as_ptr().cast(), 16);
    }
}

#[cfg(not(any(unix, windows)))]
fn disconnect_socket(_socket: &std::net::UdpSocket) {}

fn wake_up_recv_thread(socket: &std::net::UdpSocket) {
    if socket.peer_addr().is_ok() {
        disconnect_socket(socket);
    }
    if let Ok(addr) = socket.local_addr() {
        let (target, target_addr) = match addr {
            SocketAddr::V4(v4) => (
                "127.0.0.1:0",
                SocketAddr::V4(std::net::SocketAddrV4::new(
                    if v4.ip().is_unspecified() { std::net::Ipv4Addr::LOCALHOST } else { *v4.ip() },
                    v4.port(),
                )),
            ),
            SocketAddr::V6(v6) => (
                "[::1]:0",
                SocketAddr::V6(std::net::SocketAddrV6::new(
                    if v6.ip().is_unspecified() { std::net::Ipv6Addr::LOCALHOST } else { *v6.ip() },
                    v6.port(),
                    v6.flowinfo(),
                    v6.scope_id(),
                )),
            ),
        };
        if let Ok(dummy) = std::net::UdpSocket::bind(target) {
            let _ = dummy.send_to(&[0u8], target_addr);
        }
    }
}

impl Drop for NativeBatchUdpSocket {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);

        // Unblock send_worker_loop by sending a dummy item down send_tx
        let dummy_target = SocketAddr::from(([127, 0, 0, 1], 0));
        let _ = self.send_tx.send(PacketItem { buffer: Vec::new(), len: 0, addr: dummy_target });

        // Unblock recv_worker_loop by sending a dummy packet to the socket.
        wake_up_recv_thread(&self.socket);
        shutdown_socket(&self.socket);

        if let Some(handle) = self.send_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.recv_thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn storage_as_sin(storage: &mut libc::sockaddr_storage) -> &mut libc::sockaddr_in {
    // SAFETY: `sockaddr_storage` is aligned and large enough to hold `sockaddr_in`.
    unsafe { &mut *std::ptr::addr_of_mut!(*storage).cast() }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn storage_as_sin6(storage: &mut libc::sockaddr_storage) -> &mut libc::sockaddr_in6 {
    // SAFETY: `sockaddr_storage` is aligned and large enough to hold `sockaddr_in6`.
    unsafe { &mut *std::ptr::addr_of_mut!(*storage).cast() }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn parse_sockaddr_storage(storage: &libc::sockaddr_storage, _len: usize) -> Option<SocketAddr> {
    // SAFETY: `storage` is a valid reference to a `sockaddr_storage` structure.
    unsafe {
        if storage.ss_family == libc::AF_INET as libc::sa_family_t {
            let sin = *std::ptr::addr_of!(*storage).cast::<libc::sockaddr_in>();
            let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
            let port = u16::from_be(sin.sin_port);
            Some(SocketAddr::V4(std::net::SocketAddrV4::new(ip, port)))
        } else if storage.ss_family == libc::AF_INET6 as libc::sa_family_t {
            let sin6 = *std::ptr::addr_of!(*storage).cast::<libc::sockaddr_in6>();
            let ip = std::net::Ipv6Addr::from(sin6.sin6_addr.s6_addr);
            let port = u16::from_be(sin6.sin6_port);
            Some(SocketAddr::V6(std::net::SocketAddrV6::new(
                ip,
                port,
                sin6.sin6_flowinfo,
                sin6.sin6_scope_id,
            )))
        } else {
            None
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_sockaddr_storage_v6_scope_id() {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            // SAFETY: `sockaddr_storage` POD struct is safe to zero-initialize.
            let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
            let sin6 = storage_as_sin6(&mut storage);
            sin6.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            sin6.sin6_port = 8080u16.to_be();
            sin6.sin6_scope_id = 42;
            sin6.sin6_flowinfo = 7;

            let parsed =
                parse_sockaddr_storage(&storage, std::mem::size_of::<libc::sockaddr_in6>());
            assert!(matches!(parsed, Some(SocketAddr::V6(_))));
            if let Some(SocketAddr::V6(v6)) = parsed {
                assert_eq!(v6.port(), 8080);
                assert_eq!(v6.scope_id(), 42);
                assert_eq!(v6.flowinfo(), 7);
            }
        }
    }

    #[tokio::test]
    async fn test_native_batch_udp_socket_bind_and_connect() {
        let receiver = NativeBatchUdpSocket::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let receiver_addr = receiver.local_addr().unwrap();

        let sender =
            NativeBatchUdpSocket::bind_and_connect("127.0.0.1:0".parse().unwrap(), receiver_addr)
                .unwrap();
        let sender_addr = sender.local_addr().unwrap();

        let send_data = b"hello batch socket";
        let _ = sender.send_to(send_data, receiver_addr).await.unwrap();

        let mut buf = [0u8; 100];
        let (n, from_addr) = receiver.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], send_data);
        assert_eq!(from_addr, sender_addr);
    }
}
