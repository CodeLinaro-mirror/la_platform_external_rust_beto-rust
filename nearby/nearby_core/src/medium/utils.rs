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

use std::cmp::min;
use std::future::Future;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::io::{Read, Write};
use std::pin::Pin;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::task;
use tokio::task::JoinHandle;
#[allow(unused_imports)]
use tokio_util::bytes::BufMut;
use tokio_util::sync::CancellationToken;

type ReadHandle = JoinHandle<io::Result<(Box<dyn Read + Send + Sync + 'static>, Vec<u8>, usize)>>;
type WriteHandle = JoinHandle<io::Result<(Box<dyn Write + Send + Sync + 'static>, usize)>>;
type FlushHandle = JoinHandle<io::Result<Box<dyn Write + Send + Sync + 'static>>>;

/// Wraps a blocking `Read` trait object to provide an asynchronous `AsyncRead` interface.
///
/// This struct is designed to adapt a synchronous, blocking I/O reader for use in an
/// asynchronous context without blocking the async runtime. It achieves this by spawning a
/// blocking task using `tokio::task::spawn_blocking` for the read operations.
///
/// `AsyncReader` takes ownership of the blocking reader. When an async read is initiated,
/// the reader is moved to a new blocking task. Upon completion of the blocking read,
/// the reader is returned to the `AsyncReader` instance, making it available for subsequent
/// read operations. This ensures that the underlying blocking I/O does not stall the
/// async event loop.
///
/// If the blocking task panics or returns an I/O error, the reader is not returned,
/// and the `AsyncReader` will be in an error state, unable to perform further reads.
pub(crate) struct AsyncReader {
    reader: Option<Box<dyn Read + Send + Sync + 'static>>,
    handle: Option<ReadHandle>,
    leftover: Vec<u8>,
}

impl AsyncReader {
    #[allow(dead_code)]
    pub(crate) fn new(reader: Box<dyn Read + Send + Sync + 'static>) -> Self {
        Self { reader: Some(reader), handle: None, leftover: Vec::new() }
    }
}

impl AsyncRead for AsyncReader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let me = self.get_mut();
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        if !me.leftover.is_empty() {
            let to_copy = min(me.leftover.len(), buf.remaining());
            #[allow(clippy::indexing_slicing)]
            buf.put_slice(&me.leftover[..to_copy]);
            let _ = me.leftover.drain(..to_copy);
            return Poll::Ready(Ok(()));
        }

        loop {
            if let Some(handle) = me.handle.as_mut() {
                return match Pin::new(handle).poll(cx) {
                    Poll::Ready(join_result) => {
                        me.handle = None; // Consume the handle
                        match join_result {
                            Ok(Ok((reader, read_buf, n))) => {
                                me.reader = Some(reader);
                                if n == 0 {
                                    // EOF. Subsequent calls will also result in EOF.
                                    return Poll::Ready(Ok(()));
                                }
                                let to_copy = min(n, buf.remaining());
                                #[allow(clippy::indexing_slicing)]
                                buf.put_slice(&read_buf[..to_copy]);
                                if to_copy < n {
                                    #[allow(clippy::indexing_slicing)]
                                    me.leftover.extend(&read_buf[to_copy..n]);
                                }
                                Poll::Ready(Ok(()))
                            }
                            Ok(Err(e)) => {
                                // The blocking task returned an I/O error.
                                // The reader is lost.
                                Poll::Ready(Err(e))
                            }
                            Err(e) => {
                                // The blocking task panicked. The reader is lost.
                                Poll::Ready(Err(io::Error::other(e)))
                            }
                        }
                    }
                    Poll::Pending => Poll::Pending,
                };
            } else if let Some(mut reader) = me.reader.take() {
                let mut read_buf = vec![0; buf.remaining()];
                let handle = task::spawn_blocking(move || {
                    let n = reader.read(&mut read_buf)?;
                    Ok((reader, read_buf, n))
                });
                me.handle = Some(handle);
            } else {
                // Reader is gone and no handle, means EOF or error occurred.
                return Poll::Ready(Ok(()));
            }
        }
    }
}

