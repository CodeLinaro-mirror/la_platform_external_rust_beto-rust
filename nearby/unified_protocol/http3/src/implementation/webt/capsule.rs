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

#![allow(dead_code)]

use super::varint::decode_varint;
use crate::Http3Error;

#[derive(Debug, PartialEq, Eq)]
pub struct Capsule {
    pub capsule_type: u64,
    pub capsule_data: Vec<u8>,
}

const MAX_CAPSULE_SIZE: usize = 65536;

#[derive(Debug, Clone, Copy)]
pub enum CapsuleParserState {
    Type,
    Length(u64),
    Data(u64, usize, usize), // type, length, read_bytes
}

#[derive(Debug)]
struct BytePendingPrefix {
    buf: Vec<u8>,
}

impl BytePendingPrefix {
    fn new() -> Self {
        Self { buf: Vec::new() }
    }

    fn push(&mut self, data: &[u8]) -> Result<(), Http3Error> {
        if self.buf.len() + data.len() > 8 {
            return Err(Http3Error::InternalError(
                "BytePendingPrefix exceeding maximum QUIC varint length (8 bytes)".into(),
            ));
        }
        self.buf.extend_from_slice(data);
        Ok(())
    }

    fn consume_varint(&mut self) -> Option<u64> {
        if let Ok((val, len)) = decode_varint(&self.buf) {
            let _ = self.buf.drain(0..len);
            Some(val)
        } else {
            None
        }
    }
}

pub struct CapsuleParser {
    pub state: CapsuleParserState,
    pending: BytePendingPrefix,
    pub current_data: Vec<u8>,
}

impl CapsuleParser {
    pub fn new() -> Self {
        Self {
            state: CapsuleParserState::Type,
            pending: BytePendingPrefix::new(),
            current_data: Vec::new(),
        }
    }

