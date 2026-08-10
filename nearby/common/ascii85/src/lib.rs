// Copyright 2026 Google LLC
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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Hand-crafted implementation of Adobe-variant ASCII85 encoding and decoding.
//! This implementation matches the behavior of the `ascii85` crate (0.2.1).

/// Encodes binary data to an ASCII85 string with Adobe markers `<~` and `~>`.
pub fn encode(input: &[u8]) -> String {
    let mut output = String::with_capacity(input.len() * 5 / 4 + 4);
    output.push_str("<~");
    let mut chunks = input.chunks_exact(4);
    for chunk in chunks.by_ref() {
        // SAFETY: chunk is exactly 4 bytes from chunks_exact(4)
        #[allow(clippy::indexing_slicing)]
        let n = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        if n == 0 {
            output.push('z');
        } else {
            let mut val = n;
            let mut buf = [0u8; 5];
            for i in (0..5).rev() {
                // SAFETY: i is in 0..5
                #[allow(clippy::indexing_slicing)]
                {
                    buf[i] = (val % 85) as u8 + b'!';
                }
                val /= 85;
            }
            // SAFETY: buf is always valid ASCII
            #[allow(clippy::expect_used)]
            output.push_str(std::str::from_utf8(&buf).expect("Always valid ASCII"));
        }
    }

    let rem = chunks.remainder();
    if !rem.is_empty() {
        let mut n = 0u32;
        for (i, &b) in rem.iter().enumerate() {
            n |= (b as u32) << (8 * (3 - i));
        }
        let mut val = n;
        let mut buf = [0u8; 5];
        for i in (0..5).rev() {
            // SAFETY: i is in 0..5
            #[allow(clippy::indexing_slicing)]
            {
                buf[i] = (val % 85) as u8 + b'!';
            }
            val /= 85;
        }
        // SAFETY: rem.len() is 1, 2, or 3. rem.len() + 1 is <= 4, which is within buf (5)
        #[allow(clippy::indexing_slicing)]
        let slice = &buf[..rem.len() + 1];
        // SAFETY: slice is always valid ASCII
        #[allow(clippy::expect_used)]
        output.push_str(std::str::from_utf8(slice).expect("Always valid ASCII"));
    }

    output.push_str("~>");
    output
}

/// Decodes an ASCII85 string to binary data.
/// Handles Adobe markers `<~` and `~>` if present.
pub fn decode(input: &str) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    let mut input = input.trim();
    if input.starts_with("<~") && input.ends_with("~>") {
        // SAFETY: markers verified by starts_with/ends_with
        #[allow(clippy::indexing_slicing)]
        {
            input = &input[2..input.len() - 2];
        }
    }

    let mut it = input.bytes().filter(|&b| !b.is_ascii_whitespace()).peekable();
    while let Some(b) = it.next() {
        if b == b'z' {
            output.extend_from_slice(&[0u8; 4]);
            continue;
        }

        let mut buf = [0u32; 5];
        buf[0] = (b as u32).wrapping_sub(b'!' as u32);
        if buf[0] >= 85 {
            return Err(format!("Invalid character: {}", b as char));
        }

        let mut count = 1;
        while count < 5 {
            if let Some(&b2) = it.peek() {
                if b2 == b'z' {
                    return Err("'z' inside group".into());
                }
                if b2.is_ascii_whitespace() {
                    let _ = it.next();
                    continue;
                }
                // SAFETY: count is in 1..5
                #[allow(clippy::indexing_slicing)]
                {
                    buf[count] = (b2 as u32).wrapping_sub(b'!' as u32);
                    if buf[count] >= 85 {
                        return Err(format!("Invalid character: {}", b2 as char));
                    }
                }
                count += 1;
                let _ = it.next();
            } else {
                break;
            }
        }

        if count == 5 {
            let n = (buf[0] as u64) * 52_200_625 // 85^4
                + (buf[1] as u64) * 614_125    // 85^3
                + (buf[2] as u64) * 7_225      // 85^2
                + (buf[3] as u64) * 85
                + (buf[4] as u64);
            if n > u32::MAX as u64 {
                return Err("Overflow".into());
            }
            output.extend_from_slice(&(n as u32).to_be_bytes());
        } else if count > 1 {
            let mut val = 0u32;
            for (i, &b_val) in buf.iter().enumerate() {
                let v = if i < count { b_val } else { 84 };
                val = val.wrapping_mul(85).wrapping_add(v);
            }
            let bytes = val.to_be_bytes();
            // SAFETY: count is in 2..5, so count - 1 is in 1..4, which is within bytes (4)
            #[allow(clippy::indexing_slicing)]
            output.extend_from_slice(&bytes[..count - 1]);
        } else {
            return Err("Incomplete group".into());
        }
    }
    Ok(output)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn test_encode() {
        assert_eq!(encode(b"b"), "<~@K~>");
        assert_eq!(encode(b"ab"), "<~@:B~>");
        assert_eq!(encode(b"xyz"), "<~G^4T~>");
        assert_eq!(encode(b"true"), "<~FE2M8~>");
        assert_eq!(encode(&[0, 0, 0, 0]), "<~z~>");
        assert_eq!(encode(b"hello,world"), "<~BOu!rD_-*NEbo7~>");
        assert_eq!(encode(b"abcdefgh"), "<~@:E_WAS,Rg~>");
    }

    #[test]
    fn test_decode() {
        assert_eq!(decode("<~@K~>").expect("Valid"), b"b");
        assert_eq!(decode("<~@:B~>").expect("Valid"), b"ab");
        assert_eq!(decode("<~G^4T~>").expect("Valid"), b"xyz");
        assert_eq!(decode("<~FE2M8~>").expect("Valid"), b"true");
        assert_eq!(decode("<~z~>").expect("Valid"), &[0, 0, 0, 0]);
        assert_eq!(decode("<~BOu!rD_-*NEbo7~>").expect("Valid"), b"hello,world");
        assert_eq!(decode("<~@:E_WAS,Rg~>").expect("Valid"), b"abcdefgh");

        // Without markers
        assert_eq!(decode("@K").expect("Valid"), b"b");
        // Whitespace
        assert_eq!(decode(" @ K ").expect("Valid"), b"b");

        // Overflow test cases
        assert!(decode("<~uuuuu~>").is_err());
        assert!(decode("<~s8W-#~>").is_err());
    }

    #[test]
    fn test_round_trip() {
        let data = b"The quick brown fox jumps over the lazy dog";
        let encoded = encode(data);
        let decoded = decode(&encoded).expect("Valid");
        assert_eq!(data, decoded.as_slice());
    }
}
