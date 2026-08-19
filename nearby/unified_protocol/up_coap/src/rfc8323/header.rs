// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::rfc8323::error::MessageError;
use core::{convert::TryFrom, fmt};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExtendedLengthByte {
    None,
    OneByte(u8),
    TwoByte(u16),
    FourByte(u32),
}

impl From<usize> for ExtendedLengthByte {
    fn from(len: usize) -> ExtendedLengthByte {
        match len {
            0..=12 => ExtendedLengthByte::None,
            13..=268 => ExtendedLengthByte::OneByte((len - 13) as u8),
            269..=65804 => ExtendedLengthByte::TwoByte((len - 269) as u16),
            _ => ExtendedLengthByte::FourByte((len - 65805) as u32),
        }
    }
}

/// The raw byte header representation, useful for encoding/decoding directly.
#[derive(Debug, Clone)]
pub struct HeaderRaw {
    pub len_tkl: u8,
    pub extended_len: ExtendedLengthByte,
    pub code: u8,
}

impl HeaderRaw {
    /// Writes the header into the given buffer.
    pub fn serialize_into(&self, buf: &mut Vec<u8>) -> Result<(), MessageError> {
        // RFC8323 header is at least 2 bytes (len_tkl and code) plus extended length.
        // We need to ensure we can at least push these.
        buf.push(self.len_tkl);
        match self.extended_len {
            ExtendedLengthByte::None => {}
            ExtendedLengthByte::OneByte(v) => {
                buf.extend_from_slice(&v.to_be_bytes());
            }
            ExtendedLengthByte::TwoByte(v) => {
                buf.extend_from_slice(&v.to_be_bytes());
            }
            ExtendedLengthByte::FourByte(v) => {
                buf.extend_from_slice(&v.to_be_bytes());
            }
        }
        buf.push(self.code);

        Ok(())
    }

    pub fn get_extended_len_size(&self) -> usize {
        match self.extended_len {
            ExtendedLengthByte::None => 0,
            ExtendedLengthByte::OneByte(_) => 1,
            ExtendedLengthByte::TwoByte(_) => 2,
            ExtendedLengthByte::FourByte(_) => 4,
        }
    }
}

impl Default for HeaderRaw {
    fn default() -> HeaderRaw {
        HeaderRaw {
            len_tkl: 0x00, // Len: 0, TKL: 0
            extended_len: ExtendedLengthByte::None,
            code: 0x00,
        }
    }
}

impl TryFrom<&[u8]> for HeaderRaw {
    type Error = MessageError;

    fn try_from(buf: &[u8]) -> Result<HeaderRaw, MessageError> {
        if buf.len() < 2 {
            return Err(MessageError::InvalidPacketLength);
        }

        let mut extended_len_size: usize = 0;
        let len_tkl = *buf.first().ok_or(MessageError::InvalidHeader)?;
        let extended_len: ExtendedLengthByte = match len_tkl >> 4 {
            0..=12 => ExtendedLengthByte::None,
            13 => {
                extended_len_size = 1;
                let v = *buf.get(1).ok_or(MessageError::InvalidPacketLength)?;
                ExtendedLengthByte::OneByte(v)
            }
            14 => {
                extended_len_size = 2;
                let len = u16::from_be_bytes(
                    buf.get(1..3)
                        .ok_or(MessageError::InvalidPacketLength)?
                        .try_into()
                        .map_err(|_| MessageError::InvalidHeader)?,
                );
                ExtendedLengthByte::TwoByte(len)
            }
            15 => {
                extended_len_size = 4;
                let len = u32::from_be_bytes(
                    buf.get(1..5)
                        .ok_or(MessageError::InvalidPacketLength)?
                        .try_into()
                        .map_err(|_| MessageError::InvalidHeader)?,
                );
                ExtendedLengthByte::FourByte(len)
            }
            _ => {
                return Err(MessageError::InvalidHeader);
            }
        };

        let code = *buf.get(extended_len_size + 1).ok_or(MessageError::InvalidPacketLength)?;
        Ok(HeaderRaw { len_tkl, extended_len, code })
    }
}

/// The detailed class (request/response/signaling) of a message with the code.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub enum MessageClass {
    Empty,
    Request(RequestType),
    Response(ResponseType),
    Signal(SignalType),
    Reserved(u8),
}

