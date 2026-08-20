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

#![allow(unsafe_code)]

use log::{debug, warn};
use objc2::rc::Retained;
use objc2_foundation::{NSOutputStream, NSStreamStatus};
use std::io;
use std::ptr::NonNull;

pub struct L2CAPWriter {
    stream: Retained<NSOutputStream>,
}

impl L2CAPWriter {
    pub fn new(stream: Retained<NSOutputStream>) -> Self {
        debug!("L2CAPWriter: Opening Objective-C NSOutputStream");
        stream.open();
        Self { stream }
    }
}

impl io::Write for L2CAPWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }

        let Some(buffer_ptr) = NonNull::new(buf.as_ptr() as *mut u8) else {
            return Err(io::Error::other("Buffer pointer was null"));
        };
        let result: isize = unsafe { self.stream.write_maxLength(buffer_ptr, buf.len()) };

        match result {
            n if n > 0 => {
                debug!("L2CAPWriter: Transmitted {n} bytes over NSOutputStream");
                Ok(n as usize)
            }
            0 => {
                warn!("L2CAPWriter: Failed to write bytes (stream full or closed)");
                Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "Failed to write any bytes (stream full or closed)",
                ))
            }
            _ => {
                let error_desc = if let Some(err) = self.stream.streamError() {
                    err.localizedDescription().to_string()
                } else {
                    "Unknown NSOutputStream error".to_string()
                };
                warn!("L2CAPWriter: NSOutputStream write failed: {error_desc}");
                Err(io::Error::other(error_desc))
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        // NSOutputStream writes directly; there is no explicit user-space buffer to flush.
        // However, we check if the stream is okay.
        let status = self.stream.streamStatus();
        if status == NSStreamStatus::Error || status == NSStreamStatus::NotOpen {
            return Err(io::Error::other("Stream is not healthy"));
        }
        Ok(())
    }
}

impl Drop for L2CAPWriter {
    fn drop(&mut self) {
        self.stream.close();
    }
}

// SAFETY:
// - Send: L2CAPWriter owns the Retained<NSOutputStream>, which is a pointer.
//   Transferring ownership to another thread is safe.
// - Sync: NSOutputStream is not thread-safe. However, `io::Write` methods take
//   `&mut self`, ensuring that only one thread can write to the stream at any given time.
unsafe impl Send for L2CAPWriter {}
unsafe impl Sync for L2CAPWriter {}
