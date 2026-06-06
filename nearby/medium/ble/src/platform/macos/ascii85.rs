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

use crate::api::AdvertiseError;
use log::warn;

pub(crate) fn decode(input: &str) -> Result<Vec<u8>, AdvertiseError> {
    ascii85::decode(input).map_err(|e| {
        warn!("ascii85 decode error: {e}");
        AdvertiseError::FailedToStart
    })
}

pub(crate) fn encode(input: &[u8]) -> String {
    let output = ascii85::encode(input);
    // The ascii85 encoding library adds "<~" (2 bytes) at the beginning and "~>" (2 bytes) at the end.
    // This code removes these 4 bytes to obtain the raw encoded data.
    output.trim_start_matches("<~").trim_end_matches("~>").to_string()
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_string_encode_decode() {
        // Test case 1
        let empty_input = "";
        let empty_encoded = encode(empty_input.as_bytes());
        assert_eq!(empty_encoded, "");
        assert_eq!(String::from_utf8(decode(&empty_encoded).unwrap()).unwrap(), "");

        // Test case 2
        let single_input = "b";
        let single_encoded = encode(single_input.as_bytes());
        assert_eq!(single_encoded, "@K");
        assert_eq!(String::from_utf8(decode(&single_encoded).unwrap()).unwrap(), "b");

        // Test case 3
        let two_input = "ab";
        let two_encoded = encode(two_input.as_bytes());
        assert_eq!(two_encoded, "@:B");
        assert_eq!(String::from_utf8(decode(&two_encoded).unwrap()).unwrap(), "ab");

        // Test case 4
        let three_input = "xyz";
        let three_encoded = encode(three_input.as_bytes());
        assert_eq!(three_encoded, "G^4T");
        assert_eq!(String::from_utf8(decode(&three_encoded).unwrap()).unwrap(), "xyz");

        // Test case 5
        let four_input = "true";
        let four_encoded = encode(four_input.as_bytes());
        assert_eq!(four_encoded, "FE2M8");
        assert_eq!(String::from_utf8(decode(&four_encoded).unwrap()).unwrap(), "true");

        // Test case 6
        let hello_input = "hello,world";
        let hello_encoded = encode(hello_input.as_bytes());
        assert_eq!(hello_encoded, "BOu!rD_-*NEbo7");
        assert_eq!(String::from_utf8(decode(&hello_encoded).unwrap()).unwrap(), "hello,world");

        // Test case 7
        let abc_input = "abcdefgh";
        let abc_encoded = encode(abc_input.as_bytes());
        assert_eq!(abc_encoded, "@:E_WAS,Rg");
        assert_eq!(String::from_utf8(decode(&abc_encoded).unwrap()).unwrap(), "abcdefgh");
    }
}