impl From<u8> for MessageClass {
    fn from(number: u8) -> MessageClass {
        match number {
            0x00 => MessageClass::Empty,

            0x01 => MessageClass::Request(RequestType::Get),
            0x02 => MessageClass::Request(RequestType::Post),
            0x03 => MessageClass::Request(RequestType::Put),
            0x04 => MessageClass::Request(RequestType::Delete),
            0x05 => MessageClass::Request(RequestType::Fetch),
            0x06 => MessageClass::Request(RequestType::Patch),
            0x07 => MessageClass::Request(RequestType::IPatch),

            0x41 => MessageClass::Response(ResponseType::Created),
            0x42 => MessageClass::Response(ResponseType::Deleted),
            0x43 => MessageClass::Response(ResponseType::Valid),
            0x44 => MessageClass::Response(ResponseType::Changed),
            0x45 => MessageClass::Response(ResponseType::Content),
            0x5F => MessageClass::Response(ResponseType::Continue),

            0x80 => MessageClass::Response(ResponseType::BadRequest),
            0x81 => MessageClass::Response(ResponseType::Unauthorized),
            0x82 => MessageClass::Response(ResponseType::BadOption),
            0x83 => MessageClass::Response(ResponseType::Forbidden),
            0x84 => MessageClass::Response(ResponseType::NotFound),
            0x85 => MessageClass::Response(ResponseType::MethodNotAllowed),
            0x86 => MessageClass::Response(ResponseType::NotAcceptable),
            0x89 => MessageClass::Response(ResponseType::Conflict),
            0x8C => MessageClass::Response(ResponseType::PreconditionFailed),
            0x8D => MessageClass::Response(ResponseType::RequestEntityTooLarge),
            0x8F => MessageClass::Response(ResponseType::UnsupportedContentFormat),
            0x88 => MessageClass::Response(ResponseType::RequestEntityIncomplete),
            0x96 => MessageClass::Response(ResponseType::UnprocessableEntity),
            0x9d => MessageClass::Response(ResponseType::TooManyRequests),

            0xA0 => MessageClass::Response(ResponseType::InternalServerError),
            0xA1 => MessageClass::Response(ResponseType::NotImplemented),
            0xA2 => MessageClass::Response(ResponseType::BadGateway),
            0xA3 => MessageClass::Response(ResponseType::ServiceUnavailable),
            0xA4 => MessageClass::Response(ResponseType::GatewayTimeout),
            0xA5 => MessageClass::Response(ResponseType::ProxyingNotSupported),
            0xA8 => MessageClass::Response(ResponseType::HopLimitReached),

            0xE1 => MessageClass::Signal(SignalType::Csm),
            0xE2 => MessageClass::Signal(SignalType::Ping),
            0xE3 => MessageClass::Signal(SignalType::Pong),
            0xE4 => MessageClass::Signal(SignalType::Release),
            0xE5 => MessageClass::Signal(SignalType::Abort),

            n => MessageClass::Reserved(n),
        }
    }
}

