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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![allow(unsafe_code)]

use crate::android::VM;
use log::{error, info};

/// Capacity of the local reference frame requested for JNI socket calls.
const JNI_LOCAL_FRAME_CAPACITY: i32 = 16;

/// Metadata buffer size and field offsets for UDP packet recv_from metadata.
/// Buffer layout (28 bytes total):
///   - [0..4]:   IP address length in bytes (4 for IPv4, 16 for IPv6)
///   - [4..20]:  IP address bytes (up to 16 bytes, padded/unused if IPv4)
///   - [20..24]: Port number (4-byte big-endian integer)
///   - [24..28]: IPv6 scope ID (4-byte big-endian integer)
const METADATA_BUF_SIZE: usize = 28;
const IP_LEN_OFFSET: usize = 0;
const IP_ADDR_OFFSET: usize = 4;
const IPV4_ADDR_LEN: usize = 4;
const IPV6_ADDR_LEN: usize = 16;
const PORT_OFFSET: usize = 20;
const SCOPE_ID_OFFSET: usize = 24;
/// Capacity of the ring buffers for sending and receiving UDP packets (1 MB).
const RING_BUFFER_CAPACITY: usize = 1024 * 1024;
/// Maximum UDP packet payload size in bytes (2048).
const MAX_UDP_PACKET_SIZE: usize = 2048;
/// Size in bytes of 4-byte big-endian integer fields (packet_size).
const INT_FIELD_LEN: usize = 4;
/// Size in bytes of the per-packet header inside ring buffers (28 + 4 = 32).
const PACKET_HEADER_LEN: usize = METADATA_BUF_SIZE + INT_FIELD_LEN;
/// Buffer size used for batch streaming between ring buffers and Java Streams.
const STREAM_BUFFER_SIZE: usize = 65536;

use crate::android::blocking_ring_buffer::BlockingRingBuffer;
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Debug)]
enum JniSocketError {
    Jni(jni::errors::Error),
    Io(std::io::Error),
    Fatal(std::io::Error),
}

impl JniSocketError {
    fn is_fatal(&self) -> bool {
        matches!(self, JniSocketError::Fatal(_) | JniSocketError::Jni(_))
    }
}

impl From<jni::errors::Error> for JniSocketError {
    fn from(err: jni::errors::Error) -> Self {
        Self::Jni(err)
    }
}

impl From<std::io::Error> for JniSocketError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<JniSocketError> for std::io::Error {
    fn from(err: JniSocketError) -> Self {
        match err {
            JniSocketError::Jni(e) => std::io::Error::other(e.to_string()),
            JniSocketError::Io(e) => e,
            JniSocketError::Fatal(e) => e,
        }
    }
}

fn get_jni_env<'a>(context: &str) -> std::io::Result<jni::AttachGuard<'a>> {
    let vm = VM.get().ok_or_else(|| {
        error!("{context}: VM not initialized");
        std::io::Error::other(format!("{context}: VM not initialized"))
    })?;
    vm.attach_current_thread().map_err(|e| {
        error!("{context}: attach_current_thread failed: {e}");
        std::io::Error::other(e.to_string())
    })
}

fn handle_jni_error(
    env: &mut jni::JNIEnv<'_>,
    err: jni::errors::Error,
    context: &str,
) -> std::io::Error {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    error!("{context}: JNI error: {err}");
    std::io::Error::other(format!("{context}: {err}"))
}

fn get_exception_message(env: &mut jni::JNIEnv<'_>, ex_obj: &jni::objects::JObject<'_>) -> String {
    match env.call_method(ex_obj, "toString", "()Ljava/lang/String;", &[]) {
        Ok(obj) => match obj.l() {
            Ok(jobj) => {
                let jstr: jni::objects::JString = jobj.into();
                env.get_string(&jstr).map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
            }
            Err(_) => String::new(),
        },
        Err(_) => {
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            String::new()
        }
    }
}

