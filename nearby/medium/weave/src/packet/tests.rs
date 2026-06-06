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
//! Test cases for the packet module.

use super::{CloseReason, ControlCommand, ControlPacket, DataPacket, Packet, PacketError};
use anyhow::Result;
use nom::error::ErrorKind;

/// Verifies that a control packet can be serialized and deserialized correctly.
#[test]
fn test_control_packet_serialization() -> Result<()> {
    let packet = Packet::Control(ControlPacket {
        command: ControlCommand::Close { reason: CloseReason::CloseWithoutError },
    });
    let bytes = packet.to_bytes(0)?;
    assert_eq!(bytes, vec![0x02, 0x00, 0x00]);
    let parsed_packet = Packet::from_bytes(&bytes, 0)?;
    assert_eq!(packet, parsed_packet);
    Ok(())
}

/// Verifies that a data packet can be serialized and deserialized correctly.
#[test]
fn test_data_packet_serialization() -> Result<()> {
    let packet = Packet::Data(DataPacket {
        first_packet: true,
        last_packet: true,
        payload: vec![0x01, 0x02, 0x03],
    });
    let bytes = packet.to_bytes(0)?;
    assert_eq!(bytes, vec![0x83, 0x01, 0x02, 0x03]);
    let parsed_packet = Packet::from_bytes(&bytes, 0)?;
    assert_eq!(packet, parsed_packet);
    Ok(())
}

/// Verifies that a connection request packet can be serialized and deserialized correctly.
#[test]
fn test_connection_request_serialization() -> Result<()> {
    let packet = Packet::Control(ControlPacket {
        command: ControlCommand::ConnectionRequest {
            min_version: 1,
            max_version: 2,
            max_packet_size: 100,
            data: vec![5, 6, 7, 8],
        },
    });
    let bytes = packet.to_bytes(1)?;
    assert_eq!(bytes, vec![0x10, 0x00, 0x01, 0x00, 0x02, 0x00, 0x64, 0x05, 0x06, 0x07, 0x08]);
    let parsed_packet = Packet::from_bytes(&bytes, 1)?;
    assert_eq!(packet, parsed_packet);
    Ok(())
}

/// Verifies that a connection confirm packet can be serialized and deserialized correctly.
#[test]
fn test_connection_confirm_serialization() -> Result<()> {
    let packet = Packet::Control(ControlPacket {
        command: ControlCommand::ConnectionConfirm {
            selected_version: 1,
            selected_packet_size: 80,
            data: vec![9, 10],
        },
    });
    let bytes = packet.to_bytes(2)?;
    assert_eq!(bytes, vec![0x21, 0x00, 0x01, 0x00, 0x50, 0x09, 0x0a]);
    let parsed_packet = Packet::from_bytes(&bytes, 2)?;
    assert_eq!(packet, parsed_packet);
    Ok(())
}

/// Verifies that a u16 can be correctly converted into a `CloseReason`.
#[test]
fn test_close_reason_from_u16() -> Result<()> {
    assert_eq!(CloseReason::try_from(0x00)?, CloseReason::CloseWithoutError);
    assert_eq!(CloseReason::try_from(0x01)?, CloseReason::UnknownError);
    assert_eq!(CloseReason::try_from(0x02)?, CloseReason::NoCommonVersionSupported);
    assert_eq!(CloseReason::try_from(0x03)?, CloseReason::ReceivedPacketOutOfSequence);
    assert_eq!(CloseReason::try_from(0x80)?, CloseReason::ApplicationError);
    assert!(matches!(CloseReason::try_from(0xFF), Err(PacketError::InvalidCloseReason)));
    Ok(())
}

/// Verifies that a packet with a mismatched counter is rejected.
#[test]
fn test_packet_counter_mismatch() {
    let bytes = vec![0x83, 0x01, 0x02, 0x03]; // Counter is 0
    let result = Packet::from_bytes(&bytes, 1);
    assert!(matches!(result, Err(PacketError::InvalidPacketCounter)));
}

