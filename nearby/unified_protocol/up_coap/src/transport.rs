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
//
//

use crate::api::AuthMode;
use crate::api::UpCoapError;
use crate::common::{Role, TransportType};
use crate::tls::{StreamTls, Tls};
use async_trait::async_trait;
use log::{debug, trace};
use std::future::Future;

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::UdpSocket;
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::timeout;

/// For wrapping datagram sockets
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
    /// Get the transport type.
    fn get_type(&self) -> TransportType;
    /// Get the role.
    fn get_role(&self) -> Role;
    /// Set the role.
    fn set_role(&mut self, role: Role);
    /// Perform authentication if supported by the transport.
    async fn authenticate(&self, _auth_mode: AuthMode) -> Result<(), UpCoapError> {
        Ok(())
    }
    /// Exports TLS keying material.
    async fn export_tls_keying_material(
        &self,
        _out_len: usize,
        _label: &str,
    ) -> Result<Vec<u8>, UpCoapError>;
}

/// Combines an AsyncRead and an AsyncWrite object into a single type.
/// Each underlying component is protected by an AsyncMutex for safe shared access
/// across async tasks.
struct CombinedIo {
    reader: Arc<AsyncMutex<Box<dyn AsyncRead + Unpin + Send + 'static>>>,
    writer: Arc<AsyncMutex<Box<dyn AsyncWrite + Unpin + Send + 'static>>>,
}

impl CombinedIo {
    /// Creates a `CombinedIo` instance from a boxed AsyncRead and a boxed AsyncWrite.
    fn new(
        reader: Box<dyn AsyncRead + Unpin + Send + 'static>,
        writer: Box<dyn AsyncWrite + Unpin + Send + 'static>,
    ) -> Self {
        Self {
            reader: Arc::new(AsyncMutex::new(reader)),
            writer: Arc::new(AsyncMutex::new(writer)),
        }
    }
}

// Implement AsyncRead for CombinedIo
impl AsyncRead for CombinedIo {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let mut lock_fut = std::pin::pin!(this.reader.lock());
        let mut reader_guard = futures::ready!(lock_fut.as_mut().poll(cx));
        Pin::new(&mut **reader_guard).poll_read(cx, buf)
    }
}

// Implement AsyncWrite for CombinedIo
impl AsyncWrite for CombinedIo {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let mut lock_fut = std::pin::pin!(this.writer.lock());
        let mut writer_guard = futures::ready!(lock_fut.as_mut().poll(cx));
        Pin::new(&mut **writer_guard).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let mut lock_fut = std::pin::pin!(this.writer.lock());
        let mut writer_guard = futures::ready!(lock_fut.as_mut().poll(cx));
        Pin::new(&mut **writer_guard).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let mut lock_fut = std::pin::pin!(this.writer.lock());
        let mut writer_guard = futures::ready!(lock_fut.as_mut().poll(cx));
        Pin::new(&mut **writer_guard).poll_shutdown(cx)
    }
}

/// Wraps a stream-oriented reader and writer and implements Transport by parsing CoAP packets.
pub struct StreamTransport {
    reader: Arc<AsyncMutex<Box<dyn AsyncRead + Unpin + Send + 'static>>>,
    writer: Arc<AsyncMutex<Box<dyn AsyncWrite + Unpin + Send + 'static>>>,
    peer_addr: Option<SocketAddr>,
    max_message_size: AtomicU32,
    role: Role,
    /// An optional guard object that will be kept alive as long as this transport exists.
    _lifetime_guard: Option<Arc<dyn std::any::Any + Send + Sync>>,
    key_exporter: AsyncMutex<Option<Box<dyn crate::tls::KeyExporter + Send + Sync + 'static>>>,
}

impl StreamTransport {
    /// Creates a StreamTransport
    pub fn new(
        reader: Arc<AsyncMutex<Box<dyn AsyncRead + Unpin + Send + 'static>>>,
        writer: Arc<AsyncMutex<Box<dyn AsyncWrite + Unpin + Send + 'static>>>,
        peer_addr: Option<SocketAddr>,
    ) -> Self {
        Self {
            reader,
            writer,
            peer_addr,
            max_message_size: AtomicU32::new(512 * 1024), // Default
            role: Role::Client,
            _lifetime_guard: None,
            key_exporter: AsyncMutex::new(None),
        }
    }