/// Wraps a blocking `Write` trait object to provide an asynchronous `AsyncWrite` interface.
///
/// This struct adapts a synchronous, blocking I/O writer for use in an asynchronous
/// context. It uses `tokio::task::spawn_blocking` to ensure that the blocking `write`,
/// `flush`, and `close` operations do not block the async runtime.
///
/// `AsyncWriter` takes ownership of the blocking writer. When an async write operation
/// (`poll_write`, `poll_flush`, `poll_close`) is called, the writer is moved to a new
/// blocking task. After the operation completes, the writer is returned to the `AsyncWriter`
/// to be used in subsequent calls. This prevents the async event loop from stalling.
///
/// If a blocking task panics or returns an error, the writer is not returned, and the
/// `AsyncWriter` will be in an error state. Subsequent operations will fail.
/// The struct ensures that only one type of operation (write, flush, or close) can be active
/// at any given time to prevent race conditions.
pub(crate) struct AsyncWriter {
    writer: Option<Box<dyn Write + Send + Sync + 'static>>,
    write_handle: Option<WriteHandle>,
    flush_handle: Option<FlushHandle>,
    close_handle: Option<JoinHandle<io::Result<()>>>,
}

impl AsyncWriter {
    #[allow(dead_code)]
    pub(crate) fn new(writer: Box<dyn Write + Send + Sync + 'static>) -> Self {
        Self { writer: Some(writer), write_handle: None, flush_handle: None, close_handle: None }
    }
}

impl AsyncWrite for AsyncWriter {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let me = self.get_mut();

        if me.flush_handle.is_some() || me.close_handle.is_some() {
            return Poll::Pending;
        }

        loop {
            if let Some(handle) = me.write_handle.as_mut() {
                return match Pin::new(handle).poll(cx) {
                    Poll::Ready(join_result) => {
                        me.write_handle = None;
                        match join_result {
                            Ok(Ok((writer, n))) => {
                                me.writer = Some(writer);
                                Poll::Ready(Ok(n))
                            }
                            Ok(Err(e)) => Poll::Ready(Err(e)),
                            Err(e) => Poll::Ready(Err(io::Error::other(e))),
                        }
                    }
                    Poll::Pending => Poll::Pending,
                };
            }

            if let Some(mut writer) = me.writer.take() {
                let data_to_write = buf.to_vec();
                let handle = task::spawn_blocking(move || {
                    let n = writer.write(&data_to_write)?;
                    Ok((writer, n))
                });
                me.write_handle = Some(handle);
            } else {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "writer is closed",
                )));
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let me = self.get_mut();

        if me.write_handle.is_some() || me.close_handle.is_some() {
            return Poll::Pending;
        }

        loop {
            if let Some(handle) = me.flush_handle.as_mut() {
                return match Pin::new(handle).poll(cx) {
                    Poll::Ready(join_result) => {
                        me.flush_handle = None;
                        match join_result {
                            Ok(Ok(writer)) => {
                                me.writer = Some(writer);
                                Poll::Ready(Ok(()))
                            }
                            Ok(Err(e)) => Poll::Ready(Err(e)),
                            Err(e) => Poll::Ready(Err(io::Error::other(e))),
                        }
                    }
                    Poll::Pending => Poll::Pending,
                };
            }

            if let Some(mut writer) = me.writer.take() {
                let handle = task::spawn_blocking(move || {
                    writer.flush()?;
                    Ok(writer)
                });
                me.flush_handle = Some(handle);
            } else {
                return Poll::Ready(Ok(()));
            }
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let me = self.get_mut();

        if me.write_handle.is_some() || me.flush_handle.is_some() {
            return Poll::Pending;
        }

        loop {
            if let Some(handle) = me.close_handle.as_mut() {
                return match Pin::new(handle).poll(cx) {
                    Poll::Ready(join_result) => {
                        me.close_handle = None;
                        match join_result {
                            Ok(Ok(())) => Poll::Ready(Ok(())),
                            Ok(Err(e)) => Poll::Ready(Err(e)),
                            Err(e) => Poll::Ready(Err(io::Error::other(e))),
                        }
                    }
                    Poll::Pending => Poll::Pending,
                };
            }

            if let Some(mut writer) = me.writer.take() {
                let handle = task::spawn_blocking(move || {
                    writer.flush()?;
                    Ok(())
                });
                me.close_handle = Some(handle);
            } else {
                return Poll::Ready(Ok(()));
            }
        }
    }
}