fn check_and_handle_socket_error<T>(
    env: &mut jni::JNIEnv<'_>,
    res: &Result<T, jni::errors::Error>,
    context: &str,
) -> Result<(), JniSocketError> {
    if let Err(err) = res {
        if env.exception_check().unwrap_or(false) {
            if let Ok(ex) = env.exception_occurred() {
                let _ = env.exception_clear();
                if !ex.is_null() {
                    let ex_obj: jni::objects::JObject<'_> = ex.into();
                    let msg = get_exception_message(env, &ex_obj);
                    error!("{context}: Java exception thrown: {msg}");
                    let io_err = std::io::Error::other(format!("{context}: {msg}"));
                    return Err(JniSocketError::Fatal(io_err));
                }
            }
        }
        error!("{context}: JNI call failed with error: {err}");
        return Err(JniSocketError::Fatal(std::io::Error::other(format!("{context}: {err}"))));
    }
    if env.exception_check().unwrap_or(false) {
        if let Ok(ex) = env.exception_occurred() {
            let _ = env.exception_clear();
            if !ex.is_null() {
                let ex_obj: jni::objects::JObject<'_> = ex.into();
                let msg = get_exception_message(env, &ex_obj);
                error!("{context}: Java exception check pending: {msg}");
                return Err(JniSocketError::Fatal(std::io::Error::other(format!(
                    "{context}: {msg}"
                ))));
            }
        }
    }
    Ok(())
}

fn call_method_obj<'a>(
    env: &mut jni::JNIEnv<'a>,
    obj: &jni::objects::JObject<'_>,
    name: &str,
    sig: &str,
    args: &[jni::objects::JValue<'_, '_>],
    context: &str,
) -> std::io::Result<jni::objects::JObject<'a>> {
    env.call_method(obj, name, sig, args)
        .map_err(|e| handle_jni_error(env, e, context))?
        .l()
        .map_err(|e| handle_jni_error(env, e, context))
}

fn call_method_int(
    env: &mut jni::JNIEnv<'_>,
    obj: &jni::objects::JObject<'_>,
    name: &str,
    sig: &str,
    args: &[jni::objects::JValue<'_, '_>],
    context: &str,
) -> std::io::Result<i32> {
    env.call_method(obj, name, sig, args)
        .map_err(|e| handle_jni_error(env, e, context))?
        .i()
        .map_err(|e| handle_jni_error(env, e, context))
}

fn extract_socket_addr(
    env: &mut jni::JNIEnv<'_>,
    addr_obj: &jni::objects::JObject<'_>,
    context: &str,
) -> std::io::Result<std::net::SocketAddr> {
    if addr_obj.is_null() {
        error!("{context}: address object is null");
        return Err(std::io::Error::other(format!("{context}: address object is null")));
    }
    let is_ipv4 = env
        .call_method(addr_obj, "isIpV4", "()Z", &[])
        .map_err(|e| handle_jni_error(env, e, context))?
        .z()
        .map_err(|e| handle_jni_error(env, e, context))?;
    let ip_bytes_obj = call_method_obj(env, addr_obj, "getIpBytes", "()[B", &[], context)?;
    let jba: jni::objects::JByteArray = ip_bytes_obj.into();
    let ip_bytes = env.convert_byte_array(&jba).map_err(|e| handle_jni_error(env, e, context))?;
    let port = call_method_int(env, addr_obj, "getPort", "()I", &[], context)? as u16;
    let scope_id = call_method_int(env, addr_obj, "getScopeId", "()I", &[], context)? as u32;
    if is_ipv4 {
        if ip_bytes.len() < 4 {
            return Err(std::io::Error::other("Invalid IPv4 byte array length"));
        }
        let v4 = std::net::Ipv4Addr::new(ip_bytes[0], ip_bytes[1], ip_bytes[2], ip_bytes[3]);
        Ok(std::net::SocketAddr::V4(std::net::SocketAddrV4::new(v4, port)))
    } else {
        if ip_bytes.len() < 16 {
            return Err(std::io::Error::other("Invalid IPv6 byte array length"));
        }
        let mut octets = [0u8; 16];
        octets.copy_from_slice(&ip_bytes[0..16]);
        let v6 = std::net::Ipv6Addr::from(octets);
        Ok(std::net::SocketAddr::V6(std::net::SocketAddrV6::new(v6, port, 0, scope_id)))
    }
}