    /// Sets an object that should be kept alive for the lifetime of this transport.
    pub fn set_lifetime_guard(&mut self, guard: Arc<dyn std::any::Any + Send + Sync>) {
        self._lifetime_guard = Some(guard);
    }

    /// Sets the maximum message size allowed for incoming packets.
    pub fn set_max_message_size(&self, size: u32) {
        self.max_message_size.store(size, Ordering::SeqCst);
    }

    /// Returns the maximum message size allowed for incoming packets.
    pub fn get_max_message_size(&self) -> u32 {
        self.max_message_size.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl Transport for StreamTransport {
    async fn send(&self, buf: &[u8]) -> std::io::Result<usize> {
        let mut writer = self.writer.lock().await;
        writer.write_all(buf).await?;
        writer.flush().await?;
        Ok(buf.len())
    }

    async fn recv(&self) -> std::io::Result<Vec<u8>> {
        let mut reader = self.reader.lock().await;
        let mut header_buf = [0u8; 1];
        let _ = reader.read_exact(&mut header_buf).await?;
        let len_tkl = header_buf[0];
        let tkl = (len_tkl & 0x0F) as usize;
        let mut len = (len_tkl >> 4) as usize;

        let mut packet = Vec::new();
        packet.push(len_tkl);

        match len {
            13 => {
                let mut ext = [0u8; 1];
                let _ = reader.read_exact(&mut ext).await?;
                packet.extend_from_slice(&ext);
                len = ext[0] as usize + 13;
            }
            14 => {
                let mut ext = [0u8; 2];
                let _ = reader.read_exact(&mut ext).await?;
                packet.extend_from_slice(&ext);
                len = u16::from_be_bytes(ext) as usize + 269;
            }
            15 => {
                let mut ext = [0u8; 4];
                let _ = reader.read_exact(&mut ext).await?;
                packet.extend_from_slice(&ext);
                len = u32::from_be_bytes(ext) as usize + 65805;
            }
            _ => {}
        }

        // Enforce max message size
        let max_size = self.max_message_size.load(Ordering::SeqCst) as usize;
        if len > max_size {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("Message too large: {len} bytes (max {max_size})"),
            ));
        }

        // RFC 8323: The Message Length field covers the Options, Payload Marker (if any), and Payload.
        // The CoAP message also includes a 1-byte Code and a Token.
        let remaining_len = 1 + tkl + len;
        let mut remaining = vec![0u8; remaining_len];
        let _ = reader.read_exact(&mut remaining).await?;
        packet.extend_from_slice(&remaining);
        Ok(packet)
    }

    fn peer_addr(&self) -> Option<SocketAddr> {
        self.peer_addr
    }

    fn get_type(&self) -> TransportType {
        TransportType::Stream
    }

    fn get_role(&self) -> Role {
        self.role
    }

    fn set_role(&mut self, role: Role) {
        self.role = role;
    }

    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, UpCoapError> {
        let exporter_lock = self.key_exporter.lock().await;
        if let Some(exporter) = &*exporter_lock {
            exporter
                .export_keying_material(out_len, label)
                .map_err(|e| UpCoapError::TlsError(e.to_string()))
        } else {
            Err(UpCoapError::AuthenticationFailed("Transport not authenticated".to_string()))
        }
    }

    async fn authenticate(&self, auth_mode: AuthMode) -> Result<(), UpCoapError> {
        let orig_reader =
            std::mem::replace(&mut *self.reader.lock().await, Box::new(tokio::io::empty()));
        let orig_writer =
            std::mem::replace(&mut *self.writer.lock().await, Box::new(tokio::io::sink()));

        let (tls_reader, tls_writer, key_exporter) = StreamTls::authenticate(
            CombinedIo::new(orig_reader, orig_writer),
            auth_mode,
            self.role == Role::Client,
        )
        .await
        .map_err(|e| UpCoapError::AuthenticationFailed(e.to_string()))?;
        *self.reader.lock().await = tls_reader;
        *self.writer.lock().await = tls_writer;
        *self.key_exporter.lock().await = Some(key_exporter);
        Ok(())
    }
}

