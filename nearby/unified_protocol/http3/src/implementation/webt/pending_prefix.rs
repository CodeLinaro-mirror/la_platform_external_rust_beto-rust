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

use super::varint::decode_varint;
use crate::Http3Error;
use quiche::Connection as QuicheConnection;

/// The result of parsing a pending prefix.
#[derive(Debug)]
pub enum ParseResult {
    /// The varint was successfully parsed.
    Complete { value: u64, fin: bool },
    /// More bytes are needed to complete the varint.
    Incomplete,
    /// The stream was closed cleanly without sending any bytes.
    EmptyEof,
    /// A protocol or parsing error occurred.
    Error(Http3Error),
}

pub struct PendingPrefix {
    buffer: Vec<u8>,
    pub created_at: std::time::Instant,
}

impl PendingPrefix {
    pub fn new() -> Self {
        Self { buffer: Vec::new(), created_at: std::time::Instant::now() }
    }

    /// Pure parsing core that processes incoming bytes.
    /// Does not perform any I/O and has no dependency on quiche connection.
    fn consume_bytes(&mut self, data: &[u8], fin: bool) -> ParseResult {
        if data.is_empty() && self.buffer.is_empty() && fin {
            return ParseResult::EmptyEof;
        }
        if self.buffer.len() + data.len() > 8 {
            return ParseResult::Error(Http3Error::InternalError(
                "Pending prefix buffer size limit exceeded".into(),
            ));
        }
        self.buffer.extend_from_slice(data);
        if let Some(&first) = self.buffer.first() {
            let length = 1 << (first >> 6);
            if self.buffer.len() >= length {
                if let Some(slice) = self.buffer.get(..length) {
                    match decode_varint(slice) {
                        Ok((val, _)) => {
                            let _ = self.buffer.drain(0..length);
                            return ParseResult::Complete { value: val, fin };
                        }
                        Err(e) => return ParseResult::Error(e),
                    }
                } else {
                    return ParseResult::Error(Http3Error::InternalError(
                        "Buffer underflow in pending prefix".into(),
                    ));
                }
            }
        }
        if fin {
            ParseResult::Error(Http3Error::InternalError("Truncated varint".into()))
        } else {
            ParseResult::Incomplete
        }
    }