pub struct UdpSocketJni {
    pub(crate) global_ref: jni::objects::GlobalRef,
    pub(crate) reader_ref: jni::objects::GlobalRef,
    pub(crate) writer_ref: jni::objects::GlobalRef,
    rx_ring: Arc<BlockingRingBuffer>,
    tx_ring: Arc<BlockingRingBuffer>,
    read_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    write_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    rx_mutex: AsyncMutex<()>,
}

impl UdpSocketJni {
    pub(crate) fn new(global_ref: jni::objects::GlobalRef) -> Self {
        let mut env = get_jni_env("UdpSocketJni::new")
            .expect("Failed to attach thread during UdpSocketJni::new");
        let reader_obj = call_method_obj(
            &mut env,
            global_ref.as_obj(),
            "reader",
            "()Ljava/io/InputStream;",
            &[],
            "UdpSocketJni::new reader",
        )
        .expect("Failed to call reader() on PlatformUdpSocket");
        let reader_ref =
            env.new_global_ref(reader_obj).expect("Failed to new_global_ref for reader");

        let writer_obj = call_method_obj(
            &mut env,
            global_ref.as_obj(),
            "writer",
            "()Ljava/io/OutputStream;",
            &[],
            "UdpSocketJni::new writer",
        )
        .expect("Failed to call writer() on PlatformUdpSocket");
        let writer_ref =
            env.new_global_ref(writer_obj).expect("Failed to new_global_ref for writer");

        let rx_ring = Arc::new(BlockingRingBuffer::new(RING_BUFFER_CAPACITY));
        let tx_ring = Arc::new(BlockingRingBuffer::new(RING_BUFFER_CAPACITY));

        let rx_ring_clone = rx_ring.clone();
        let reader_ref_clone = reader_ref.clone();
        let read_thread = std::thread::Builder::new()
            .name("UdpSocketJni-Rx".to_string())
            .spawn(move || {
                rx_loop(reader_ref_clone, rx_ring_clone);
            })
            .expect("Failed to spawn UdpSocketJni read thread");

        let tx_ring_clone = tx_ring.clone();
        let writer_ref_clone = writer_ref.clone();
        let write_thread = std::thread::Builder::new()
            .name("UdpSocketJni-Tx".to_string())
            .spawn(move || {
                tx_loop(writer_ref_clone, tx_ring_clone);
            })
            .expect("Failed to spawn UdpSocketJni write thread");

        Self {
            global_ref,
            reader_ref,
            writer_ref,
            rx_ring,
            tx_ring,
            read_thread: Mutex::new(Some(read_thread)),
            write_thread: Mutex::new(Some(write_thread)),
            rx_mutex: AsyncMutex::new(()),
        }
    }