    pub fn parse_next(&mut self, remaining: &mut &[u8]) -> Result<Option<Capsule>, Http3Error> {
        loop {
            match self.state {
                CapsuleParserState::Type => {
                    if self.pending.buf.is_empty() {
                        if remaining.is_empty() {
                            return Ok(None);
                        }
                        let first = *remaining.first().ok_or_else(|| {
                            Http3Error::InternalError("Unexpected empty remaining".into())
                        })?;
                        let len = 1 << (first >> 6);
                        if remaining.len() >= len {
                            let slice = remaining
                                .get(..len)
                                .ok_or_else(|| Http3Error::InternalError("Invalid slice".into()))?;
                            let (typ, _) = decode_varint(slice)?;
                            *remaining = remaining
                                .get(len..)
                                .ok_or_else(|| Http3Error::InternalError("Invalid slice".into()))?;
                            self.state = CapsuleParserState::Length(typ);
                        } else {
                            self.pending.push(remaining)?;
                            *remaining = &[];
                            return Ok(None);
                        }
                    } else {
                        let first = *self.pending.buf.first().ok_or_else(|| {
                            Http3Error::InternalError("Unexpected empty pending".into())
                        })?;
                        let target_len = 1 << (first >> 6);
                        let needed = target_len - self.pending.buf.len();
                        if remaining.is_empty() {
                            return Ok(None);
                        }
                        let to_take = std::cmp::min(needed, remaining.len());
                        let slice = remaining
                            .get(..to_take)
                            .ok_or_else(|| Http3Error::InternalError("Invalid slice".into()))?;
                        self.pending.push(slice)?;
                        *remaining = remaining
                            .get(to_take..)
                            .ok_or_else(|| Http3Error::InternalError("Invalid slice".into()))?;
                        if self.pending.buf.len() == target_len {
                            let (typ, _) = decode_varint(&self.pending.buf)?;
                            self.pending.buf.clear();
                            self.state = CapsuleParserState::Length(typ);
                        }
                    }
                }
                CapsuleParserState::Length(typ) => {
                    if self.pending.buf.is_empty() {
                        if remaining.is_empty() {
                            return Ok(None);
                        }
                        let first = *remaining.first().ok_or_else(|| {
                            Http3Error::InternalError("Unexpected empty remaining".into())
                        })?;
                        let len = 1 << (first >> 6);
                        if remaining.len() >= len {
                            let slice = remaining
                                .get(..len)
                                .ok_or_else(|| Http3Error::InternalError("Invalid slice".into()))?;
                            let (val_len_u64, _) = decode_varint(slice)?;
                            let val_len = usize::try_from(val_len_u64).map_err(|_| {
                                Http3Error::InternalError("Capsule length overflow".into())
                            })?;
                            *remaining = remaining
                                .get(len..)
                                .ok_or_else(|| Http3Error::InternalError("Invalid slice".into()))?;
                            if val_len > MAX_CAPSULE_SIZE {
                                return Err(Http3Error::InternalError(format!(
                                    "Capsule size {val_len} exceeds max {MAX_CAPSULE_SIZE}"
                                )));
                            }
                            if val_len == 0 {
                                self.state = CapsuleParserState::Type;
                                return Ok(Some(Capsule {
                                    capsule_type: typ,
                                    capsule_data: Vec::new(),
                                }));
                            }
                            self.state = CapsuleParserState::Data(typ, val_len, 0);
                        } else {
                            self.pending.push(remaining)?;
                            *remaining = &[];
                            return Ok(None);
                        }
                    } else {
                        let first = *self.pending.buf.first().ok_or_else(|| {
                            Http3Error::InternalError("Unexpected empty pending".into())
                        })?;
                        let target_len = 1 << (first >> 6);
                        let needed = target_len - self.pending.buf.len();
                        if remaining.is_empty() {
                            return Ok(None);
                        }
                        let to_take = std::cmp::min(needed, remaining.len());
                        let slice = remaining
                            .get(..to_take)
                            .ok_or_else(|| Http3Error::InternalError("Invalid slice".into()))?;
                        self.pending.push(slice)?;
                        *remaining = remaining
                            .get(to_take..)
                            .ok_or_else(|| Http3Error::InternalError("Invalid slice".into()))?;
                        if self.pending.buf.len() == target_len {
                            let (val_len_u64, _) = decode_varint(&self.pending.buf)?;
                            let val_len = usize::try_from(val_len_u64).map_err(|_| {
                                Http3Error::InternalError("Capsule length overflow".into())
                            })?;
                            self.pending.buf.clear();
                            if val_len > MAX_CAPSULE_SIZE {
                                return Err(Http3Error::InternalError(format!(
                                    "Capsule size {val_len} exceeds max {MAX_CAPSULE_SIZE}"
                                )));
                            }
                            if val_len == 0 {
                                self.state = CapsuleParserState::Type;
                                return Ok(Some(Capsule {
                                    capsule_type: typ,
                                    capsule_data: Vec::new(),
                                }));
                            }
                            self.state = CapsuleParserState::Data(typ, val_len, 0);
                        }
                    }
                }
                CapsuleParserState::Data(typ, len, read_bytes) => {
                    if remaining.is_empty() {
                        return Ok(None);
                    }
                    let needed = len - read_bytes;
                    let to_read = std::cmp::min(needed, remaining.len());
                    let slice = remaining
                        .get(..to_read)
                        .ok_or_else(|| Http3Error::InternalError("Invalid slice".into()))?;
                    self.current_data.extend_from_slice(slice);
                    *remaining = remaining
                        .get(to_read..)
                        .ok_or_else(|| Http3Error::InternalError("Invalid slice".into()))?;
                    let new_read_bytes = read_bytes + to_read;
                    if new_read_bytes == len {
                        self.state = CapsuleParserState::Type;
                        return Ok(Some(Capsule {
                            capsule_type: typ,
                            capsule_data: std::mem::take(&mut self.current_data),
                        }));
                    } else {
                        self.state = CapsuleParserState::Data(typ, len, new_read_bytes);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::varint::encode_varint;
    use super::*;

    #[test]
    fn test_capsule_parser() -> Result<(), String> {
        let mut parser = CapsuleParser::new();
        let mut buf = Vec::new();
        buf.extend_from_slice(&encode_varint(0x1234).unwrap());
        buf.extend_from_slice(&encode_varint(4).unwrap());
        let data = [0xde, 0xad, 0xbe, 0xef];

        let mut full = buf.clone();
        full.extend_from_slice(&data);

        let mut remaining = &full[..];
        let mut capsules = Vec::new();
        while let Some(cap) = parser.parse_next(&mut remaining).map_err(|e| format!("{e:?}"))? {
            capsules.push(cap);
        }

        assert_eq!(capsules.len(), 1);
        let first_cap = capsules.first().ok_or("Expected at least one capsule")?;
        assert_eq!(first_cap.capsule_type, 0x1234);
        assert_eq!(first_cap.capsule_data, data);
        Ok(())
    }

    #[test]
    fn test_capsule_size_limit() -> Result<(), String> {
        let mut parser = CapsuleParser::new();
        let mut buf = Vec::new();
        buf.extend_from_slice(&encode_varint(0x1234).unwrap()); // type
        buf.extend_from_slice(&encode_varint(65537).unwrap()); // length > 65536

        let mut remaining = &buf[..];
        let res = parser.parse_next(&mut remaining);
        match res {
            Err(Http3Error::InternalError(msg)) => {
                if msg.contains("exceeds max") {
                    Ok(())
                } else {
                    Err(format!("Expected message to contain 'exceeds max', got: {msg}"))
                }
            }
            _ => Err("Expected InternalError".into()),
        }
    }

    #[test]
    fn test_capsule_parser_deep_iteration() -> Result<(), String> {
        let mut parser = CapsuleParser::new();
        let mut stream = Vec::new();

        // Generate 10,000 capsules
        for i in 0..10000 {
            stream.extend_from_slice(&encode_varint(1).unwrap()); // type 1
            stream.extend_from_slice(&encode_varint(1).unwrap()); // length 1
            stream.push((i % 256) as u8); // data
        }

        // Parse them all at once
        let mut remaining = &stream[..];
        let mut capsules = Vec::new();
        while let Some(cap) = parser.parse_next(&mut remaining).map_err(|e| format!("{e:?}"))? {
            capsules.push(cap);
        }
        assert_eq!(capsules.len(), 10000);
        for (i, cap) in capsules.iter().enumerate() {
            assert_eq!(cap.capsule_type, 1);
            assert_eq!(cap.capsule_data, vec![(i % 256) as u8]);
        }

        // Parse them byte by byte to test fragmentation
        let mut parser2 = CapsuleParser::new();
        let mut parsed_capsules = Vec::new();
        for byte in stream {
            let mut slice = &[byte][..];
            while let Some(cap) = parser2.parse_next(&mut slice).map_err(|e| format!("{e:?}"))? {
                parsed_capsules.push(cap);
            }
        }
        assert_eq!(parsed_capsules.len(), 10000);
        Ok(())
    }

    #[test]
    fn test_capsule_parser_zero_length() -> Result<(), String> {
        let mut parser = CapsuleParser::new();
        let mut buf = Vec::new();
        buf.extend_from_slice(&encode_varint(0x1234).unwrap()); // type
        buf.extend_from_slice(&encode_varint(0).unwrap()); // length = 0
        let mut remaining = &buf[..];
        let cap = parser.parse_next(&mut remaining).map_err(|e| format!("{e:?}"))?;
        assert!(cap.is_some());
        let cap = cap.unwrap();
        assert_eq!(cap.capsule_type, 0x1234);
        assert_eq!(cap.capsule_data.len(), 0);
        assert!(remaining.is_empty());
        Ok(())
    }
}
