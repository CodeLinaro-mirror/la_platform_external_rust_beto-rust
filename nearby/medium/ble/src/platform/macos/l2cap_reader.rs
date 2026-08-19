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
use objc2_foundation::NSInputStream;
use std::io;
use std::ptr::NonNull;

pub struct L2CAPReader {
    // Retained ensures the stream stays alive as long as this reader exists
    stream: Retained<NSInputStream>,
}

impl L2CAPReader {
    pub fn new(stream: Retained<NSInputStream>) -> Self {
        debug!("L2CAPReader: Opening Objective-C NSInputStream");
        stream.open();
        Self { stream }
    }
}

impl io::Read for L2CAPReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }

        let Some(buffer_ptr) = NonNull::new(buf.as_mut_ptr()) else {
            return Err(io::Error::other("Buffer pointer was null"));
        };
        let result: isize = unsafe { self.stream.read_maxLength(buffer_ptr, buf.len()) };

        match result {
            n if n > 0 => {
                debug!("L2CAPReader: Received {n} bytes from NSInputStream");
                Ok(n as usize)
            }
            0 => {
                debug!("L2CAPReader: NSInputStream reached EOF (0 bytes read)");
                Ok(0)
            }
            _ => {
                let error_desc = if let Some(err) = self.stream.streamError() {
                    err.localizedDescription().to_string()
                } else {
                    "Unknown NSInputStream error".to_string()
                };
                warn!("L2CAPReader: NSInputStream read failed: {error_desc}");
                Err(io::Error::other(error_desc))
            }
        }
    }
}

impl Drop for L2CAPReader {
    fn drop(&mut self) {
        self.stream.close();
    }
}

// NSInputStream is not generic thread-safe, BUT:
// - Send: We are transferring ownership of the pointer. This is safe.
// - Sync: std::io::Read takes `&mut self`. The Rust borrow checker prevents
//   simultaneous access to `read()` from multiple threads.
unsafe impl Send for L2CAPReader {}
unsafe impl Sync for L2CAPReader {}