/// A UDP Transport for Unified Protocol
pub struct UdpTransport {
    /// A tokio UdpSocket
    pub socket: UdpSocket,
    /// Peer address
    pub peer_addr: Option<SocketAddr>,
    /// Role of the transport
    pub role: Role,
    /// TLS session
    tls: AsyncMutex<Option<Arc<Tls>>>,
}

impl UdpTransport {
    /// Creates a UdpTransport
    pub fn new(socket: UdpSocket, peer_addr: Option<SocketAddr>) -> Self {
        Self { socket, peer_addr, role: Role::Client, tls: AsyncMutex::new(None) }
    }
}

#[async_trait]
impl Transport for UdpTransport {
    async fn recv(&self) -> std::io::Result<Vec<u8>> {
        let mut buf = Vec::with_capacity(u16::MAX as usize);
        let (_len, _addr) = self.socket.recv_buf_from(&mut buf).await?;
        let l = buf.len().min(32);
        trace!("received from {_addr:?}, {} bytes - {:?}", buf.len(), buf.get(..l));
        Ok(buf)
    }

    async fn send(&self, buf: &[u8]) -> std::io::Result<usize> {
        let target = self.peer_addr().ok_or("no peer_addr").map_err(std::io::Error::other)?;
        let l = buf.len().min(32);
        trace!("sending to {target:?}, {} bytes - {:?}", buf.len(), buf.get(..l));
        self.socket.send_to(buf, target).await
    }

    fn peer_addr(&self) -> Option<SocketAddr> {
        self.peer_addr
    }

    fn get_type(&self) -> TransportType {
        TransportType::Datagram
    }

    fn get_role(&self) -> Role {
        self.role
    }

    fn set_role(&mut self, role: Role) {
        self.role = role;
    }

    async fn authenticate(&self, auth_mode: AuthMode) -> Result<(), UpCoapError> {
        let mut tls_lock = self.tls.lock().await;
        if tls_lock.is_some() {
            debug!("UDP TLS handshake is in progress or already done.");
            return Ok(());
        }

        debug!("Starting UDP TLS handshake (role={:?})", self.role);
        let tls = Arc::new(
            Tls::new(auth_mode, self.role == Role::Client)
                .map_err(|e| UpCoapError::AuthenticationFailed(e.to_string()))?,
        );
        *tls_lock = Some(tls.clone());

        do_datagram_authenticate(self, tls).await?;

        debug!("UDP TLS handshake complete");
        Ok(())
    }

    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, UpCoapError> {
        let tls_lock = self.tls.lock().await;
        if let Some(tls) = &*tls_lock {
            tls.export_keying_material(out_len, label)
                .map_err(|e| UpCoapError::TlsError(e.to_string()))
        } else {
            Err(UpCoapError::AuthenticationFailed("Transport not authenticated".to_string()))
        }
    }
}

/// Wraps l2cap (stream-based) reader/writer as a packet-io transport.
/// The struct is used to work with RFC7252 CoAP implementation.
pub struct L2capPacketIoTransport {
    reader: Arc<AsyncMutex<Box<dyn AsyncRead + Unpin + Send + 'static>>>,
    writer: Arc<AsyncMutex<Box<dyn AsyncWrite + Unpin + Send + 'static>>>,
    peer_addr: Option<SocketAddr>,
    role: Role,
    tls: AsyncMutex<Option<Arc<Tls>>>,
    /// An optional guard object that will be kept alive as long as this transport exists.
    _lifetime_guard: Option<Arc<dyn std::any::Any + Send + Sync>>,
}

