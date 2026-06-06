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
use tinyvec::ArrayVec;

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

/// Writes a u128 integer as a MSB-first Variable Length Quantity (VLQ).
/// This matches the implementation in hash.rs but for u128.
pub(crate) fn write_vlq_msb_u128<S: sink::Sink<u8>>(mut n: u128, sink: &mut S) -> Option<usize> {
    if n == 0 {
        sink.try_push(0)?;
        return Some(1);
    }

    let mut temp = ArrayVec::<[u8; 20]>::new();
    while n > 0 {
        temp.push((n & 0x7F) as u8);
        n >>= 7;
    }

    let len = temp.len();
    for (i, &byte) in temp.iter().rev().enumerate() {
        let mut b = byte;
        if i < len - 1 {
            b |= 0x80;
        }
        sink.try_push(b)?;
    }
    Some(len)
}

/// Parses a MSB-first Variable Length Quantity (VLQ) into a u128.
pub(crate) fn parse_vlq_msb_u128(input: &[u8]) -> nom::IResult<&[u8], u128> {
    let mut value: u128 = 0;
    let mut remaining = input;

    loop {
        let (rem, byte) = nom::number::complete::u8(remaining)?;
        remaining = rem;

        if value > (u128::MAX >> 7) {
            return Err(nom::Err::Error(nom::error::Error::new(
                input,
                nom::error::ErrorKind::TooLarge,
            )));
        }
        value = (value << 7) | (byte & 0x7F) as u128;

        if (byte & 0x80) == 0 {
            return Ok((remaining, value));
        }
    }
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
    fn vlq_msb_u128_roundtrip() {
        let cases = vec![0, 1, 127, 128, 0x3FFF, 0x4000, u128::MAX];
        for case in cases {
            let mut buf = ArrayVec::<[u8; 20]>::new();
            if write_vlq_msb_u128(case, &mut buf).is_some() {
                let (rem, val) = parse_vlq_msb_u128(&buf).expect("should parse");
                assert_eq!(rem.len(), 0);
                assert_eq!(val, case);
            }
        }
    }

    #[test]
    fn vlq_msb_u128_overflow() {
        // u128::MAX is (1 << 128) - 1.
        // MSB-first VLQ for u128::MAX takes 19 bytes (18*7 + 2).
        // 20 bytes of 0xFF (except last) will definitely overflow.
        let mut buf = [0x81_u8; 20];
        buf[19] = 0x01;
        let res = parse_vlq_msb_u128(&buf);
        assert!(res.is_err());
    }
}
