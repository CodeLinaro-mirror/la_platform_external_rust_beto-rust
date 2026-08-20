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

use crate::Http3Error;

/// Decodes a QUIC variable-length integer.
/// Returns the decoded value and the number of bytes read.
pub fn decode_varint(buf: &[u8]) -> Result<(u64, usize), Http3Error> {
    let first = buf
        .first()
        .copied()
        .ok_or_else(|| Http3Error::InternalError("Buffer too small for varint".into()))?;
    let length = 1 << (first >> 6);
    if buf.len() < length {
        return Err(Http3Error::InternalError("Buffer too small for varint".into()));
    }
    let mut val = (first & 0x3f) as u64;
    let slice = buf
        .get(1..length)
        .ok_or_else(|| Http3Error::InternalError("Buffer too small for varint".into()))?;
    for &b in slice {
        val = (val << 8) | (b as u64);
    }
    Ok((val, length))
}

/// Encodes a QUIC variable-length integer.
pub fn encode_varint(val: u64) -> Result<Vec<u8>, Http3Error> {
    if val >= (1 << 62) {
        return Err(Http3Error::InternalError("QUIC varint overflow: value must be < 2^62".into()));
    }
    let bytes = if val <= 0x3f {
        vec![val as u8]
    } else if val <= 0x3fff {
        vec![(0x40 | (val >> 8)) as u8, (val & 0xff) as u8]
    } else if val <= 0x3fffffff {
        vec![
            (0x80 | (val >> 24)) as u8,
            ((val >> 16) & 0xff) as u8,
            ((val >> 8) & 0xff) as u8,
            (val & 0xff) as u8,
        ]
    } else {
        vec![
            (0xc0 | (val >> 56)) as u8,
            ((val >> 48) & 0xff) as u8,
            ((val >> 40) & 0xff) as u8,
            ((val >> 32) & 0xff) as u8,
            ((val >> 24) & 0xff) as u8,
            ((val >> 16) & 0xff) as u8,
            ((val >> 8) & 0xff) as u8,
            (val & 0xff) as u8,
        ]
    };
    Ok(bytes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn test_varint() -> Result<(), Http3Error> {
        let val = 42;
        let buf = encode_varint(val)?;
        assert_eq!(buf.len(), 1);
        let parsed = decode_varint(&buf)?;
        assert_eq!(parsed, (42, 1));
        Ok(())
    }

    #[test]
    fn test_varint_overflow() -> Result<(), Http3Error> {
        // Fuzzing/Overflow test for varint
        let buf = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
        let parsed = decode_varint(&buf)?;
        assert_eq!(parsed, (0x3fffffffffffffff, 8));
        Ok(())
    }

    #[test]
    fn test_varint_overflow_error() {
        assert!(encode_varint(1 << 62).is_err());
    }

    #[test]
    fn test_varint_overflow_error_max() {
        assert!(encode_varint(u64::MAX).is_err());
    }
}
