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
//! Defines the structure of Weave protocol packets, including control and data packets.
use byteorder::{BigEndian, WriteBytesExt};
use nom::{
    bits,
    bytes::complete::take_while,
    combinator::{map, map_res},
    error::{Error, ErrorKind, ParseError},
    number::complete::be_u16,
    sequence::tuple,
    IResult,
};
use std::{
    convert::TryFrom,
    io::{self},
};

// Define type aliases for complex `IResult` types to improve readability.
type BitResult<'a> = IResult<(&'a [u8], usize), (bool, u8, u8), Error<(&'a [u8], usize)>>;
type HeaderResult<'a> = IResult<&'a [u8], (bool, u8, u8), Error<&'a [u8]>>;

/// `PacketError` enumerates the possible errors that can occur during packet parsing.
///
/// This custom error type provides more specific information than a generic `io::Error`,
/// allowing for more precise error handling and debugging. It distinguishes between
/// general parsing errors from the `nom` library and specific protocol-level errors,
/// such as an invalid packet counter or an unrecognized control command.
#[derive(Debug, PartialEq, Eq, Clone)]
pub(crate) enum PacketError {
    /// An error from the `nom` parser, indicating a failure in the parsing process.
    Nom(ErrorKind),
    /// The packet counter did not match the expected value, indicating a potential
    /// out-of-sequence or dropped packet.
    InvalidPacketCounter,
    /// The control command was not recognized, which could indicate a version mismatch
    /// or a corrupted packet.
    InvalidControlCommand,
    /// The close reason was not recognized, which might occur if the peer sends a
    /// non-standard close code.
    InvalidCloseReason,
}

impl From<nom::Err<Error<&[u8]>>> for PacketError {
    fn from(err: nom::Err<Error<&[u8]>>) -> Self {
        match err {
            nom::Err::Incomplete(_) => PacketError::Nom(ErrorKind::Complete),
            nom::Err::Error(e) | nom::Err::Failure(e) => PacketError::Nom(e.code),
        }
    }
}

impl From<nom::Err<PacketError>> for PacketError {
    fn from(err: nom::Err<PacketError>) -> Self {
        match err {
            nom::Err::Incomplete(_) => PacketError::Nom(ErrorKind::Complete),
            nom::Err::Error(e) | nom::Err::Failure(e) => e,
        }
    }
}

impl<I> ParseError<I> for PacketError {
    fn from_error_kind(_input: I, kind: ErrorKind) -> Self {
        PacketError::Nom(kind)
    }

    fn append(_input: I, kind: ErrorKind, _other: Self) -> Self {
        PacketError::Nom(kind)
    }
}

impl std::fmt::Display for PacketError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PacketError::Nom(kind) => write!(f, "Nom parsing error: {kind:?}"),
            PacketError::InvalidPacketCounter => write!(f, "Invalid packet counter"),
            PacketError::InvalidControlCommand => write!(f, "Invalid control command"),
            PacketError::InvalidCloseReason => write!(f, "Invalid close reason"),
        }
    }
}

impl std::error::Error for PacketError {}

/// `Packet` represents the two main types of packets in the Weave protocol: `Control` and `Data`.
///
/// This enum is the primary entry point for parsing and serializing Weave packets. It encapsulates
/// the logic for distinguishing between control and data packets based on the packet header.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Packet {
    /// A control packet for connection management and error signaling.
    Control(ControlPacket),
    /// A data packet for transmitting application-level messages.
    Data(DataPacket),
}

/// `ControlPacket` is a struct that represents a control packet for connection management
/// and error signaling.
///
/// Control packets are used to establish, maintain, and close Weave connections. They are
/// distinguished by their `ControlCommand`, which defines the specific action to be taken.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ControlPacket {
    pub(crate) command: ControlCommand,
}

/// `DataPacket` is a struct that represents a data packet for transmitting application-level
/// messages.
///
/// Data packets are used to send fragmented or unfragmented messages between peers. The
/// `first_packet` and `last_packet` flags are used to reassemble fragmented messages.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DataPacket {
    pub(crate) first_packet: bool,
    pub(crate) last_packet: bool,
    pub(crate) payload: Vec<u8>,
}

