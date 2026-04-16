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
//! Test cases for the packet_processor module.

use super::PacketProcessor;
use crate::packet::{CloseReason, ControlCommand, ControlPacket, DataPacket, Packet};
use anyhow::{Context, Result};
use tokio::sync::mpsc;

/// Verifies that the packet processor can correctly distinguish between control and data packets.
#[tokio::test]
async fn test_packet_processor() -> Result<()> {
    let (tx, rx) = mpsc::unbounded_channel();
    let (_processor, mut control_rx, mut data_rx) = PacketProcessor::new(rx);

    let control_packet = Packet::Control(ControlPacket {
        command: ControlCommand::Close { reason: CloseReason::CloseWithoutError },
    });
    tx.send(control_packet).context("Failed to send control packet")?;

    let data_packet = Packet::Data(DataPacket {
        first_packet: true,
        last_packet: true,
        payload: vec![0x01, 0x02, 0x03],
    });
    tx.send(data_packet).context("Failed to send data packet")?;

    let received_control = control_rx.recv().await.context("Failed to receive control packet")?;
    assert_eq!(received_control, ControlCommand::Close { reason: CloseReason::CloseWithoutError });

    let received_data = data_rx.recv().await.context("Failed to receive data packet")?;
    assert_eq!(received_data, vec![0x01, 0x02, 0x03]);
    Ok(())
}

/// Verifies that the packet processor can correctly reassemble fragmented data packets.
#[tokio::test]
async fn test_fragmented_data_packet_reassembly() -> Result<()> {
    let (tx, rx) = mpsc::unbounded_channel();
    let (_processor, mut _control_rx, mut data_rx) = PacketProcessor::new(rx);

    let packet1 = Packet::Data(DataPacket {
        first_packet: true,
        last_packet: false,
        payload: vec![0x01, 0x02],
    });
    tx.send(packet1).context("Failed to send first fragmented packet")?;

    let packet2 = Packet::Data(DataPacket {
        first_packet: false,
        last_packet: true,
        payload: vec![0x03, 0x04],
    });
    tx.send(packet2).context("Failed to send second fragmented packet")?;

    let received_data = data_rx.recv().await.context("Failed to receive reassembled data")?;
    assert_eq!(received_data, vec![0x01, 0x02, 0x03, 0x04]);
    Ok(())
}