    /// I/O wrapper that reads from the quiche connection and delegates to `consume_bytes`.
    pub fn try_read_varint(
        &mut self,
        quiche_conn: &mut QuicheConnection,
        stream_id: u64,
    ) -> Result<Option<(u64, bool)>, Http3Error> {
        loop {
            if self.buffer.is_empty() {
                let mut b = [0u8; 1];
                match quiche_conn.stream_recv(stream_id, &mut b) {
                    Ok((1, fin)) => match self.consume_bytes(&b, fin) {
                        ParseResult::Complete { value, fin } => return Ok(Some((value, fin))),
                        ParseResult::EmptyEof => return Ok(None),
                        ParseResult::Incomplete => {
                            if fin {
                                return Err(Http3Error::InternalError("Truncated varint".into()));
                            }
                        }
                        ParseResult::Error(e) => return Err(e),
                    },
                    Ok((0, fin)) => {
                        match self.consume_bytes(&[], fin) {
                            ParseResult::EmptyEof => return Ok(None),
                            ParseResult::Complete { value, fin } => return Ok(Some((value, fin))),
                            ParseResult::Incomplete => {
                                if fin {
                                    return Err(Http3Error::InternalError(
                                        "Truncated varint".into(),
                                    ));
                                }
                                return Ok(None); // prevent infinite loop
                            }
                            ParseResult::Error(e) => return Err(e),
                        }
                    }
                    Ok((_, _)) => {
                        return Err(Http3Error::InternalError(
                            "Unexpected stream read length from quiche".into(),
                        ))
                    }
                    Err(quiche::Error::Done) => return Ok(None),
                    Err(quiche::Error::StreamReset(_)) => {
                        return Err(Http3Error::IoError(std::io::Error::new(
                            std::io::ErrorKind::ConnectionReset,
                            "Stream reset by peer",
                        )));
                    }
                    Err(e) => return Err(Http3Error::InternalError(e.to_string())),
                }
            } else {
                let first = *self.buffer.first().ok_or_else(|| {
                    Http3Error::InternalError("Buffer empty in pending prefix".into())
                })?;
                let length = 1 << (first >> 6);
                if self.buffer.len() >= length {
                    match self.consume_bytes(&[], false) {
                        ParseResult::Complete { value, fin } => return Ok(Some((value, fin))),
                        ParseResult::EmptyEof => return Ok(None),
                        ParseResult::Incomplete => return Ok(None),
                        ParseResult::Error(e) => return Err(e),
                    }
                }
                let needed = length - self.buffer.len();
                let mut b = [0u8; 8];
                let slice = b
                    .get_mut(..needed)
                    .ok_or_else(|| Http3Error::InternalError("Invalid needed length".into()))?;
                match quiche_conn.stream_recv(stream_id, slice) {
                    Ok((read, fin)) => {
                        let data_slice = if read > 0 {
                            slice.get(..read).ok_or_else(|| {
                                Http3Error::InternalError("Invalid read size".into())
                            })?
                        } else {
                            &[]
                        };
                        match self.consume_bytes(data_slice, fin) {
                            ParseResult::Complete { value, fin } => return Ok(Some((value, fin))),
                            ParseResult::EmptyEof => return Ok(None),
                            ParseResult::Incomplete => {
                                if fin {
                                    return Err(Http3Error::InternalError(
                                        "Truncated varint".into(),
                                    ));
                                }
                                if read == 0 {
                                    return Ok(None);
                                } // prevent infinite loop
                            }
                            ParseResult::Error(e) => return Err(e),
                        }
                    }
                    Err(quiche::Error::Done) => return Ok(None),
                    Err(quiche::Error::StreamReset(_)) => {
                        return Err(Http3Error::IoError(std::io::Error::new(
                            std::io::ErrorKind::ConnectionReset,
                            "Stream reset by peer",
                        )));
                    }
                    Err(e) => return Err(Http3Error::InternalError(e.to_string())),
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_consume_bytes_happy_path_1_byte() {
        let mut prefix = PendingPrefix::new();
        // 1-byte varint (value 42: 0x2a)
        let res = prefix.consume_bytes(&[0x2a], false);
        assert!(matches!(res, ParseResult::Complete { value: 42, fin: false }));
    }

    #[test]
    fn test_consume_bytes_happy_path_2_bytes() {
        let mut prefix = PendingPrefix::new();
        // 2-byte varint (value 16383: 0x7f, 0xff)
        // Feed first byte
        let res1 = prefix.consume_bytes(&[0x7f], false);
        assert!(matches!(res1, ParseResult::Incomplete));

        // Feed second byte
        let res2 = prefix.consume_bytes(&[0xff], false);
        assert!(matches!(res2, ParseResult::Complete { value: 16383, fin: false }));
    }

    #[test]
    fn test_consume_bytes_truncated_2_bytes() {
        let mut prefix = PendingPrefix::new();
        // 2-byte varint (0x7f, 0xff). Feed first byte but stream ends (fin = true)
        let res = prefix.consume_bytes(&[0x7f], true);
        assert!(matches!(res, ParseResult::Error(_)));
        if let ParseResult::Error(Http3Error::InternalError(msg)) = res {
            assert!(msg.contains("Truncated varint"));
        } else {
            panic!("Expected Truncated varint error");
        }
    }

    #[test]
    fn test_consume_bytes_empty_eof() {
        let mut prefix = PendingPrefix::new();
        // Stream closed cleanly without sending any bytes
        let res = prefix.consume_bytes(&[], true);
        assert!(matches!(res, ParseResult::EmptyEof));
    }
}