impl L2capPacketIoTransport {
    /// Creates a L2capPacketIoTransport
    pub fn new(
        reader: Arc<AsyncMutex<Box<dyn AsyncRead + Unpin + Send + 'static>>>,
        writer: Arc<AsyncMutex<Box<dyn AsyncWrite + Unpin + Send + 'static>>>,
        peer_addr: Option<SocketAddr>,
        lifetime_guard: Option<Arc<dyn std::any::Any + Send + Sync>>,
    ) -> Self {
        Self {
            reader,
            writer,
            peer_addr,
            role: Role::Client,
            tls: AsyncMutex::new(None),
            _lifetime_guard: lifetime_guard,
        }
    }
}

#[async_trait]
impl Transport for L2capPacketIoTransport {
    async fn recv(&self) -> std::io::Result<Vec<u8>> {
        let mut reader_inner = self.reader.lock().await;
        // Read the 4-byte length prefix
        let len = reader_inner.read_u32().await? as usize;
        let mut buf = vec![0u8; len];
        // Read the actual datagram payload
        let _ = reader_inner.read_exact(&mut buf).await?;
        Ok(buf)
    }

    async fn send(&self, buf: &[u8]) -> std::io::Result<usize> {
        let mut writer_inner = self.writer.lock().await;
        // Write the 4-byte length prefix in big-endian
        writer_inner.write_u32(buf.len() as u32).await?;
        // Write the actual datagram payload
        writer_inner.write_all(buf).await?;
        Ok(buf.len())
    }

    fn peer_addr(&self) -> Option<SocketAddr> {
        self.peer_addr
    }

    fn get_type(&self) -> TransportType {
        TransportType::Datagram
    }

    fn get_role(&self) -> Role {
        self.role
    }

    fn set_role(&mut self, role: Role) {
        self.role = role;
    }

    async fn authenticate(&self, auth_mode: AuthMode) -> Result<(), UpCoapError> {
        let mut tls_lock = self.tls.lock().await;
        if tls_lock.is_some() {
            debug!("L2cap PacketIO TLS handshake is in progress or already done.");
            return Ok(());
        }

        debug!("Starting L2cap PacketIO TLS handshake (role={:?})", self.role);
        let tls = Arc::new(
            Tls::new(auth_mode, self.role == Role::Client)
                .map_err(|e| UpCoapError::AuthenticationFailed(e.to_string()))?,
        );
        *tls_lock = Some(tls.clone());

        do_datagram_authenticate(self, tls).await?;

        debug!("L2cap PacketIO TLS handshake complete");
        Ok(())
    }

    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, UpCoapError> {
        let tls_lock = self.tls.lock().await;
        if let Some(tls) = &*tls_lock {
            tls.export_keying_material(out_len, label)
                .map_err(|e| UpCoapError::TlsError(e.to_string()))
        } else {
            Err(UpCoapError::AuthenticationFailed("Transport not authenticated".to_string()))
        }
    }
}