impl From<MessageClass> for u8 {
    fn from(class: MessageClass) -> u8 {
        match class {
            MessageClass::Empty => 0x00,

            MessageClass::Request(RequestType::Get) => 0x01,
            MessageClass::Request(RequestType::Post) => 0x02,
            MessageClass::Request(RequestType::Put) => 0x03,
            MessageClass::Request(RequestType::Delete) => 0x04,
            MessageClass::Request(RequestType::Fetch) => 0x05,
            MessageClass::Request(RequestType::Patch) => 0x06,
            MessageClass::Request(RequestType::IPatch) => 0x07,
            MessageClass::Request(RequestType::UnKnown) => 0x00, // Should not happen

            MessageClass::Response(ResponseType::Created) => 0x41,
            MessageClass::Response(ResponseType::Deleted) => 0x42,
            MessageClass::Response(ResponseType::Valid) => 0x43,
            MessageClass::Response(ResponseType::Changed) => 0x44,
            MessageClass::Response(ResponseType::Content) => 0x45,
            MessageClass::Response(ResponseType::Continue) => 0x5F,

            MessageClass::Response(ResponseType::BadRequest) => 0x80,
            MessageClass::Response(ResponseType::Unauthorized) => 0x81,
            MessageClass::Response(ResponseType::BadOption) => 0x82,
            MessageClass::Response(ResponseType::Forbidden) => 0x83,
            MessageClass::Response(ResponseType::NotFound) => 0x84,
            MessageClass::Response(ResponseType::MethodNotAllowed) => 0x85,
            MessageClass::Response(ResponseType::NotAcceptable) => 0x86,
            MessageClass::Response(ResponseType::Conflict) => 0x89,
            MessageClass::Response(ResponseType::PreconditionFailed) => 0x8C,
            MessageClass::Response(ResponseType::RequestEntityTooLarge) => 0x8D,
            MessageClass::Response(ResponseType::UnsupportedContentFormat) => 0x8F,
            MessageClass::Response(ResponseType::RequestEntityIncomplete) => 0x88,
            MessageClass::Response(ResponseType::UnprocessableEntity) => 0x96,
            MessageClass::Response(ResponseType::TooManyRequests) => 0x9d,

            MessageClass::Response(ResponseType::InternalServerError) => 0xA0,
            MessageClass::Response(ResponseType::NotImplemented) => 0xA1,
            MessageClass::Response(ResponseType::BadGateway) => 0xA2,
            MessageClass::Response(ResponseType::ServiceUnavailable) => 0xA3,
            MessageClass::Response(ResponseType::GatewayTimeout) => 0xA4,
            MessageClass::Response(ResponseType::ProxyingNotSupported) => 0xA5,
            MessageClass::Response(ResponseType::HopLimitReached) => 0xA8,
            MessageClass::Response(ResponseType::UnKnown) => 0x00, // Should not happen

            MessageClass::Signal(SignalType::Csm) => 0xE1,
            MessageClass::Signal(SignalType::Ping) => 0xE2,
            MessageClass::Signal(SignalType::Pong) => 0xE3,
            MessageClass::Signal(SignalType::Release) => 0xE4,
            MessageClass::Signal(SignalType::Abort) => 0xE5,
            MessageClass::Signal(SignalType::Unknown(c)) => c,

            MessageClass::Reserved(c) => c,
        }
    }
}

impl fmt::Display for MessageClass {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let code: u8 = (*self).into();
        let class_code = (0xE0 & code) >> 5;
        let detail_code = 0x1F & code;
        write!(f, "{class_code}.{detail_code:02}")
    }
}

/// The request codes.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub enum RequestType {
    Get,
    Post,
    Put,
    Delete,
    Fetch,
    Patch,
    IPatch,
    UnKnown,
}

/// The response codes.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub enum ResponseType {
    // 200 Codes
    Created,
    Deleted,
    Valid,
    Changed,
    Content,
    Continue,

    // 400 Codes
    BadRequest,
    Unauthorized,
    BadOption,
    Forbidden,
    NotFound,
    MethodNotAllowed,
    NotAcceptable,
    Conflict,
    PreconditionFailed,
    RequestEntityTooLarge,
    UnsupportedContentFormat,
    RequestEntityIncomplete,
    UnprocessableEntity,
    TooManyRequests,

    // 500 Codes
    InternalServerError,
    NotImplemented,
    BadGateway,
    ServiceUnavailable,
    GatewayTimeout,
    ProxyingNotSupported,
    HopLimitReached,

    UnKnown,
}

impl ResponseType {
    pub fn is_error(&self) -> bool {
        MessageClass::Response(*self) >= MessageClass::Response(ResponseType::BadRequest)
    }
}

impl MessageClass {
    pub fn is_signaling(&self) -> bool {
        matches!(self, MessageClass::Signal(_))
    }
}

/// The signaling codes.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub enum SignalType {
    Csm,
    Ping,
    Pong,
    Release,
    Abort,
    Unknown(u8),
}

/// The message header.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub len: usize,
    pub tkl: u8,
    pub code: MessageClass,
}

impl Default for Header {
    fn default() -> Header {
        Header::from_raw(&HeaderRaw::default())
    }
}

#[allow(dead_code)]
impl Header {
    /// Creates a new header.
    pub fn new() -> Header {
        Default::default()
    }

