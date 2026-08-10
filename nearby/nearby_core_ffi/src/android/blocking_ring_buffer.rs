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

use std::sync::{Condvar, Mutex};
use tokio::sync::Notify;

struct RingBufferInner {
    buf: Vec<u8>,
    head: usize,
    tail: usize,
    len: usize,
    closed: bool,
}

impl RingBufferInner {
    fn new(capacity: usize) -> Self {
        Self { buf: vec![0u8; capacity], head: 0, tail: 0, len: 0, closed: false }
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn is_full(&self) -> bool {
        self.len == self.buf.len()
    }

    fn capacity(&self) -> usize {
        self.buf.len()
    }

    fn available_space(&self) -> usize {
        self.buf.len() - self.len
    }

    fn clear(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.len = 0;
    }

    fn write(&mut self, data: &[u8]) -> usize {
        if self.buf.is_empty() || data.is_empty() || self.closed {
            return 0;
        }
        let available = self.available_space();
        let to_write = std::cmp::min(available, data.len());
        if to_write == 0 {
            return 0;
        }
        let first_chunk = std::cmp::min(to_write, self.buf.len() - self.tail);
        self.buf[self.tail..self.tail + first_chunk].copy_from_slice(&data[..first_chunk]);
        let second_chunk = to_write - first_chunk;
        if second_chunk > 0 {
            self.buf[..second_chunk].copy_from_slice(&data[first_chunk..to_write]);
        }
        self.tail = (self.tail + to_write) % self.buf.len();
        self.len += to_write;
        to_write
    }

    fn read(&mut self, buf: &mut [u8]) -> usize {
        if self.buf.is_empty() || self.len == 0 || buf.is_empty() {
            return 0;
        }
        let to_read = std::cmp::min(self.len, buf.len());
        let first_chunk = std::cmp::min(to_read, self.buf.len() - self.head);
        buf[..first_chunk].copy_from_slice(&self.buf[self.head..self.head + first_chunk]);
        let second_chunk = to_read - first_chunk;
        if second_chunk > 0 {
            buf[first_chunk..to_read].copy_from_slice(&self.buf[..second_chunk]);
        }
        self.head = (self.head + to_read) % self.buf.len();
        self.len -= to_read;
        to_read
    }

    fn peek(&self, buf: &mut [u8]) -> usize {
        if self.buf.is_empty() || self.len == 0 || buf.is_empty() {
            return 0;
        }
        let to_read = std::cmp::min(self.len, buf.len());
        let first_chunk = std::cmp::min(to_read, self.buf.len() - self.head);
        buf[..first_chunk].copy_from_slice(&self.buf[self.head..self.head + first_chunk]);
        let second_chunk = to_read - first_chunk;
        if second_chunk > 0 {
            buf[first_chunk..to_read].copy_from_slice(&self.buf[..second_chunk]);
        }
        to_read
    }

    fn discard(&mut self, count: usize) -> usize {
        let to_discard = std::cmp::min(self.len, count);
        self.head = (self.head + to_discard) % self.buf.len();
        self.len -= to_discard;
        to_discard
    }
}

/// A thread-safe, fixed-capacity circular ring buffer that supports both blocking
/// synchronous methods (`read`, `write`) and non-blocking asynchronous methods
/// (`read_async`, `write_async`).
pub struct BlockingRingBuffer {
    inner: Mutex<RingBufferInner>,
    sync_read_cond: Condvar,
    sync_write_cond: Condvar,
    async_read_notify: Notify,
    async_write_notify: Notify,
}

impl BlockingRingBuffer {
    /// Creates a new `BlockingRingBuffer` initialized with the given byte `capacity`.
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(RingBufferInner::new(capacity)),
            sync_read_cond: Condvar::new(),
            sync_write_cond: Condvar::new(),
            async_read_notify: Notify::new(),
            async_write_notify: Notify::new(),
        }
    }

    /// Returns the total byte capacity of the ring buffer.
    pub fn capacity(&self) -> usize {
        self.inner.lock().unwrap().capacity()
    }

    /// Returns the number of bytes currently stored in the ring buffer.
    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().len
    }

    /// Returns true if the ring buffer currently contains no data.
    pub fn is_empty(&self) -> bool {
        self.inner.lock().unwrap().is_empty()
    }

    /// Returns true if the ring buffer is completely full.
    pub fn is_full(&self) -> bool {
        self.inner.lock().unwrap().is_full()
    }

    /// Returns the number of bytes of space available for writing.
    pub fn available_space(&self) -> usize {
        self.inner.lock().unwrap().available_space()
    }

    /// Returns true if the ring buffer has been closed.
    pub fn is_closed(&self) -> bool {
        self.inner.lock().unwrap().closed
    }

    /// Clears all existing data from the ring buffer.
    pub fn clear(&self) {
        let mut lock = self.inner.lock().unwrap();
        lock.clear();
        drop(lock);
        self.notify_write();
    }

    /// Closes the ring buffer and wakes up all waiting readers and writers.
    /// Further writes will immediately return 0, and further reads will return 0
    /// (`EOF`) once remaining buffered data exhausts.
    pub fn close(&self) {
        let mut lock = self.inner.lock().unwrap();
        lock.closed = true;
        drop(lock);
        self.sync_read_cond.notify_all();
        self.sync_write_cond.notify_all();
        self.async_read_notify.notify_waiters();
        self.async_read_notify.notify_one();
        self.async_write_notify.notify_waiters();
        self.async_write_notify.notify_one();
    }

    fn notify_read(&self) {
        self.sync_read_cond.notify_all();
        self.async_read_notify.notify_waiters();
        self.async_read_notify.notify_one();
    }

    fn notify_write(&self) {
        self.sync_write_cond.notify_all();
        self.async_write_notify.notify_waiters();
        self.async_write_notify.notify_one();
    }

    /// Synchronously writes data to the ring buffer.
    ///
    /// If there is not enough space (`data.len() > available_space()`), this call
    /// blocks the current thread until enough space becomes available (or writes in
    /// chunks if `data.len() > capacity()`). Returns the total number of bytes written.
    pub fn write(&self, mut data: &[u8]) -> usize {
        if data.is_empty() {
            return 0;
        }
        let mut lock = self.inner.lock().unwrap();
        let total_bytes = data.len();
        if lock.closed {
            return 0;
        }

        if total_bytes <= lock.capacity() {
            while lock.available_space() < total_bytes && !lock.closed {
                lock = self.sync_write_cond.wait(lock).unwrap();
            }
            if lock.closed {
                return 0;
            }
            let n = lock.write(data);
            drop(lock);
            if n > 0 {
                self.notify_read();
            }
            n
        } else {
            let mut total_written = 0;
            while !data.is_empty() && !lock.closed {
                while lock.available_space() == 0 && !lock.closed {
                    lock = self.sync_write_cond.wait(lock).unwrap();
                }
                if lock.closed {
                    break;
                }
                let n = lock.write(data);
                if n > 0 {
                    total_written += n;
                    data = &data[n..];
                    self.notify_read();
                }
            }
            total_written
        }
    }

    /// Synchronously reads data from the ring buffer into `buf`.
    ///
    /// If the buffer is currently empty (`is_empty()`), this call blocks the current
    /// thread until data becomes available (or until `close()` is called). Once data
    /// is available, reads up to `buf.len()` bytes into `buf` and returns the read size.
    pub fn read(&self, buf: &mut [u8]) -> usize {
        if buf.is_empty() {
            return 0;
        }
        let mut lock = self.inner.lock().unwrap();
        while lock.is_empty() && !lock.closed {
            lock = self.sync_read_cond.wait(lock).unwrap();
        }
        let n = lock.read(buf);
        drop(lock);
        if n > 0 {
            self.notify_write();
        }
        n
    }

    /// Asynchronously writes data to the ring buffer.
    ///
    /// If there is not enough space (`data.len() > available_space()`), this method
    /// asynchronously awaits until enough space becomes available without blocking the
    /// OS worker thread. Returns the total number of bytes written.
    pub async fn write_async(&self, mut data: &[u8]) -> usize {
        if data.is_empty() {
            return 0;
        }
        let total_bytes = data.len();
        let capacity = {
            let lock = self.inner.lock().unwrap();
            if lock.closed {
                return 0;
            }
            lock.capacity()
        };

        if total_bytes <= capacity {
            loop {
                let notified = self.async_write_notify.notified();
                {
                    let mut lock = self.inner.lock().unwrap();
                    if lock.closed {
                        return 0;
                    }
                    if lock.available_space() >= total_bytes {
                        let n = lock.write(data);
                        drop(lock);
                        if n > 0 {
                            self.notify_read();
                        }
                        return n;
                    }
                }
                notified.await;
            }
        } else {
            let mut total_written = 0;
            while !data.is_empty() {
                loop {
                    let notified = self.async_write_notify.notified();
                    {
                        let mut lock = self.inner.lock().unwrap();
                        if lock.closed {
                            return total_written;
                        }
                        if lock.available_space() > 0 {
                            let n = lock.write(data);
                            drop(lock);
                            if n > 0 {
                                total_written += n;
                                data = &data[n..];
                                self.notify_read();
                            }
                            break;
                        }
                    }
                    notified.await;
                }
            }
            total_written
        }
    }

    /// Asynchronously reads data from the ring buffer into `buf`.
    ///
    /// If the buffer is currently empty (`is_empty()`), this method asynchronously
    /// awaits until data becomes available without blocking the OS worker thread.
    /// Once data is ready, reads up to `buf.len()` bytes and returns the read size.
    pub async fn read_async(&self, buf: &mut [u8]) -> usize {
        if buf.is_empty() {
            return 0;
        }
        loop {
            let notified = self.async_read_notify.notified();
            {
                let mut lock = self.inner.lock().unwrap();
                if lock.closed && lock.is_empty() {
                    return 0;
                }
                if !lock.is_empty() {
                    let n = lock.read(buf);
                    drop(lock);
                    if n > 0 {
                        self.notify_write();
                    }
                    return n;
                }
            }
            notified.await;
        }
    }

    /// Asynchronously reads a framed UDP packet (`PACKET_HEADER_LEN = 32` header + payload)
    /// atomically from the ring buffer in a single lock acquisition once the entire packet
    /// is available.
    ///
    /// Copies `32` header bytes into `header`, up to `buf.len()` payload bytes into `buf`,
    /// discards any overflow payload bytes without heap allocation, and returns
    /// `(copied_payload_len, total_pkt_size)`.
    pub async fn read_packet_async(
        &self,
        header: &mut [u8; 32],
        buf: &mut [u8],
    ) -> std::io::Result<(usize, usize)> {
        const HEADER_LEN: usize = 32;
        const METADATA_LEN: usize = 28;
        loop {
            let notified = self.async_read_notify.notified();
            {
                let mut lock = self.inner.lock().unwrap();
                if lock.closed && lock.is_empty() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "UdpSocketJni closed during read",
                    ));
                }
                if lock.len >= HEADER_LEN {
                    let mut hdr_bytes = [0u8; HEADER_LEN];
                    let _ = lock.peek(&mut hdr_bytes);
                    let pkt_size_bytes =
                        hdr_bytes[METADATA_LEN..HEADER_LEN].try_into().unwrap_or([0u8; 4]);
                    let pkt_size = u32::from_be_bytes(pkt_size_bytes) as usize;

                    if lock.len >= HEADER_LEN + pkt_size {
                        let _ = lock.read(header);
                        let copy_len = std::cmp::min(buf.len(), pkt_size);
                        if copy_len > 0 {
                            let _ = lock.read(&mut buf[..copy_len]);
                        }
                        if pkt_size > copy_len {
                            let _ = lock.discard(pkt_size - copy_len);
                        }
                        drop(lock);
                        self.notify_write();
                        return Ok((copy_len, pkt_size));
                    } else if lock.closed {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::UnexpectedEof,
                            "UdpSocketJni closed during read",
                        ));
                    }
                } else if lock.closed {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "UdpSocketJni closed during read",
                    ));
                }
            }
            notified.await;
        }
    }

    /// Attempts to read a framed UDP packet immediately without blocking or yielding.
    pub fn try_read_packet(
        &self,
        header: &mut [u8; 32],
        buf: &mut [u8],
    ) -> std::io::Result<Option<(usize, usize)>> {
        const HEADER_LEN: usize = 32;
        const METADATA_LEN: usize = 28;
        let mut lock = self.inner.lock().unwrap();
        if lock.closed && lock.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "UdpSocketJni closed during read",
            ));
        }
        if lock.len >= HEADER_LEN {
            let mut hdr_bytes = [0u8; HEADER_LEN];
            let _ = lock.peek(&mut hdr_bytes);
            let pkt_size_bytes = hdr_bytes[METADATA_LEN..HEADER_LEN].try_into().unwrap_or([0u8; 4]);
            let pkt_size = u32::from_be_bytes(pkt_size_bytes) as usize;

            if lock.len >= HEADER_LEN + pkt_size {
                let _ = lock.read(header);
                let copy_len = std::cmp::min(buf.len(), pkt_size);
                if copy_len > 0 {
                    let _ = lock.read(&mut buf[..copy_len]);
                }
                if pkt_size > copy_len {
                    let _ = lock.discard(pkt_size - copy_len);
                }
                drop(lock);
                self.notify_write();
                return Ok(Some((copy_len, pkt_size)));
            } else if lock.closed {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "UdpSocketJni closed during read",
                ));
            }
        } else if lock.closed {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "UdpSocketJni closed during read",
            ));
        }
        Ok(None)
    }

    /// Attempts to read data immediately without blocking or yielding. Returns 0 if empty.
    pub fn try_read(&self, buf: &mut [u8]) -> usize {
        if buf.is_empty() {
            return 0;
        }
        let mut lock = self.inner.lock().unwrap();
        if lock.is_empty() {
            0
        } else {
            let n = lock.read(buf);
            drop(lock);
            if n > 0 {
                self.notify_write();
            }
            n
        }
    }

    /// Attempts to write data immediately up to the available space without blocking or yielding.
    pub fn try_write(&self, data: &[u8]) -> usize {
        if data.is_empty() {
            return 0;
        }
        let mut lock = self.inner.lock().unwrap();
        let n = lock.write(data);
        drop(lock);
        if n > 0 {
            self.notify_read();
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn test_ring_buffer_basic_sync() {
        let rb = BlockingRingBuffer::new(10);
        assert_eq!(rb.capacity(), 10);
        assert!(rb.is_empty());
        assert_eq!(rb.available_space(), 10);

        let written = rb.write(b"hello");
        assert_eq!(written, 5);
        assert_eq!(rb.len(), 5);
        assert_eq!(rb.available_space(), 5);

        let mut buf = [0u8; 10];
        let read = rb.read(&mut buf);
        assert_eq!(read, 5);
        assert_eq!(&buf[..read], b"hello");
        assert!(rb.is_empty());

        // Test wraparound
        rb.write(b"12345678"); // 8 bytes written
        let mut small_buf = [0u8; 5];
        let read = rb.read(&mut small_buf);
        assert_eq!(read, 5);
        assert_eq!(&small_buf, b"12345");
        // 3 bytes remain (`678`)
        assert_eq!(rb.len(), 3);

        rb.write(b"abcdef"); // 6 bytes written (`678abcdef`)
        assert_eq!(rb.len(), 9);

        let mut out = [0u8; 20];
        let read = rb.read(&mut out);
        assert_eq!(read, 9);
        assert_eq!(&out[..read], b"678abcdef");
        assert!(rb.is_empty());
    }

    #[test]
    fn test_ring_buffer_sync_blocking() {
        let rb = Arc::new(BlockingRingBuffer::new(5));
        let rb_clone = rb.clone();

        let handle = std::thread::spawn(move || {
            let mut buf = [0u8; 10];
            let read = rb_clone.read(&mut buf);
            (read, buf[0..read].to_vec())
        });

        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(rb.len(), 0);

        rb.write(b"data");
        let (read_len, data) = handle.join().unwrap();
        assert_eq!(read_len, 4);
        assert_eq!(data, b"data");
    }

    #[tokio::test]
    async fn test_ring_buffer_async_blocking() {
        let rb = Arc::new(BlockingRingBuffer::new(5));
        let rb_clone = rb.clone();

        let handle = tokio::spawn(async move {
            let mut buf = [0u8; 10];
            let read = rb_clone.read_async(&mut buf).await;
            (read, buf[0..read].to_vec())
        });

        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(rb.len(), 0);

        rb.write_async(b"async").await;
        let (read_len, data) = handle.await.unwrap();
        assert_eq!(read_len, 5);
        assert_eq!(data, b"async");
    }

    #[test]
    fn test_ring_buffer_chunked_write_when_exceeding_capacity() {
        let rb = Arc::new(BlockingRingBuffer::new(4));
        let rb_clone = rb.clone();

        let handle = std::thread::spawn(move || {
            let mut result = Vec::new();
            let mut buf = [0u8; 3];
            while result.len() < 10 {
                let n = rb_clone.read(&mut buf);
                if n == 0 {
                    break;
                }
                result.extend_from_slice(&buf[..n]);
            }
            result
        });

        let written = rb.write(b"0123456789");
        assert_eq!(written, 10);

        let data = handle.join().unwrap();
        assert_eq!(data, b"0123456789");
    }

    #[test]
    fn test_ring_buffer_close() {
        let rb = Arc::new(BlockingRingBuffer::new(10));
        let rb_clone = rb.clone();

        let handle = std::thread::spawn(move || {
            let mut buf = [0u8; 10];
            rb_clone.read(&mut buf)
        });

        std::thread::sleep(Duration::from_millis(30));
        rb.close();

        let read = handle.join().unwrap();
        assert_eq!(read, 0);
        assert!(rb.is_closed());
    }
}