/// Runs a blocking operation on a dedicated thread, making it asynchronous and cancelable.
///
/// This function is designed to safely execute long-running, blocking I/O operations
/// without blocking the async runtime. It spawns the operation on a separate thread
/// and provides a mechanism to cancel it.
///
/// ## Motivation
///
/// In `nearby`, some BLE operations are blocking and can take a significant amount of time.
/// For example, `connect_to_l2cap_server` can block for up to 20 seconds. If this were
/// run directly on the async runtime, it would stall the entire event loop, preventing
/// other tasks from running.
///
/// This function solves that problem by moving the blocking operation to a separate
/// thread pool managed by `tokio::task::spawn_blocking`. It also provides a
/// `CancellationToken` to allow the calling task to cancel the operation.
///
/// ## Race Condition Handling
///
/// A critical challenge with cancelable blocking operations is handling the race
/// condition where a cancellation request arrives just as the blocking operation is
/// completing. This function addresses this by using an `AtomicBool` flag (`cancelled`).
///
/// Here's the flow:
/// 1. The `cancellation_token` is awaited in a `tokio::select!`. If it's triggered,
///    the `cancelled` flag is set to `true`.
/// 2. The blocking operation runs on a separate thread. After it completes, it
///    checks the `cancelled` flag.
/// 3. If the flag is `true`, it means a cancellation was requested. If the operation
///    had already succeeded (e.g., a connection was established), the `cleanup_op`
///    is immediately called to release the acquired resource (e.g., close the
///    connection). This prevents resource leaks.
///
/// ## Parameters
///
/// - `blocking_op`: A closure that performs the blocking work. It should return
///   a `Result` containing the successfully acquired resource or an error.
/// - `cleanup_op`: A closure that is called with the successful result of `blocking_op`
///   if the task is cancelled *after* the operation has already succeeded. This is
///   crucial for preventing resource leaks.
/// - `cancellation_token`: A `CancellationToken` that the calling task can use to
///   request cancellation.
pub(crate) async fn run_blocking_cancelable<F, C, R, E>(
    blocking_op: F,
    cleanup_op: C,
    cancellation_token: CancellationToken,
) -> Result<R, io::Error>
where
    // The blocking operation is a closure that can be sent across threads.
    F: FnOnce() -> Result<R, E> + Send + 'static,
    // The cleanup operation is a closure that takes the resource and can be sent across threads.
    C: FnOnce(R) + Send + 'static,
    // The result and error types must also be `Send` across threads.
    R: Send + 'static,
    E: std::fmt::Debug + Send + 'static, // Debug is used to convert the error to an io::Error.
{
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancelled_clone = cancelled.clone();
    let join_handle = task::spawn_blocking(move || {
        // Run the generic blocking operation
        let result = blocking_op();

        // Check if the async task waiting for us has been cancelled.
        if cancelled_clone.load(Ordering::SeqCst) {
            // If the operation succeeded, but we were cancelled, we must run cleanup.
            if let Ok(resource) = result {
                cleanup_op(resource);
            }
            // Return a clear error indicating the cancellation was acted upon.
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "Operation cancelled and cleaned up.",
            ));
        }

        // If not cancelled, convert the original result to our return type.
        result.map_err(|e| io::Error::other(format!("{e:?}")))
    });

    tokio::select! {
        // The blocking operation completed before the timeout.
        res = join_handle => {
            // Unpack the JoinError and the inner io::Result from the closure.
            res.unwrap_or_else(|join_err| Err(io::Error::other(join_err)))
        }
        _ = cancellation_token.cancelled() => {
            // Signal to the blocking thread that it should clean up if it finishes.
            cancelled.store(true, Ordering::SeqCst);
            Err(io::Error::new(io::ErrorKind::ConnectionAborted, "Connection cancelled."))
        }
    }
}

#[allow(dead_code)]
pub(super) const MIN_PORT: u32 = 49152;
#[allow(dead_code)]
pub(super) const MAX_PORT: u32 = 65535;
#[allow(dead_code)]
const PORT_RANGE: u32 = MAX_PORT - MIN_PORT + 1;