/// `ControlCommand` enumerates the different control commands that can be sent in a `ControlPacket`.
///
/// These commands are the core of the Weave connection management protocol, allowing peers to
/// negotiate connection parameters, confirm the connection, and close it gracefully.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ControlCommand {
    /// Initiates a connection, specifying the supported protocol versions and the maximum
    /// packet size.
    ConnectionRequest { min_version: u16, max_version: u16, max_packet_size: u16, data: Vec<u8> },
    /// Confirms a connection, selecting a protocol version and packet size from the ranges
    /// proposed in the `ConnectionRequest`.
    ConnectionConfirm { selected_version: u16, selected_packet_size: u16, data: Vec<u8> },
    /// Closes the connection, providing a reason for the closure.
    Close { reason: CloseReason },
}

/// `CloseReason` enumerates the reasons for closing a Weave connection.
///
/// This enum provides a standardized set of reasons for connection closure, which can be
/// useful for debugging and error handling.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[repr(u16)]
pub(crate) enum CloseReason {
    CloseWithoutError = 0x00,
    UnknownError = 0x01,
    NoCommonVersionSupported = 0x02,
    ReceivedPacketOutOfSequence = 0x03,
    ApplicationError = 0x80,
}
impl TryFrom<u16> for CloseReason {
    type Error = PacketError;

    fn try_from(val: u16) -> Result<Self, Self::Error> {
        match val {
            0x00 => Ok(CloseReason::CloseWithoutError),
            0x01 => Ok(CloseReason::UnknownError),
            0x02 => Ok(CloseReason::NoCommonVersionSupported),
            0x03 => Ok(CloseReason::ReceivedPacketOutOfSequence),
            0x80 => Ok(CloseReason::ApplicationError),
            _ => Err(PacketError::InvalidCloseReason),
        }
    }
}

/// `parse_data_packet` is a helper function that parses the payload of a data packet.
///
/// This function is responsible for extracting the `first_packet` and `last_packet` flags
/// from the header and capturing the rest of the input as the payload.
fn parse_data_packet(header: u8, payload_bytes: &[u8]) -> IResult<&[u8], DataPacket, PacketError> {
    let first_packet = (header & 0x01) != 0;
    let last_packet = (header & 0x02) != 0;
    let packet = DataPacket { first_packet, last_packet, payload: payload_bytes.to_vec() };
    if let Some(remaining) = payload_bytes.get(payload_bytes.len()..) {
        Ok((remaining, packet))
    } else {
        Err(nom::Err::Failure(PacketError::Nom(ErrorKind::Complete)))
    }
}

/// `parse_control_packet` is a helper function that parses the payload of a control packet.
///
/// This function reads the control command number from the header and then dispatches to the
/// appropriate parser for the specific command. It returns a `ControlPacket` with the parsed
/// command.
fn parse_control_packet(header: u8, input: &[u8]) -> IResult<&[u8], ControlPacket, PacketError> {
    let command_num = header & 0x0F;
    let (input, command) = match command_num {
        0 => map(
            tuple((be_u16, be_u16, be_u16, take_while(|_| true))),
            |(min_version, max_version, max_packet_size, data): (u16, u16, u16, &[u8])| {
                ControlCommand::ConnectionRequest {
                    min_version,
                    max_version,
                    max_packet_size,
                    data: data.to_vec(),
                }
            },
        )(input)
        .map_err(|_: nom::Err<Error<_>>| nom::Err::Failure(PacketError::InvalidControlCommand))?,
        1 => map(
            tuple((be_u16, be_u16, take_while(|_| true))),
            |(selected_version, selected_packet_size, data): (u16, u16, &[u8])| {
                ControlCommand::ConnectionConfirm {
                    selected_version,
                    selected_packet_size,
                    data: data.to_vec(),
                }
            },
        )(input)
        .map_err(|_: nom::Err<Error<_>>| nom::Err::Failure(PacketError::InvalidControlCommand))?,
        2 => {
            map(map_res(be_u16, CloseReason::try_from), |reason| ControlCommand::Close { reason })(
                input,
            )
            .map_err(|_: nom::Err<Error<_>>| {
                nom::Err::Failure(PacketError::InvalidControlCommand)
            })?
        }
        _ => return Err(nom::Err::Failure(PacketError::InvalidControlCommand)),
    };
    Ok((input, ControlPacket { command }))
}