/// Verifies that a packet with an unknown control command is rejected.
#[test]
fn test_unknown_control_command() {
    let bytes = vec![0x0F, 0x00, 0x00]; // Command is 15 (invalid)
    let result = Packet::from_bytes(&bytes, 0);
    assert!(matches!(result, Err(PacketError::InvalidControlCommand)));
}

/// Verifies that an empty packet is rejected.
#[test]
fn test_empty_packet() {
    let bytes = vec![];
    let result = Packet::from_bytes(&bytes, 0);
    assert!(matches!(result, Err(PacketError::Nom(ErrorKind::Verify))));
}

/// Verifies that a truncated connection request packet is rejected.
#[test]
fn test_truncated_connection_request() {
    let bytes = vec![0x10, 0x00, 0x01]; // Missing version and packet size
    let result = Packet::from_bytes(&bytes, 1);
    assert!(matches!(result, Err(PacketError::InvalidControlCommand)));
}

/// Verifies that a truncated connection confirm packet is rejected.
#[test]
fn test_truncated_connection_confirm() {
    let bytes = vec![0x21, 0x00, 0x01]; // Missing packet size
    let result = Packet::from_bytes(&bytes, 2);
    assert!(matches!(result, Err(PacketError::InvalidControlCommand)));
}

/// Verifies that a truncated close packet is rejected.
#[test]
fn test_truncated_close() {
    let bytes = vec![0x02, 0x00]; // Missing reason code byte
    let result = Packet::from_bytes(&bytes, 0);
    assert!(matches!(result, Err(PacketError::InvalidControlCommand)));
}

/// Verifies that a data packet with no payload is handled correctly.
#[test]
fn test_data_packet_no_payload() -> Result<()> {
    let packet =
        Packet::Data(DataPacket { first_packet: false, last_packet: false, payload: vec![] });
    let bytes = packet.to_bytes(3)?;
    assert_eq!(bytes, vec![0xb0]);
    let parsed_packet = Packet::from_bytes(&bytes, 3)?;
    assert_eq!(packet, parsed_packet);
    Ok(())
}

/// Verifies that the `Display` implementation for `PacketError` works correctly.
#[test]
fn test_packet_error_display() {
    assert_eq!(format!("{}", PacketError::Nom(ErrorKind::Alpha)), "Nom parsing error: Alpha");
    assert_eq!(format!("{}", PacketError::InvalidPacketCounter), "Invalid packet counter");
    assert_eq!(format!("{}", PacketError::InvalidControlCommand), "Invalid control command");
    assert_eq!(format!("{}", PacketError::InvalidCloseReason), "Invalid close reason");
}

/// Verifies that a connection request packet with empty data can be serialized and deserialized.
#[test]
fn test_connection_request_empty_data() -> Result<()> {
    let packet = Packet::Control(ControlPacket {
        command: ControlCommand::ConnectionRequest {
            min_version: 1,
            max_version: 2,
            max_packet_size: 100,
            data: vec![],
        },
    });
    let bytes = packet.to_bytes(1)?;
    assert_eq!(bytes, vec![0x10, 0x00, 0x01, 0x00, 0x02, 0x00, 0x64]);
    let parsed_packet = Packet::from_bytes(&bytes, 1)?;
    assert_eq!(packet, parsed_packet);
    Ok(())
}

/// Verifies that a connection confirm packet with empty data can be serialized and deserialized.
#[test]
fn test_connection_confirm_empty_data() -> Result<()> {
    let packet = Packet::Control(ControlPacket {
        command: ControlCommand::ConnectionConfirm {
            selected_version: 1,
            selected_packet_size: 80,
            data: vec![],
        },
    });
    let bytes = packet.to_bytes(2)?;
    assert_eq!(bytes, vec![0x21, 0x00, 0x01, 0x00, 0x50]);
    let parsed_packet = Packet::from_bytes(&bytes, 2)?;
    assert_eq!(packet, parsed_packet);
    Ok(())
}
