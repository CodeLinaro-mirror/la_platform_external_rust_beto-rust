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

use objc2::rc::Retained;
use objc2_core_bluetooth::CBL2CAPChannel;

use crate::platform::macos::l2cap_reader::L2CAPReader;
use crate::platform::macos::l2cap_writer::L2CAPWriter;

#[derive(Clone, Debug)]
pub(crate) struct L2CAPChannel {
    pub(crate) channel: Retained<CBL2CAPChannel>,
}

// SAFETY:
// - Send: L2CAPChannel owns the Retained<CBL2CAPChannel>, which is a pointer.
//   Transferring ownership to another thread is safe.
// - Sync: CBL2CAPChannel is not inherently thread-safe. However, the only methods we call
//   on it are `inputStream()`, `outputStream()`, and closing them. The streams themselves
//   are wrapped in `L2CAPReader` and `L2CAPWriter` which enforce exclusive access via
//   Rust's `&mut self` borrow checker for read/write operations.
unsafe impl Send for L2CAPChannel {}
unsafe impl Sync for L2CAPChannel {}

impl L2CAPChannel {
    pub(crate) fn new(l2cap_channel: Retained<CBL2CAPChannel>) -> Self {
        Self { channel: l2cap_channel }
    }

    pub(crate) fn close(&self) {
        unsafe {
            if let Some(input_stream) = self.channel.inputStream() {
                input_stream.close();
            }

            if let Some(output_stream) = self.channel.outputStream() {
                output_stream.close();
            }
        }
    }

    pub(crate) fn reader(&self) -> Option<Box<dyn std::io::Read + Send + Sync + 'static>> {
        unsafe {
            if let Some(input_stream) = self.channel.inputStream() {
                let reader = L2CAPReader::new(input_stream);
                Some(Box::new(reader))
            } else {
                None
            }
        }
    }

    pub(crate) fn writer(&self) -> Option<Box<dyn std::io::Write + Send + Sync + 'static>> {
        unsafe {
            if let Some(output_stream) = self.channel.outputStream() {
                let writer = L2CAPWriter::new(output_stream);
                Some(Box::new(writer))
            } else {
                None
            }
        }
    }
}