    /// Creates a new header from a raw header.
    pub fn from_raw(raw: &HeaderRaw) -> Header {
        let tkl = raw.len_tkl & 0x0F;
        let mut len = (raw.len_tkl >> 4) as usize;
        match raw.extended_len {
            ExtendedLengthByte::None => {}
            ExtendedLengthByte::OneByte(v) => len = v as usize + 13,
            ExtendedLengthByte::TwoByte(v) => len = v as usize + 269,
            ExtendedLengthByte::FourByte(v) => len = v as usize + 65805,
        }
        Header { len, tkl, code: raw.code.into() }
    }

    /// Returns the raw header, pass in the frame length which is only availalble when serializing
    pub fn to_raw(&self, total_len: usize) -> HeaderRaw {
        let extended_len = ExtendedLengthByte::from(total_len);
        let len: u8 = match extended_len {
            ExtendedLengthByte::None => total_len as u8,
            ExtendedLengthByte::OneByte(_) => 13,
            ExtendedLengthByte::TwoByte(_) => 14,
            ExtendedLengthByte::FourByte(_) => 15,
        };

        HeaderRaw {
            len_tkl: (len << 4) & 0xF0 | self.tkl & 0x0F,
            extended_len,
            code: self.code.into(),
        }
    }

    /// Sets the length.
    #[inline]
    pub fn set_len(&mut self, len: usize) {
        self.len = len;
    }

    /// Returns the length.
    #[inline]
    pub fn get_len(&self) -> usize {
        self.len
    }

    /// Returns the length.
    #[inline]
    pub fn get_extended_len(&self) -> usize {
        match self.len {
            0..=12 => 0,
            13..269 => 1,
            269..65805 => 2,
            _ => 4,
        }
    }

    /// Returns true if this is a signaling message.
    pub fn is_signaling(&self) -> bool {
        self.code.is_signaling()
    }

    /// Sets the token length.
    #[inline]
    pub fn set_token_length(&mut self, tkl: u8) {
        assert_eq!(0xF0 & tkl, 0);
        self.tkl = tkl;
    }

    /// Returns the token length.
    #[inline]
    pub fn get_token_length(&self) -> u8 {
        self.tkl
    }

    /// Sets the message code from a string.
    pub fn set_code(&mut self, code: &str) -> Result<(), MessageError> {
        let code_vec: Vec<&str> = code.split('.').collect();
        if code_vec.len() != 2 {
            return Err(MessageError::InvalidHeader);
        }
        let class_code = code_vec
            .first()
            .and_then(|s| s.parse::<u8>().ok())
            .ok_or(MessageError::InvalidHeader)?;
        let detail_code = code_vec
            .get(1)
            .and_then(|s| s.parse::<u8>().ok())
            .ok_or(MessageError::InvalidHeader)?;
        if 0xF8 & class_code != 0 || 0xE0 & detail_code != 0 {
            return Err(MessageError::InvalidHeader);
        }

        self.code = (class_code << 5 | detail_code).into();
        Ok(())
    }

    /// Returns the message code as a string.
    pub fn get_code(&self) -> String {
        self.code.to_string()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod test {
    use super::*;

    #[test]
    fn test_header_codes() {
        for code in 0..255 {
            let class: MessageClass = code.into();
            let code_str = class.to_string();

            let mut header = Header::new();
            header.set_code(&code_str).unwrap();

            // Reserved class could technically be many codes, so only check
            // valid items
            if !matches!(class, MessageClass::Reserved(_))
                && !matches!(class, MessageClass::Signal(SignalType::Unknown(_)))
            {
                assert_eq!(u8::from(class), code);
                assert_eq!(class, header.code);
                assert_eq!(code_str, header.get_code());
            }
        }
    }

    #[test]
    fn from_bytes_fail() {
        let b: &[u8] = &[1];
        assert_eq!(MessageError::InvalidPacketLength, HeaderRaw::try_from(b).unwrap_err());
    }

    #[test]
    fn is_error() {
        assert!(!ResponseType::Created.is_error());
        assert!(!ResponseType::Continue.is_error());
        assert!(ResponseType::BadRequest.is_error());
        assert!(ResponseType::TooManyRequests.is_error());
        assert!(ResponseType::HopLimitReached.is_error());
    }
}