    pub(crate) async fn send_packets(
        &self,
        bufs: &[&[u8]],
        target: std::net::SocketAddr,
    ) -> std::io::Result<()> {
        use unified_protocol_common::UdpSocket;
        for buf in bufs {
            let _ = self.send_to(buf, target).await?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for UdpSocketJni {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UdpSocketJni").finish()
    }
}

impl Drop for UdpSocketJni {
    fn drop(&mut self) {
        info!("UdpSocketJni: drop called, closing rings and joining background threads");
        self.rx_ring.close();
        self.tx_ring.close();
        if let Some(vm) = VM.get() {
            if let Ok(mut env) = vm.attach_current_thread() {
                let _ = env.call_method(self.global_ref.as_obj(), "close", "()V", &[]);
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
            }
        }
        if let Ok(mut guard) = self.read_thread.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
        if let Ok(mut guard) = self.write_thread.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

fn tx_loop(writer_ref: jni::objects::GlobalRef, tx_ring: Arc<BlockingRingBuffer>) {
    let mut env_guard = match get_jni_env("UdpSocketJni tx_loop") {
        Ok(guard) => guard,
        Err(e) => {
            error!("UdpSocketJni tx_loop: failed to get JNI env: {e}");
            return;
        }
    };

    let jarray = match env_guard.new_byte_array(STREAM_BUFFER_SIZE as i32) {
        Ok(arr) => arr,
        Err(e) => {
            error!("UdpSocketJni tx_loop: failed to create byte array: {e}");
            return;
        }
    };
    let jarray_ref = match env_guard.new_global_ref(jarray) {
        Ok(r) => r,
        Err(e) => {
            error!("UdpSocketJni tx_loop: failed to create global ref: {e}");
            return;
        }
    };

    let mut buf = vec![0u8; STREAM_BUFFER_SIZE];

    while !tx_ring.is_closed() {
        let n = tx_ring.read(&mut buf);
        if n == 0 {
            if tx_ring.is_closed() {
                break;
            }
            continue;
        }

        let res = (|| -> Result<(), JniSocketError> {
            if n > buf.len() {
                error!(
                    "UdpSocketJni tx_loop: read {n} bytes which exceeds buffer size {}",
                    buf.len()
                );
                return Err(JniSocketError::Fatal(std::io::Error::other(format!(
                    "UdpSocketJni tx_loop: read {n} bytes which exceeds buffer size {}",
                    buf.len()
                ))));
            }
            // SAFETY: `buf[..n]` performs a bounds check guaranteeing `n <= buf.len()`.
            // `buf` is an initialized, contiguous vector buffer, so `buf[..n].as_ptr()`
            // points to `n` valid, aligned, initialized bytes for reading. `u8` and `i8`
            // have identical size (1 byte) and alignment (1 byte), and any `u8` bit pattern
            // is a valid `i8`.
            let data_i8 = unsafe { std::slice::from_raw_parts(buf[..n].as_ptr() as *const i8, n) };
            let jarr_obj = jarray_ref.as_obj();
            let jarr = <&jni::objects::JByteArray>::from(jarr_obj);
            env_guard.set_byte_array_region(jarr, 0, data_i8).map_err(|e| {
                handle_jni_error(&mut env_guard, e, "UdpSocketJni tx_loop: set_byte_array_region")
            })?;

            let write_res = env_guard.call_method(
                writer_ref.as_obj(),
                "write",
                "([BII)V",
                &[jarr.into(), 0i32.into(), (n as i32).into()],
            );
            check_and_handle_socket_error(
                &mut env_guard,
                &write_res,
                "UdpSocketJni tx_loop: write",
            )?;

            let flush_res = env_guard.call_method(writer_ref.as_obj(), "flush", "()V", &[]);
            check_and_handle_socket_error(
                &mut env_guard,
                &flush_res,
                "UdpSocketJni tx_loop: flush",
            )?;
            Ok(())
        })();

        if let Err(e) = res {
            if tx_ring.is_closed() {
                break;
            }
            error!("UdpSocketJni tx_loop: error writing to stream: {e:?}");
            if e.is_fatal() {
                info!(
                    "UdpSocketJni tx_loop: fatal or closed exception, closing tx_ring and exiting"
                );
                tx_ring.close();
                break;
            }
        }
    }

    info!("UdpSocketJni tx_loop: exited");
}

fn rx_loop(reader_ref: jni::objects::GlobalRef, rx_ring: Arc<BlockingRingBuffer>) {
    let mut env_guard = match get_jni_env("UdpSocketJni rx_loop") {
        Ok(guard) => guard,
        Err(e) => {
            error!("UdpSocketJni rx_loop: failed to get JNI env: {e}");
            return;
        }
    };

    let jarray = match env_guard.new_byte_array(STREAM_BUFFER_SIZE as i32) {
        Ok(arr) => arr,
        Err(e) => {
            error!("UdpSocketJni rx_loop: failed to create byte array: {e}");
            return;
        }
    };
    let jarray_ref = match env_guard.new_global_ref(jarray) {
        Ok(r) => r,
        Err(e) => {
            error!("UdpSocketJni rx_loop: failed to create global ref: {e}");
            return;
        }
    };

    let mut buf = vec![0u8; STREAM_BUFFER_SIZE];

    while !rx_ring.is_closed() {
        let jarr_obj = jarray_ref.as_obj();
        let jarr = <&jni::objects::JByteArray>::from(jarr_obj);

        let read_res = env_guard.call_method(
            reader_ref.as_obj(),
            "read",
            "([BII)I",
            &[jarr.into(), 0i32.into(), (STREAM_BUFFER_SIZE as i32).into()],
        );

        let res = (|| -> Result<bool, JniSocketError> {
            check_and_handle_socket_error(&mut env_guard, &read_res, "UdpSocketJni rx_loop: read")?;
            let n = match read_res {
                Ok(v) => v.i().map_err(|e| {
                    handle_jni_error(&mut env_guard, e, "UdpSocketJni rx_loop: read int")
                })?,
                Err(_) => unreachable!(),
            };

            if n < 0 {
                return Ok(true);
            }

            if n > 0 {
                let n_usize = n as usize;
                if n_usize > buf.len() {
                    error!(
                        "UdpSocketJni rx_loop: read returned {n_usize} bytes which exceeds buffer size {}",
                        buf.len()
                    );
                    return Err(JniSocketError::Fatal(std::io::Error::other(format!(
                        "UdpSocketJni rx_loop: read returned {n_usize} bytes which exceeds buffer size {}",
                        buf.len()
                    ))));
                }
                // SAFETY: `buf[..n_usize]` performs a bounds check guaranteeing `n_usize <= buf.len()`.
                // `buf` is an initialized, contiguous vector buffer, so `buf[..n_usize].as_mut_ptr()`
                // points to `n_usize` valid, aligned, initialized bytes for reading and writing.
                // `u8` and `i8` have identical size (1 byte) and alignment (1 byte), and any `u8` bit
                // pattern is a valid `i8`. No other references to `buf` exist while `data_i8` is alive.
                let data_i8 = unsafe {
                    std::slice::from_raw_parts_mut(buf[..n_usize].as_mut_ptr() as *mut i8, n_usize)
                };
                env_guard.get_byte_array_region(jarr, 0, data_i8).map_err(|e| {
                    handle_jni_error(
                        &mut env_guard,
                        e,
                        "UdpSocketJni rx_loop: get_byte_array_region",
                    )
                })?;

                let mut written = 0;
                while written < n_usize && !rx_ring.is_closed() {
                    let w = rx_ring.write(&buf[written..n_usize]);
                    if w == 0 {
                        break;
                    }
                    written += w;
                }
            }
            Ok(false)
        })();

        match res {
            Ok(is_eof) => {
                if is_eof {
                    info!("UdpSocketJni rx_loop: EOF received, closing rx_ring and exiting");
                    rx_ring.close();
                    break;
                }
            }
            Err(e) => {
                if rx_ring.is_closed() {
                    break;
                }
                error!("UdpSocketJni rx_loop: error reading from stream: {e:?}");
                if e.is_fatal() {
                    info!("UdpSocketJni rx_loop: fatal or closed exception, closing rx_ring and exiting");
                    rx_ring.close();
                    break;
                }
            }
        }
    }

    info!("UdpSocketJni rx_loop: exited");
}

fn parse_socket_addr_from_meta(meta: &[u8]) -> std::io::Result<std::net::SocketAddr> {
    let ip_len_bytes = meta[IP_LEN_OFFSET..IP_ADDR_OFFSET].try_into().unwrap_or([0u8; 4]);
    let ip_len = u32::from_be_bytes(ip_len_bytes) as usize;
    let port_bytes = meta[PORT_OFFSET..SCOPE_ID_OFFSET].try_into().unwrap_or([0u8; 4]);
    let port = u32::from_be_bytes(port_bytes) as u16;
    let scope_id_bytes = meta[SCOPE_ID_OFFSET..METADATA_BUF_SIZE].try_into().unwrap_or([0u8; 4]);
    let scope_id = u32::from_be_bytes(scope_id_bytes);
    let ip = if ip_len == IPV4_ADDR_LEN {
        std::net::IpAddr::V4(std::net::Ipv4Addr::new(
            meta[IP_ADDR_OFFSET],
            meta[IP_ADDR_OFFSET + 1],
            meta[IP_ADDR_OFFSET + 2],
            meta[IP_ADDR_OFFSET + 3],
        ))
    } else if ip_len == IPV6_ADDR_LEN {
        let mut octets = [0u8; IPV6_ADDR_LEN];
        octets.copy_from_slice(&meta[IP_ADDR_OFFSET..PORT_OFFSET]);
        std::net::IpAddr::V6(std::net::Ipv6Addr::from(octets))
    } else {
        return Err(std::io::Error::other(format!(
            "Invalid IP length {ip_len} in metadata read from rx_ring"
        )));
    };
    let res_addr = match ip {
        std::net::IpAddr::V4(v4) => std::net::SocketAddr::V4(std::net::SocketAddrV4::new(v4, port)),
        std::net::IpAddr::V6(v6) => {
            std::net::SocketAddr::V6(std::net::SocketAddrV6::new(v6, port, 0, scope_id))
        }
    };
    Ok(res_addr)
}

#[async_trait::async_trait]
impl unified_protocol_common::UdpSocket for UdpSocketJni {
    async fn send_to(&self, buf: &[u8], target: std::net::SocketAddr) -> std::io::Result<usize> {
        if buf.len() > MAX_UDP_PACKET_SIZE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "Packet payload {} exceeds MAX_UDP_PACKET_SIZE ({})",
                    buf.len(),
                    MAX_UDP_PACKET_SIZE
                ),
            ));
        }
        let mut meta = [0u8; METADATA_BUF_SIZE];
        let (ip_len, port, scope_id) = match target {
            std::net::SocketAddr::V4(v4) => {
                meta[IP_ADDR_OFFSET..IP_ADDR_OFFSET + IPV4_ADDR_LEN]
                    .copy_from_slice(&v4.ip().octets());
                (IPV4_ADDR_LEN, v4.port(), 0u32)
            }
            std::net::SocketAddr::V6(v6) => {
                meta[IP_ADDR_OFFSET..IP_ADDR_OFFSET + IPV6_ADDR_LEN]
                    .copy_from_slice(&v6.ip().octets());
                (IPV6_ADDR_LEN, v6.port(), v6.scope_id())
            }
        };
        meta[IP_LEN_OFFSET..IP_ADDR_OFFSET].copy_from_slice(&(ip_len as u32).to_be_bytes());
        meta[PORT_OFFSET..SCOPE_ID_OFFSET].copy_from_slice(&(port as u32).to_be_bytes());
        meta[SCOPE_ID_OFFSET..METADATA_BUF_SIZE].copy_from_slice(&scope_id.to_be_bytes());

        let mut pkt = [0u8; PACKET_HEADER_LEN + MAX_UDP_PACKET_SIZE];
        pkt[..METADATA_BUF_SIZE].copy_from_slice(&meta);
        pkt[METADATA_BUF_SIZE..PACKET_HEADER_LEN]
            .copy_from_slice(&(buf.len() as u32).to_be_bytes());
        pkt[PACKET_HEADER_LEN..PACKET_HEADER_LEN + buf.len()].copy_from_slice(buf);
        let total_len = PACKET_HEADER_LEN + buf.len();

        if self.tx_ring.is_closed() {
            return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "UdpSocketJni closed"));
        }
        let written = self.tx_ring.write_async(&pkt[..total_len]).await;
        if written == 0 || written < total_len {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "UdpSocketJni closed during send_to",
            ));
        }
        Ok(buf.len())
    }

    async fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, std::net::SocketAddr)> {
        let _guard = self.rx_mutex.lock().await;

        let mut header = [0u8; PACKET_HEADER_LEN];
        let (copy_len, pkt_size) = self.rx_ring.read_packet_async(&mut header, buf).await?;
        if pkt_size > MAX_UDP_PACKET_SIZE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Received packet size {} exceeds MAX_UDP_PACKET_SIZE ({})",
                    pkt_size, MAX_UDP_PACKET_SIZE
                ),
            ));
        }

        let res_addr = parse_socket_addr_from_meta(&header[0..METADATA_BUF_SIZE])?;
        Ok((copy_len, res_addr))
    }

    fn try_recv_from(
        &self,
        buf: &mut [u8],
    ) -> std::io::Result<Option<(usize, std::net::SocketAddr)>> {
        let Ok(_guard) = self.rx_mutex.try_lock() else {
            return Ok(None);
        };

        let mut header = [0u8; PACKET_HEADER_LEN];
        let Some((copy_len, pkt_size)) = self.rx_ring.try_read_packet(&mut header, buf)? else {
            return Ok(None);
        };
        if pkt_size > MAX_UDP_PACKET_SIZE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "Received packet size {} exceeds MAX_UDP_PACKET_SIZE ({})",
                    pkt_size, MAX_UDP_PACKET_SIZE
                ),
            ));
        }

        let res_addr = parse_socket_addr_from_meta(&header[0..METADATA_BUF_SIZE])?;
        Ok(Some((copy_len, res_addr)))
    }

    fn local_addr(&self) -> std::io::Result<std::net::SocketAddr> {
        info!("UdpSocketJni: local_addr called");
        let mut env = get_jni_env("UdpSocketJni local_addr")?;
        env.with_local_frame(
            JNI_LOCAL_FRAME_CAPACITY,
            |env| -> Result<std::net::SocketAddr, JniSocketError> {
                let addr_obj = call_method_obj(
                    env,
                    self.global_ref.as_obj(),
                    "localAddr",
                    "()Lcom/google/android/gms/nearby/core/PlatformSocketAddress;",
                    &[],
                    "UdpSocketJni local_addr",
                )?;
                let res = extract_socket_addr(env, &addr_obj, "UdpSocketJni local_addr")?;
                info!("UdpSocketJni: local_addr succeeded, addr={res}");
                Ok(res)
            },
        )
        .map_err(std::io::Error::from)
    }

    fn peer_addr(&self) -> std::io::Result<std::net::SocketAddr> {
        info!("UdpSocketJni: peer_addr called");
        let mut env = get_jni_env("UdpSocketJni peer_addr")?;
        env.with_local_frame(
            JNI_LOCAL_FRAME_CAPACITY,
            |env| -> Result<std::net::SocketAddr, JniSocketError> {
                let addr_obj = call_method_obj(
                    env,
                    self.global_ref.as_obj(),
                    "peerAddr",
                    "()Lcom/google/android/gms/nearby/core/PlatformSocketAddress;",
                    &[],
                    "UdpSocketJni peer_addr",
                )?;
                let res = extract_socket_addr(env, &addr_obj, "UdpSocketJni peer_addr")?;
                info!("UdpSocketJni: peer_addr succeeded, addr={res}");
                Ok(res)
            },
        )
        .map_err(std::io::Error::from)
    }
}
