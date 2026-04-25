// Copyright 2025 Google LLC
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

use crypto_provider::sha2::Sha256;
use crypto_provider::CryptoProvider;
use std::marker::PhantomData;

/// The maximum number of *bytes* for the device name.
const K_MAX_DEVICE_NAME_SIZE: usize = 7;

/// The character set used to generate the final endpoint ID.
const K_ENDPOINT_ID_CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890";

/// Endpoint ID has 4 bytes.
pub const K_ENDPOINT_ID_SIZE: usize = 4;

/// Represents an endpoint ID.
#[derive(Clone, Default, Debug, PartialEq, Hash, Eq)]
pub struct EndpointId {
    /// value of the endpoint ID.
    pub value: [u8; K_ENDPOINT_ID_SIZE],
}

/// Errors when generating an endpoint ID from a device name.
#[derive(Debug)]
pub enum ParseError {
    /// Device name is empty.
    EmptyDeviceName,
    /// dedup is larger than 0x7F.
    DedupOverflow,
    /// Out of bound when slicing an array.
    SliceOutOfBound,
}

impl<C: CryptoProvider> TryFrom<(Vec<u8>, &str, PhantomData<C>)> for EndpointId {
    type Error = ParseError;

    fn try_from(value: (Vec<u8>, &str, PhantomData<C>)) -> Result<Self, Self::Error> {
        if let Some(dedup) = value.0.first() {
            let id_str = generate_endpoint_id::<C>(*dedup, value.1)?;
            if let Some(id_value) = id_str.into_bytes().get(0..K_ENDPOINT_ID_SIZE) {
                let mut id = [0; K_ENDPOINT_ID_SIZE];
                id.copy_from_slice(id_value);
                Ok(Self { value: id })
            } else {
                Err(ParseError::SliceOutOfBound)
            }
        } else {
            Err(ParseError::SliceOutOfBound)
        }
    }
}

impl EndpointId {
    /// Returns `EndpointId` as u32 using big-endian byte order.
    ///
    pub fn as_u32(&self) -> u32 {
        u32::from_be_bytes(self.value)
    }

    /// Constructs `EndpointId` from u32 using big-endian byte order.
    pub fn from_u32(value: u32) -> Self {
        Self { value: value.to_be_bytes() }
    }
}

/// Generates a 4-character endpoint ID from a device name and a deduplication byte.
///
/// Returns `Err` if failing to generate the ID.
#[allow(clippy::indexing_slicing)]
fn generate_endpoint_id<C: CryptoProvider>(
    dedup: u8,
    device_name: &str,
) -> Result<String, ParseError> {
    // C++ check:
    // if (device_name.empty() || !IsValidUtf8String(device_name) || dedup > 0x7F)
    //
    // In Rust:
    // 1. `&str` is guaranteed to be valid UTF-8, so the `IsValidUtf8String`
    //    check is implicit and handled by the type system.
    // 2. `device_name.is_empty()` is the same.
    // 3. `dedup > 0x7F` is the same.
    if device_name.is_empty() {
        return Err(ParseError::EmptyDeviceName);
    }
    if dedup > 0x7F {
        return Err(ParseError::DedupOverflow);
    }

    // C++: std::string truncted_device_name =
    //         TrunctateDeviceName(device_name, kMaxDeviceNameSize);
    let truncated_name = truncate_device_name(device_name, K_MAX_DEVICE_NAME_SIZE);

    // C++:
    // truncted_device_name.append(1, dedup);
    // ByteArray hash_result(4);
    // hash_result.CopyAt(0, Crypto::Sha256(truncted_device_name));
    //
    // In Rust, we hash the truncated name bytes and the dedup byte sequentially.
    // This avoids allocating a new string just to append one byte.
    let full_hash = C::Sha256::sha256(&[truncated_name.as_bytes(), &[dedup]].concat());

    // Get the first 4 bytes of the hash result.
    if let Some(hash_result) = full_hash.get(..4) {
        // C++:
        // std::string endpoint_id;
        // for (const char c : hash_result) {
        //   endpoint_id.append(1, kEndpointIdChars[c % sizeof(kEndpointIdChars)]);
        // }
        //
        // We use an idiomatic iterator-based approach.
        let char_map_len = K_ENDPOINT_ID_CHARS.len();
        let endpoint_id: String = hash_result
            .iter()
            .map(|&byte| {
                // The modulo logic is identical.
                let index = byte as usize % char_map_len;
                // This assumes K_ENDPOINT_ID_CHARS contains only ASCII characters.
                // The index is guaranteed to be within the range after modulo.
                K_ENDPOINT_ID_CHARS[index] as char
            })
            .collect();

        // C++: return endpoint_id;
        Ok(endpoint_id)
    } else {
        Err(ParseError::SliceOutOfBound)
    }
}

/// Truncates a device name to a max byte length, respecting UTF-8 boundaries.
///
/// This is the Rust-idiomatic equivalent of the C++ `TrunctateDeviceName`.
/// The complex manual byte-by-byte UTF-8 parsing in C++ is replaced
/// by a simple call to `is_char_boundary`.
fn truncate_device_name(device_name: &str, max_length: usize) -> &str {
    // If the name is already short enough, return the whole slice.
    if device_name.len() <= max_length {
        return device_name;
    }

    // Find the last valid char boundary at or before max_length.
    let mut end_index = max_length;
    while !device_name.is_char_boundary(end_index) {
        end_index -= 1;
        // This loop is guaranteed to terminate, as 0 is always a char boundary.
    }

    // Return a slice of the original string.
    &device_name[..end_index]
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use crate::fused_discovery_engine::endpoint_id::{generate_endpoint_id, EndpointId};
    use crypto_provider_default::CryptoProviderImpl;
    use std::marker::PhantomData;

    #[test]
    fn test_generate_endpoint_id() {
        let id = generate_endpoint_id::<CryptoProviderImpl>(0x01, "device").unwrap();
        assert_eq!(id, "IWRE");
        let id = generate_endpoint_id::<CryptoProviderImpl>(0x02, "device").unwrap();
        assert_eq!(id, "HEL4");
    }

    #[test]
    fn test_endpoint_id_from() {
        let endpoint_id =
            EndpointId::try_from((vec![0x01], "device", PhantomData::<CryptoProviderImpl>))
                .unwrap();
        assert_eq!(endpoint_id.value, [73, 87, 82, 69]);
        let endpoint_id =
            EndpointId::try_from((vec![0x02], "device", PhantomData::<CryptoProviderImpl>))
                .unwrap();
        assert_eq!(endpoint_id.value, [72, 69, 76, 52]);
    }
}
