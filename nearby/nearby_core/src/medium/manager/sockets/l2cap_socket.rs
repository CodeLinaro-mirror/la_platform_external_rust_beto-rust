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

//! Provides a PhysicalSocket implementation for BLE L2CAP.

use crate::medium::utils::{AsyncReader, AsyncWriter};
use crate::medium::{ConnectionMedium, MediumReader, MediumWriter, PhysicalSocket};
use async_trait::async_trait;
use ble::api::L2capConnection;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

/// A `PhysicalSocket` implementation for BLE L2CAP connections.
pub struct L2capSocket {
    reader: MediumReader,
    writer: MediumWriter,
    // L2CAP connection will be dropped and close the physical link when the socket is dropped.
    _connection: Box<dyn L2capConnection>,
}

impl L2capSocket {
    /// Creates a new `L2capSocket` from an existing `L2capConnection`.
    pub fn new(mut connection: Box<dyn L2capConnection>) -> Self {
        // SAFETY: The connection is new, so we can take the reader and writer.
        #[allow(clippy::expect_used)]
        let reader = connection.reader().expect("Failed to get reader from new connection");
        #[allow(clippy::expect_used)]
        let writer = connection.writer().expect("Failed to get writer from new connection");
        Self {
            reader: MediumReader(Arc::new(AsyncMutex::new(Box::new(AsyncReader::new(reader))))),
            writer: MediumWriter(Arc::new(AsyncMutex::new(Box::new(AsyncWriter::new(writer))))),
            _connection: connection,
        }
    }
}

#[async_trait]
impl PhysicalSocket for L2capSocket {
    fn medium(&self) -> ConnectionMedium {
        ConnectionMedium::BleL2cap
    }

    fn reader(&self) -> MediumReader {
        self.reader.clone()
    }

    fn writer(&self) -> MediumWriter {
        self.writer.clone()
    }
}