/// `parse_header` is a helper function that parses the header of a Weave packet.
///
/// This function uses the `nom` bits parser to extract the `is_data_packet` flag, the
/// packet counter, and the header flags from the first byte of the input.
fn parse_header(input: &[u8]) -> IResult<&[u8], (bool, u8, u8), PacketError> {
    fn inner_parser(input: (&[u8], usize)) -> BitResult {
        tuple((
            map(bits::complete::take(1u8), |b: u8| b != 0),
            bits::complete::take(3u8),
            bits::complete::take(4u8),
        ))(input)
    }
    let result: HeaderResult = bits(inner_parser)(input);
    result.map_err(|e| match e {
        nom::Err::Incomplete(n) => nom::Err::Incomplete(n),
        nom::Err::Error(_) | nom::Err::Failure(_) => {
            nom::Err::Failure(PacketError::Nom(ErrorKind::Verify))
        }
    })
}

impl Packet {
    /// `from_bytes` is the primary entry point for parsing a raw byte slice into a `Packet`.
    ///
    /// This function takes a byte slice and the expected packet counter as input. It uses
    /// `from_bytes_nom` to perform the parsing and then maps the `nom` error to a
    /// `PacketError` for more specific error handling.
    pub(crate) fn from_bytes(bytes: &[u8], packet_counter: u8) -> Result<Self, PacketError> {
        match Self::from_bytes_nom(bytes, packet_counter) {
            Ok((_, packet)) => Ok(packet),
            Err(e) => Err(e.into()),
        }
    }

    /// `from_bytes_nom` is a helper function that uses the `nom` parser to parse a byte slice
    /// into a `Packet`.
    ///
    /// This function first parses the header to determine if the packet is a control or data
    /// packet and to verify the packet counter. It then dispatches to the appropriate
    /// parser for the rest of the packet.
    fn from_bytes_nom(bytes: &[u8], packet_counter: u8) -> IResult<&[u8], Self, PacketError> {
        let (payload_bytes, (is_data_packet, counter, header_flags)) = parse_header(bytes)?;

        if counter != packet_counter {
            return Err(nom::Err::Failure(PacketError::InvalidPacketCounter));
        }

        if is_data_packet {
            let (remaining, data_packet) = parse_data_packet(header_flags, payload_bytes)?;
            Ok((remaining, Packet::Data(data_packet)))
        } else {
            let (remaining, control_packet) = parse_control_packet(header_flags, payload_bytes)?;
            Ok((remaining, Packet::Control(control_packet)))
        }
    }

    /// `to_bytes` serializes the `Packet` into a byte vector for transmission.
    ///
    /// This function constructs the packet header based on the packet type and the provided
    /// packet counter. It then appends the payload to the header to create the final
    /// byte vector.
    pub(crate) fn to_bytes(&self, packet_counter: u8) -> Result<Vec<u8>, io::Error> {
        let mut bytes = Vec::new();
        let counter = packet_counter & 0x07; // Ensure counter is 3 bits

        match self {
            Packet::Data(p) => {
                let mut flags = 0u8;
                if p.first_packet {
                    flags |= 0x01;
                }
                if p.last_packet {
                    flags |= 0x02;
                }
                let header = 0x80 | (counter << 4) | flags;
                bytes.push(header);
                bytes.extend_from_slice(&p.payload);
            }
            Packet::Control(p) => {
                let (command_num, payload) = match &p.command {
                    ControlCommand::ConnectionRequest {
                        min_version,
                        max_version,
                        max_packet_size,
                        data,
                    } => {
                        let mut payload = Vec::with_capacity(6);
                        payload.write_u16::<BigEndian>(*min_version)?;
                        payload.write_u16::<BigEndian>(*max_version)?;
                        payload.write_u16::<BigEndian>(*max_packet_size)?;
                        payload.extend_from_slice(data);
                        (0, payload)
                    }
                    ControlCommand::ConnectionConfirm {
                        selected_version,
                        selected_packet_size,
                        data,
                    } => {
                        let mut payload = Vec::with_capacity(4);
                        payload.write_u16::<BigEndian>(*selected_version)?;
                        payload.write_u16::<BigEndian>(*selected_packet_size)?;
                        payload.extend_from_slice(data);
                        (1, payload)
                    }
                    ControlCommand::Close { reason } => {
                        let mut payload = Vec::with_capacity(2);
                        payload.write_u16::<BigEndian>(*reason as u16)?;
                        (2, payload)
                    }
                };
                let header = (counter << 4) | command_num;
                bytes.push(header);
                bytes.extend_from_slice(&payload);
            }
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
