//! Shared memory body reader implementation for Android.
//! This module uses Android-specific APIs for shared memory and Unix-like event file descriptors.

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
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

use crate::api::{ChunkedAsyncReaderState, HttpBodyFfi};
use crate::types::DeviceToDeviceErrorFfi;
use std::os::fd::{AsFd, FromRawFd, IntoRawFd, OwnedFd};
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

struct ShmBodyReader {
    reader: Arc<AsyncMutex<shm_ringbuffer::ShmRingBufferReader>>,
    state: ChunkedAsyncReaderState,
}

impl tokio::io::AsyncRead for ShmBodyReader {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let reader = self.reader.clone();
        self.state.poll_read_chunk(cx, buf, move |limit| {
            Box::pin(tokio::task::spawn_blocking(move || {
                let mut reader_lock = reader.blocking_lock();
                let mut local_buf = vec![0u8; limit];
                match reader_lock.read(&mut local_buf) {
                    Ok((len, status)) => {
                        local_buf.truncate(len);
                        if status == 2 {
                            Err(DeviceToDeviceErrorFfi::ConnectionFailure(
                                "Shared memory ring buffer error status received".to_string(),
                            ))
                        } else {
                            Ok(Some(local_buf))
                        }
                    }
                    Err(e) => Err(DeviceToDeviceErrorFfi::ConnectionFailure(e.to_string())),
                }
            }))
        })
    }
}
/// Represents an HTTP body with its associated shared memory file descriptor and event file descriptor.
///
/// # Safety / Ownership
/// Kotlin owns these file descriptors and is responsible for closing them.
/// Note that this struct only exists for the final purpose of passing these values back to Kotlin,
/// and should not be used in Rust-only (or other intermediate Rust) code.
#[derive(uniffi::Record)]
pub struct ShmBodyReaderResult {
    /// The body reader.
    pub body: Arc<HttpBodyFfi>,
    /// The event file descriptor created on the Rust side, which Kotlin should monitor/signal.
    pub event_fd: i32,
    /// The file descriptor of the shared memory allocated in Rust.
    pub shm_fd: i32,
}

// Creates a pair of event file descriptors for inter-process signaling.
// This uses `eventfd`, which is available on Linux (including Android).
#[allow(unsafe_code)]
fn create_event_fd() -> Result<(OwnedFd, OwnedFd), DeviceToDeviceErrorFfi> {
    // SAFETY: Creating an eventfd is safe behavior, and EFD_CLOEXEC | EFD_NONBLOCK are valid flags.
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if fd < 0 {
        return Err(DeviceToDeviceErrorFfi::ConnectionFailure(format!(
            "Failed to create eventfd: {}",
            std::io::Error::last_os_error()
        )));
    }
    // SAFETY: fd is a valid open eventfd file descriptor.
    let owned_fd = unsafe { OwnedFd::from_raw_fd(fd) };

    let fd_dup = owned_fd.as_fd().try_clone_to_owned().map_err(|err| {
        DeviceToDeviceErrorFfi::ConnectionFailure(format!("Failed to duplicate eventfd: {err}"))
    })?;

    Ok((owned_fd, fd_dup))
}

/// Creates an `HttpBodyFfi` reader that reads from a shared memory ring buffer.
///
/// Under the hood, this allocates shared memory of sufficient size to accommodate
/// `slot_count` buffers of `chunk_size` bytes. It also creates a pair of event file
/// descriptors for inter-process synchronization.
///
/// Returns a `ShmBodyReaderResult` containing the HTTP body, an event file descriptor, and a shared memory file descriptor.
#[uniffi::export]
pub fn create_shm_body_reader(
    slot_count: u32,
    chunk_size: u32,
) -> Result<ShmBodyReaderResult, DeviceToDeviceErrorFfi> {
    let padded_slot_size = (16 + chunk_size + 7) & !7;
    let required_size = 8 + slot_count * padded_slot_size;

    let shm_fd = allocate_shared_memory(required_size)?;
    let (reader_fd, writer_fd) = create_event_fd()?;

    let shm_fd_for_kotlin = shm_fd.as_fd().try_clone_to_owned().map_err(|err| {
        DeviceToDeviceErrorFfi::ConnectionFailure(format!("Failed to duplicate shm_fd: {err}"))
    })?;

    // SAFETY: reader_fd and shm_fd are valid open file descriptors.
    #[allow(unsafe_code)]
    let reader = match unsafe {
        shm_ringbuffer::ShmRingBufferReader::new(
            shm_fd,
            reader_fd,
            slot_count as usize,
            chunk_size as usize,
        )
    } {
        Ok(r) => r,
        Err(e) => {
            return Err(DeviceToDeviceErrorFfi::InvalidArgument(e.to_string()));
        }
    };

    let shm_body_reader = ShmBodyReader {
        reader: Arc::new(AsyncMutex::new(reader)),
        state: ChunkedAsyncReaderState::new(),
    };

    let body = Arc::new(HttpBodyFfi { reader: AsyncMutex::new(Box::new(shm_body_reader)) });

    Ok(ShmBodyReaderResult {
        body,
        event_fd: writer_fd.into_raw_fd(),
        shm_fd: shm_fd_for_kotlin.into_raw_fd(),
    })
}

