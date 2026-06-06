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
//! Processes a stream of raw Weave packets, separating them into control and data streams.
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::packet::{ControlCommand, DataPacket, Packet};

/// A processor that consumes raw `Packet`s and separates them into streams of
/// higher-level `ControlCommand`s and reassembled data messages.
pub(crate) struct PacketProcessor {
    pub(crate) handle: JoinHandle<()>,
}

impl PacketProcessor {
    /// Creates a new `PacketProcessor` and starts its processing loop.
    ///
    /// It takes a receiver for raw packets and returns the processor itself,
    /// along with new receivers for control commands and data messages.
    pub(crate) fn new(
        mut packet_rx: mpsc::UnboundedReceiver<Packet>,
    ) -> (Self, mpsc::UnboundedReceiver<ControlCommand>, mpsc::UnboundedReceiver<Vec<u8>>) {
        let (control_tx, control_rx) = mpsc::unbounded_channel();
        let (data_tx, data_rx) = mpsc::unbounded_channel();

        let handle = tokio::spawn(async move {
            let mut reassembly_buffer = Vec::new();
            while let Some(packet) = packet_rx.recv().await {
                match packet {
                    Packet::Control(control_packet) => {
                        if control_tx.send(control_packet.command).is_err() {
                            // Downstream receivers have been dropped, so exit.
                            break;
                        }
                    }
                    Packet::Data(DataPacket { payload, first_packet, last_packet }) => {
                        if first_packet {
                            reassembly_buffer.clear();
                        }
                        reassembly_buffer.extend_from_slice(&payload);
                        if last_packet && data_tx.send(reassembly_buffer.clone()).is_err() {
                            // Downstream receiver has been dropped, so exit.
                            break;
                        }
                    }
                }
            }
        });

        (Self { handle }, control_rx, data_rx)
    }
}

impl Drop for PacketProcessor {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

#[cfg(test)]
mod tests;
