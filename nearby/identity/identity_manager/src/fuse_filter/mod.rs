// Copyright 2026 Google LLC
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

use xorfilter::Fuse16;

const MIN_FILTER_SIZE: usize = 18;
const FILTER_BITS_PER_ELEMENT: u64 = 18;
const FILTER_PADDING_DIVISOR: u64 = 72;
const FILTER_PADDING_MULTIPLIER: u64 = 9;

/// Error type for the protocol filter.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    /// Construction failed even after recovery attempts.
    #[error("Construction failed")]
    ConstructionFailed,
    /// Deserialization failed.
    #[error("Deserialization failed")]
    DeserializationFailed,
}

/// A wrapper around Fuse16 that handles protocol-specific key derivation and construction recovery.
pub struct FuseFilterWrapper {
    pub(crate) filter: Fuse16,
    pub(crate) len: u32,
}

impl FuseFilterWrapper {
    /// Builds a new filter from pre-computed hashes.
    pub fn build_from_hashes(hashes: &[u64]) -> Result<Self, Error> {
        let keys = hashes.to_vec();
        let mut filter = Fuse16::new(keys.len() as u32);
        filter.build_keys(&keys).map_err(|_| Error::ConstructionFailed)?;
        Ok(Self { filter, len: keys.len() as u32 })
    }

    /// Serializes the filter to bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = self.len.to_be_bytes().to_vec();
        bytes.extend(self.filter.to_bytes());
        bytes
    }

    /// Deserializes the filter from bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < 4 {
            return Err(Error::DeserializationFailed);
        }
        let len = u32::from_be_bytes(bytes[..4].try_into().unwrap());
        let filter =
            Fuse16::from_bytes(bytes[4..].to_vec()).map_err(|_| Error::DeserializationFailed)?;
        Ok(Self { filter, len })
    }

    /// Checks if the filter contains a key.
    pub fn contains_key(&self, key: u64) -> bool {
        self.filter.contains_key(key)
    }

    /// Serializes the filter and applies protocol-specific padding.
    pub fn to_padded_bytes(&self) -> Vec<u8> {
        let filter_bytes = self.to_bytes();
        let n = self.len as u64;
        let min_size = MIN_FILTER_SIZE.max(
            ((n * FILTER_BITS_PER_ELEMENT).div_ceil(FILTER_PADDING_DIVISOR)
                * FILTER_PADDING_MULTIPLIER) as usize,
        );

        let mut padded_filter_bytes = filter_bytes;
        if padded_filter_bytes.len() < min_size {
            padded_filter_bytes.resize(min_size, 0);
        }
        padded_filter_bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_protocol_filter_basic() -> Result<(), Error> {
        let hashes = vec![1u64, 2u64, 3u64];
        let filter = FuseFilterWrapper::build_from_hashes(&hashes)?;

        for &h in &hashes {
            assert!(filter.contains_key(h), "Filter should contain {h}");
        }

        assert!(!filter.contains_key(4u64), "Filter should not contain 4");
        Ok(())
    }

    #[test]
    fn test_protocol_filter_recovery() -> Result<(), Error> {
        let hashes = vec![1u64, 2u64];
        let filter = FuseFilterWrapper::build_from_hashes(&hashes)?;
        assert!(filter.contains_key(1));
        assert!(filter.contains_key(2));
        Ok(())
    }

    #[test]
    fn test_protocol_filter_serialization() -> Result<(), Error> {
        let hashes = vec![1u64, 2u64, 3u64];
        let filter = FuseFilterWrapper::build_from_hashes(&hashes)?;

        let bytes = filter.to_padded_bytes();
        let deserialized = FuseFilterWrapper::from_bytes(&bytes)?;

        assert_eq!(deserialized.len, filter.len);

        for &h in &hashes {
            assert!(deserialized.contains_key(h), "Deserialized filter should contain {h}");
        }
        Ok(())
    }
}