/// Result returned when setting up a shared memory body writer.
#[derive(uniffi::Record)]
pub struct ShmBodyWriterResult {
    /// The event file descriptor created on the Rust side, which Kotlin should monitor/signal.
    pub event_fd: i32,
    /// The file descriptor of the shared memory allocated by Kotlin.
    pub shm_fd: i32,
}

/// Streams the contents of an `HttpBodyFfi` to a shared memory ring buffer.
/// This implementation is specific to Android, utilizing `ASharedMemory_create` and eventfds.
#[uniffi::export]
pub fn stream_body_to_shm(
    body: Arc<HttpBodyFfi>,
    slot_count: u32,
    chunk_size: u32,
) -> Result<ShmBodyWriterResult, DeviceToDeviceErrorFfi> {
    let padded_slot_size = (16 + chunk_size + 7) & !7;
    let required_size = 8 + slot_count * padded_slot_size;

    let shm_fd = allocate_shared_memory(required_size)?;
    let (reader_fd, writer_fd) = create_event_fd()?;

    let shm_fd_for_writer = shm_fd.as_fd().try_clone_to_owned().map_err(|err| {
        DeviceToDeviceErrorFfi::ConnectionFailure(format!("Failed to duplicate shm_fd: {err}"))
    })?;

    let tokio_handle = tokio::runtime::Handle::current();
    let body_clone = body.clone();

    // Spawn a background blocking task to perform the streaming
    #[allow(clippy::let_underscore_future)]
    let _ = tokio::task::spawn_blocking(move || {
        // SAFETY: shm_fd_for_writer and writer_fd are valid open file descriptors.
        #[allow(unsafe_code)]
        let mut writer = match unsafe {
            shm_ringbuffer::ShmRingBufferWriter::new(
                shm_fd_for_writer,
                writer_fd,
                slot_count as usize,
                chunk_size as usize,
            )
        } {
            Ok(w) => w,
            Err(e) => {
                log::error!("Failed to create ShmRingBufferWriter: {e:?}");
                return;
            }
        };

        writer.initialize();

        loop {
            let chunk_res =
                tokio_handle.block_on(async { body_clone.read_next_chunk(chunk_size).await });

            match chunk_res {
                Ok(Some(chunk)) => {
                    if chunk.is_empty() {
                        let _ = writer.write(&[], 0);
                        break;
                    }
                    if let Err(e) = writer.write(&chunk, 0) {
                        log::error!("Failed to write chunk to shared memory: {e:?}");
                        break;
                    }
                }
                Ok(None) => {
                    let _ = writer.write(&[], 0);
                    break;
                }
                Err(err) => {
                    log::error!("Failed to read chunk from HTTP body: {err:?}");
                    let _ = writer.write(&[], 2);
                    break;
                }
            }
        }
    });

    Ok(ShmBodyWriterResult { event_fd: reader_fd.into_raw_fd(), shm_fd: shm_fd.into_raw_fd() })
}

fn allocate_shared_memory(size: u32) -> Result<OwnedFd, DeviceToDeviceErrorFfi> {
    allocate_shared_memory_ndk(c"nearby_shm", size)
}