/// Generates a deterministic ephemeral port number from an input string.
///
/// This uses the standard library's DefaultHasher to hash the input and maps
/// the result to the IANA dynamic/private port range (49152-65535).
#[allow(dead_code)]
pub(crate) fn generate_port(input: &str) -> u16 {
    let mut hasher = DefaultHasher::new();
    input.hash(&mut hasher);
    let val = hasher.finish();

    // Map the u64 hash result to the ephemeral port range
    (MIN_PORT as u64 + (val % PORT_RANGE as u64)) as u16
}

const MAX_TXT_RECORD_ENTRY_LEN: usize = 255;

/// Encodes raw advertisement bytes into a TXT record structure for Wi-Fi Aware SSI.
/// The format is:
/// - txtvers=1
/// - b=<first chunk (up to 253 bytes)>
/// - b1=<second chunk (up to 252 bytes)>
/// - ...
#[allow(dead_code)]
#[allow(clippy::indexing_slicing)]
pub(crate) fn encode_wifi_aware_ssi(adv_data: &[u8]) -> Vec<u8> {
    let mut txt = Vec::new();

    // 1. Add txtvers=1
    let txtvers = b"txtvers=1";
    txt.push(txtvers.len() as u8);
    txt.extend_from_slice(txtvers);

    // 2. Add b, b1, b2, ...
    let mut offset = 0;
    let mut chunk_idx = 0;
    while offset < adv_data.len() {
        let key = if chunk_idx == 0 { "b".to_string() } else { format!("b{chunk_idx}") };
        let key_bytes = key.as_bytes();
        // Max size of the whole entry (len + key + '=' + val) is MAX_TXT_RECORD_ENTRY_LEN+1
        // So entry len is up to MAX_TXT_RECORD_ENTRY_LEN).
        // len(entry) = len(key) + 1 (=) + len(val) <= MAX_TXT_RECORD_ENTRY_LEN
        let max_val_len = MAX_TXT_RECORD_ENTRY_LEN - 1 - key_bytes.len();
        let chunk_len = std::cmp::min(adv_data.len() - offset, max_val_len);
        let val_bytes = &adv_data[offset..offset + chunk_len];

        let mut entry = Vec::new();
        entry.extend_from_slice(key_bytes);
        entry.push(b'=');
        entry.extend_from_slice(val_bytes);

        txt.push(entry.len() as u8);
        txt.extend(entry);

        offset += chunk_len;
        chunk_idx += 1;
    }
    txt
}

/// Decodes Wi-Fi Aware SSI TXT record bytes back into raw advertisement bytes.
#[allow(dead_code)]
pub(crate) fn decode_wifi_aware_ssi(txt_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut adv_data = Vec::new();
    let mut chunks = std::collections::HashMap::new();
    let mut offset = 0;

    while offset < txt_bytes.len() {
        let len = *txt_bytes.get(offset).ok_or_else(|| "Index out of bounds".to_string())? as usize;
        offset += 1;
        if offset + len > txt_bytes.len() {
            return Err("Truncated TXT record".to_string());
        }
        let entry = txt_bytes
            .get(offset..offset + len)
            .ok_or_else(|| "Invalid entry length".to_string())?;
        offset += len;

        if let Some(pos) = entry.iter().position(|&b| b == b'=') {
            let key = std::str::from_utf8(
                entry.get(..pos).ok_or_else(|| "Invalid key slice".to_string())?,
            )
            .map_err(|e| e.to_string())?;
            let val = entry.get(pos + 1..).ok_or_else(|| "Invalid value slice".to_string())?;
            let _ = chunks.insert(key.to_string(), val.to_vec());
        } else {
            return Err("Invalid TXT record entry (missing =)".to_string());
        }
    }

    if let Some(txtvers) = chunks.get("txtvers") {
        if txtvers != b"1" {
            return Err(format!("Unsupported txtvers: {txtvers:?}"));
        }
    } else {
        return Err("Missing txtvers".to_string());
    }

    let mut chunk_idx = 0;
    loop {
        let key = if chunk_idx == 0 { "b".to_string() } else { format!("b{chunk_idx}") };
        if let Some(val) = chunks.remove(&key) {
            adv_data.extend(val);
            chunk_idx += 1;
        } else {
            break;
        }
    }

    Ok(adv_data)
}