/// Helper function to perform the TLS handshake for UDP/L2cap PacketIO transport.
/// Theoretically TLS should not be used with UDP, but we need to support it for L2CAP.
async fn do_datagram_authenticate(
    transport: &dyn Transport,
    tls: Arc<Tls>,
) -> Result<(), UpCoapError> {
    let start_time = std::time::Instant::now();
    let timeout_duration = std::time::Duration::from_secs(30);

    loop {
        if start_time.elapsed() > timeout_duration {
            return Err(UpCoapError::Timeout);
        }

        tls.step();
        if tls.has_error() {
            return Err(UpCoapError::AuthenticationFailed(
                tls.get_error().unwrap_or_else(|| "Unknown TLS error".to_string()),
            ));
        }

        let outgoing = tls.pull_network_data();
        if !outgoing.is_empty() {
            let _ = transport.send(&outgoing).await?;
        }

        if tls.is_handshake_done() {
            break;
        }

        // Pump network data inwards
        match timeout(Duration::from_millis(500), transport.recv()).await {
            Ok(Ok(packet)) => {
                if !packet.is_empty() {
                    tls.push_network_data(&packet)
                        .map_err(|e| UpCoapError::AuthenticationFailed(e.to_string()))?;
                }
            }
            Ok(Err(e)) => return Err(UpCoapError::IoError(e)),
            Err(_) => continue,
        }

        if tls.has_error() {
            return Err(UpCoapError::AuthenticationFailed(
                tls.get_error().unwrap_or_else(|| "Unknown TLS error".to_string()),
            ));
        }

        if tls.is_handshake_done() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    #![allow(clippy::indexing_slicing)]
    #![allow(clippy::useless_vec)]
    use super::*;
    use crate::rfc8323::{MessageClass, Packet, RequestType};
    use bytes::Bytes;
    use tokio::io::{duplex, AsyncWriteExt};

    fn wrap_stream(stream: tokio::io::DuplexStream) -> StreamTransport {
        let (reader, writer) = tokio::io::split(stream);
        StreamTransport::new(
            std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(reader))),
            std::sync::Arc::new(tokio::sync::Mutex::new(Box::new(writer))),
            None,
        )
    }

    #[tokio::test]
    async fn test_stream_transport_wrapper_parsing_normal_len() {
        let (client, server) = duplex(1024);
        let wrapper = wrap_stream(server);

        // RFC 8323 Packet: Code=1 (GET), Payload="hello" (5 bytes)
        // Total Length = 0 (TKL) + 5 (Payload) = 5
        // First byte: (5 << 4) | 0 = 0x50
        // Second byte: 0x01 (Code)
        // Rest: "hello"
        let mut data = vec![0x50, 0x01];
        data.extend_from_slice(b"hello");

        let mut client = client;
        client.write_all(&data).await.unwrap();

        let received = wrapper.recv().await.unwrap();
        assert_eq!(received, data);
    }

    #[tokio::test]
    async fn test_stream_transport_wrapper_parsing_ext_1_byte() {
        let (client, server) = duplex(1024);
        let wrapper = wrap_stream(server);

        // RFC 8323 Packet: TKL=2, Code=1 (GET), Payload=13 bytes
        // Total Length = 13 (Payload) = 13
        // First byte: (13 << 4) | 2 = 0xD2 (13 indicates 1-byte extension)
        // Extended Len byte: 13 - 13 = 0
        // Code byte: 0x01
        // Token: 2 bytes (0xAA, 0xBB)
        // Payload: 13 bytes of 'A'
        let mut data = vec![0xD2, 0x00, 0x01, 0xAA, 0xBB];
        data.extend_from_slice(&vec![b'A'; 13]);

        let mut client = client;
        client.write_all(&data).await.unwrap();

        let received = wrapper.recv().await.unwrap();
        assert_eq!(received, data);
    }

    #[tokio::test]
    async fn test_stream_transport_wrapper_parsing_ext_2_byte() {
        let (client, server) = duplex(2048);
        let wrapper = wrap_stream(server);

        // RFC 8323 Packet: TKL=0, Code=1 (GET), Payload=300 bytes
        // Total Length = 300 (Payload) = 300
        // First byte: (14 << 4) | 0 = 0xE0 (14 indicates 2-byte extension)
        // Extended Len: 300 - 269 = 31 (0x00, 0x1F)
        // Code byte: 0x01
        // Payload: 300 bytes of 'B'
        let mut data = vec![0xE0, 0x00, 0x1F, 0x01];
        data.extend_from_slice(&vec![b'B'; 300]);

        let mut client = client;
        client.write_all(&data).await.unwrap();

        let received = wrapper.recv().await.unwrap();
        assert_eq!(received, data);
    }

    #[tokio::test]
    async fn test_stream_transport_wrapper_multiple_packets() {
        let (client, server) = duplex(1024);
        let wrapper = wrap_stream(server);

        // Packet 1: Len=0, TKL=0, Code=1
        let packet1 = vec![0x00, 0x01];
        // Packet 2: Len=2 (2 bytes payload), TKL=0, Code=1, Payload="BC"
        let packet2 = vec![0x20, 0x01, b'B', b'C'];

        let mut client = client;
        client.write_all(&packet1).await.unwrap();
        client.write_all(&packet2).await.unwrap();

        let received1 = wrapper.recv().await.unwrap();
        assert_eq!(received1, packet1);

        let received2 = wrapper.recv().await.unwrap();
        assert_eq!(received2, packet2);
    }

    #[tokio::test]
    async fn test_stream_transport_wrapper_signaling_messages() {
        let (client, server) = duplex(1024);
        let wrapper = wrap_stream(server);

        // CSM Message (Code 7.01 = 0xE1), No Token, No Options
        // Length = 0.
        // Header: (0 << 4) | 0 = 0x00. Code: 0xE1.
        let csm = vec![0x00, 0xE1];

        // Ping Message (Code 7.02 = 0xE2), Token="ping" (4 bytes)
        // Length = 0.
        // Header: (0 << 4) | 4 = 0x04. Code: 0xE2. Token: "ping"
        let mut ping = vec![0x04, 0xE2];
        ping.extend_from_slice(b"ping");

        let mut client = client;
        client.write_all(&csm).await.unwrap();
        client.write_all(&ping).await.unwrap();

        let res1 = wrapper.recv().await.unwrap();
        assert_eq!(res1, csm);

        let res2 = wrapper.recv().await.unwrap();
        assert_eq!(res2, ping);
    }

    #[tokio::test]
    async fn test_stream_transport_wrapper_parsing_ext_4_byte() {
        // 4-byte extended length starts at 65805.
        // Let's use a payload of 66000 bytes.
        let payload_size = 66000;
        let (client, server) = duplex(payload_size + 1024);
        let wrapper = wrap_stream(server);

        // Total Length = 66000 (Payload) = 66000
        // First byte: (15 << 4) | 0 = 0xF0 (15 indicates 4-byte extension)
        // Extended Len: 66000 - 65805 = 195 (0x00, 0x00, 0x00, 0xC3)
        // Code: 0x01
        let mut data = vec![0xF0, 0x00, 0x00, 0x00, 0xC3, 0x01];
        data.extend_from_slice(&vec![b'Z'; payload_size]);

        let mut client = client;
        client.write_all(&data).await.unwrap();

        let received = wrapper.recv().await.unwrap();
        assert_eq!(received.len(), data.len());
        assert_eq!(received, data);
    }

    #[tokio::test]
    async fn test_stream_transport_wrapper_empty_message() {
        let (client, server) = duplex(1024);
        let wrapper = wrap_stream(server);

        // Empty message: Code=0. Length = 0.
        // Header: (0 << 4) | 0 = 0x00.
        let data = vec![0x00, 0x00];

        let mut client = client;
        client.write_all(&data).await.unwrap();

        let received = wrapper.recv().await.unwrap();
        assert_eq!(received, data);
    }

    #[tokio::test]
    async fn test_stream_transport_wrapper_partial_reads() {
        let (client, server) = duplex(1024);
        let wrapper = wrap_stream(server);

        // Total Length = 5 (Payload) = 5
        // Header: (5 << 4) | 0 = 0x50. Code=1, Payload="chunk"
        let data = vec![0x50, 0x01, b'c', b'h', b'u', b'n', b'k'];

        let _handle = tokio::spawn(async move {
            let mut client = client;
            for byte in data {
                let _ = client.write_all(&[byte]).await;
                tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
            }
        });

        let received = wrapper.recv().await.unwrap();
        assert_eq!(received.len(), 7);
        assert_eq!(&received[2..], b"chunk");
    }

    #[tokio::test]
    async fn test_stream_transport_wrapper_payload_marker() {
        let (client, server) = duplex(1024);
        let wrapper = wrap_stream(server);

        let mut packet = Packet::new();
        packet.header.code = MessageClass::Request(RequestType::Get);
        packet.payload = Bytes::copy_from_slice(b"hello");

        let data = packet.to_bytes().unwrap();

        let mut client = client;
        client.write_all(&data).await.unwrap();

        let received = wrapper.recv().await.unwrap();
        assert_eq!(received, data.to_vec());

        let parsed = Packet::from_bytes(Bytes::from(received)).unwrap();
        assert_eq!(&parsed.payload[..], b"hello");
    }
}