/// Allocates shared memory using NDK `ASharedMemory_create` on Android.
///
/// On other platforms, it returns an error.
#[allow(unsafe_code)]
pub fn allocate_shared_memory_ndk(
    name: &std::ffi::CStr,
    size: u32,
) -> Result<OwnedFd, DeviceToDeviceErrorFfi> {
    // SAFETY: RTLD_DEFAULT is a system-safe pseudo-handle on Android/Linux, and the symbol name is a valid null-terminated C string.
    let sym = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"ASharedMemory_create".as_ptr()) };
    if sym.is_null() {
        return Err(DeviceToDeviceErrorFfi::ConnectionFailure(
            "ASharedMemory_create symbol not found (Oreo API 26+ required)".to_string(),
        ));
    }
    // SAFETY: transmute here is safe because the symbol pointer address is non-null and corresponds precisely to the function signature of ASharedMemory_create from the Android NDK.
    let ashared_memory_create: unsafe extern "C" fn(
        *const libc::c_char,
        libc::size_t,
    ) -> libc::c_int = unsafe { std::mem::transmute(sym) };

    // SAFETY: ashared_memory_create is a valid function pointer loaded from libc. The string pointer and size are valid.
    let fd = unsafe { ashared_memory_create(name.as_ptr(), size as libc::size_t) };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        return Err(DeviceToDeviceErrorFfi::ConnectionFailure(format!(
            "ASharedMemory_create failed: {err}"
        )));
    }
    // SAFETY: fd is a valid open file descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::HttpBodyStreamReader;
    use crate::types::DeviceToDeviceErrorFfi;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::AsyncReadExt;
    use tokio::time::{timeout, Duration};

    struct MockStreamReader {
        data: Vec<u8>,
        cursor: AtomicUsize,
    }

    impl HttpBodyStreamReader for MockStreamReader {
        fn read_next_chunk(
            &self,
            max_bytes: u32,
        ) -> Result<Option<Vec<u8>>, DeviceToDeviceErrorFfi> {
            let cur = self.cursor.load(Ordering::SeqCst);
            if cur >= self.data.len() {
                return Ok(None);
            }
            let end = std::cmp::min(self.data.len(), cur + max_bytes as usize);
            let chunk = self.data.get(cur..end).unwrap_or(&[]).to_vec();
            self.cursor.store(end, Ordering::SeqCst);
            Ok(Some(chunk))
        }
    }
    #[tokio::test]
    async fn test_shm_stream_body_to_shm_and_read_back() -> Result<(), Box<dyn std::error::Error>> {
        let test_data = b"Hello, shared memory streaming from Rust to Kotlin and back!".to_vec();

        // 1. Create source HttpBodyFfi
        let mock_stream: Arc<dyn HttpBodyStreamReader> =
            Arc::new(MockStreamReader { data: test_data.clone(), cursor: AtomicUsize::new(0) });

        let state = ChunkedAsyncReaderState::new();
        let ffi_reader = crate::api::FfiBodyAsyncReader { reader: mock_stream, state };

        let source_body = Arc::new(HttpBodyFfi { reader: AsyncMutex::new(Box::new(ffi_reader)) });
        // 2. Stream the body to shared memory
        let slot_count = 4;
        let chunk_size = 16; // Use a small chunk size to test chunking

        let writer_res = stream_body_to_shm(source_body, slot_count, chunk_size)?;

        // 3. Create ShmBodyReader using the output event_fd and shm_fd
        #[allow(unsafe_code)]
        // SAFETY: writer_res.shm_fd is a valid descriptor owned by ShmBodyWriterResult. We wrap it in OwnedFd to manage its lifetime and duplicate it using modern safe APIs.
        let (dup_shm_fd, _test_shm_fd_owner) = unsafe {
            let owner = OwnedFd::from_raw_fd(writer_res.shm_fd);
            let dup = owner.as_fd().try_clone_to_owned().unwrap();
            (dup, owner)
        };
        // SAFETY: writer_res.event_fd is a valid descriptor owned by ShmBodyWriterResult. We wrap it in OwnedFd.
        let event_fd = unsafe { OwnedFd::from_raw_fd(writer_res.event_fd) };

        // SAFETY: dup_shm_fd and event_fd are valid open file descriptors.
        let reader = unsafe {
            shm_ringbuffer::ShmRingBufferReader::new(
                dup_shm_fd,
                event_fd,
                slot_count as usize,
                chunk_size as usize,
            )
        }?;

        let mut shm_body_reader = ShmBodyReader {
            reader: Arc::new(AsyncMutex::new(reader)),
            state: ChunkedAsyncReaderState::new(),
        };

        // 4. Read everything back from shm_body_reader
        let mut read_buf = Vec::new();
        let read_res =
            timeout(Duration::from_secs(2), shm_body_reader.read_to_end(&mut read_buf)).await;
        assert!(read_res.is_ok(), "Reading from shared memory timed out");
        assert_eq!(read_buf, test_data);
        Ok(())
    }
}
