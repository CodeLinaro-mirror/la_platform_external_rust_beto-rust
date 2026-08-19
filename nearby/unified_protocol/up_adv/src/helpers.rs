// Copyright 2022 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use nom::{bytes, combinator};

/// Nom parser for a `[u8; N]`.
pub(crate) fn parse_byte_array<const N: usize>(input: &[u8]) -> nom::IResult<&[u8], [u8; N]> {
    combinator::map_res(bytes::complete::take(N), |slice: &[u8]| slice.try_into())(input)
}

/// Writes an integer as a Variable Length Quantity (VLQ).
/// Returns the number of bytes written.
pub(crate) fn write_vlq<S: sink::Sink<u8>>(mut n: usize, sink: &mut S) -> Option<usize> {
    let mut written = 0;
    loop {
        let mut byte = (n & 0x7F) as u8;
        n >>= 7;
        if n != 0 {
            byte |= 0x80;
        }

        sink.try_push(byte)?;
        written += 1;

        if n == 0 {
            break;
        }
    }
    Some(written)
}

/// Parses a Variable Length Quantity (VLQ) into a usize.
pub(crate) fn parse_vlq(input: &[u8]) -> nom::IResult<&[u8], usize> {
    let mut value: usize = 0;
    let mut shift = 0;
    let mut remaining = input;

    loop {
        let (rem, byte) = nom::number::complete::u8(remaining)?;
        remaining = rem;

        let part = (byte & 0x7F) as usize;
        value |= part << shift;

        if (byte & 0x80) == 0 {
            return Ok((remaining, value));
        }

        shift += 7;
        // Overflow protection: usize on 32-bit is 32 bits, on 64-bit is 64 bits.
        // 7 bits * 10 = 70 bits, so roughly 5 bytes max for u32, 10 bytes for u64.
        if shift >= usize::BITS as usize {
            return Err(nom::Err::Error(nom::error::Error::new(
                input,
                nom::error::ErrorKind::TooLarge,
            )));
        }
    }
}

/// Writes a u128 integer as a Variable Length Quantity (VLQ) / LEB128.
/// Returns the number of bytes written.
pub(crate) fn write_vlq_u128<S: sink::Sink<u8>>(mut n: u128, sink: &mut S) -> Option<usize> {
    let mut written = 0;
    loop {
        let mut byte = (n & 0x7F) as u8;
        n >>= 7;
        if n != 0 {
            byte |= 0x80;
        }

        sink.try_push(byte)?;
        written += 1;

        if n == 0 {
            break;
        }
    }
    Some(written)
}

/// Parses a Variable Length Quantity (VLQ) / LEB128 into a u128.
pub(crate) fn parse_vlq_u128(input: &[u8]) -> nom::IResult<&[u8], u128> {
    let mut value: u128 = 0;
    let mut shift = 0;
    let mut remaining = input;

    loop {
        let (rem, byte) = nom::number::complete::u8(remaining)?;
        remaining = rem;

        if shift >= 128 {
            return Err(nom::Err::Error(nom::error::Error::new(
                input,
                nom::error::ErrorKind::TooLarge,
            )));
        }

        let part = (byte & 0x7F) as u128;

        if shift > 0 && (part >> (128 - shift)) != 0 {
            return Err(nom::Err::Error(nom::error::Error::new(
                input,
                nom::error::ErrorKind::TooLarge,
            )));
        }

        value |= part << shift;

        if (byte & 0x80) == 0 {
            return Ok((remaining, value));
        }

        shift += 7;
    }
}

/// Truncates a UTF-8 device name to a maximum length in bytes without splitting multi-byte UTF-8 characters.
pub fn truncate_device_name(device_name: &str, max_length: usize) -> (&str, bool) {
    if device_name.len() <= max_length {
        return (device_name, false);
    }

    let mut end_index = max_length;
    while !device_name.is_char_boundary(end_index) {
        end_index -= 1;
    }
    (&device_name[..end_index], true)
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use super::*;
    extern crate alloc;
    use alloc::vec;
    use tinyvec::ArrayVec;

    #[test]
    fn parse_empty_array() {
        assert_eq!(([1_u8, 2, 3].as_slice(), []), parse_byte_array::<0>(&[1, 2, 3]).unwrap())
    }

    #[test]
    fn parse_nonempty_array() {
        assert_eq!(
            ([4_u8, 5, 6].as_slice(), [1, 2, 3]),
            parse_byte_array::<3>(&[1, 2, 3, 4, 5, 6]).unwrap()
        )
    }

    #[test]
    fn vlq_roundtrip() {
        let cases = vec![0, 1, 127, 128, 16383, 16384, usize::MAX];
        for case in cases {
            // Verify VLQ encoding/decoding roundtrip for various values.
            // Implementation uses Little-Endian group order (similar to Protobuf Varint).
            let mut buf = ArrayVec::<[u8; 16]>::new();
            if write_vlq(case, &mut buf).is_some() {
                let (rem, val) = parse_vlq(&buf).expect("should parse");
                assert_eq!(rem.len(), 0);
                assert_eq!(val, case);
            }
        }
    }

    #[test]
    fn vlq_u128_roundtrip() {
        let cases = vec![0, 1, 127, 128, 0x3FFF, 0x4000, u128::MAX];
        for case in cases {
            let mut buf = ArrayVec::<[u8; 20]>::new();
            if write_vlq_u128(case, &mut buf).is_some() {
                let (rem, val) = parse_vlq_u128(&buf).expect("should parse");
                assert_eq!(rem.len(), 0);
                assert_eq!(val, case);
            }
        }
    }

    #[test]
    fn vlq_u128_overflow() {
        let mut buf = [0x81_u8; 20];
        buf[19] = 0x01;
        let res = parse_vlq_u128(&buf);
        assert!(res.is_err());
    }
}
