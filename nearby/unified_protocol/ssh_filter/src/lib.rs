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

#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use twox_hash::xxhash3_64::Hasher as XxHash3_64;

const BYTES_PER_HASH_16: usize = core::mem::size_of::<u16>();
const BYTES_PER_HASH_32: usize = core::mem::size_of::<u32>();

/// Error type for the Small Salted Hash Filter (SSHF).
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshfError {
    /// Deserialization failed.
    #[error("Deserialization failed")]
    DeserializationFailed,
}

/// A wrapper representing a 16-bit Small Salted Hash Filter (SSHF16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sshf16FilterWrapper {
    pub hashes: Vec<u16>,
}

impl Sshf16FilterWrapper {
    /// Builds a new SSHF16 filter from public keys and a 16-bit salt.
    pub fn build_from_public_keys(
        public_keys: &[Vec<u8>],
        salt: &[u8; 2],
    ) -> Result<Self, SshfError> {
        let seed = u16::from_le_bytes(*salt) as u64;
        Self::build(public_keys, seed)
    }

    fn build(public_keys: &[Vec<u8>], seed: u64) -> Result<Self, SshfError> {
        let mut hashes = Vec::with_capacity(public_keys.len());
        for pub_key in public_keys {
            let full_hash = XxHash3_64::oneshot_with_seed(seed, pub_key);
            hashes.push(full_hash as u16);
        }
        Ok(Self { hashes })
    }

    /// Serializes the filter to little-endian bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.hashes.len() * BYTES_PER_HASH_16);
        for &h in &self.hashes {
            bytes.extend_from_slice(&h.to_le_bytes());
        }
        bytes
    }

    /// Deserializes the filter from little-endian bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SshfError> {
        if bytes.len() % BYTES_PER_HASH_16 != 0 {
            return Err(SshfError::DeserializationFailed);
        }
        let mut hashes = Vec::with_capacity(bytes.len() / BYTES_PER_HASH_16);
        for chunk in bytes.chunks_exact(BYTES_PER_HASH_16) {
            hashes.push(u16::from_le_bytes(
                chunk.try_into().map_err(|_| SshfError::DeserializationFailed)?,
            ));
        }
        Ok(Self { hashes })
    }

    /// Checks if the filter contains a public key, given a 16-bit salt.
    pub fn contains_key(&self, pub_key: &[u8], salt: &[u8; 2]) -> bool {
        let seed = u16::from_le_bytes(*salt) as u64;
        self.contains(pub_key, seed)
    }

    fn contains(&self, pub_key: &[u8], seed: u64) -> bool {
        let full_hash = XxHash3_64::oneshot_with_seed(seed, pub_key);
        let target = full_hash as u16;
        self.hashes.contains(&target)
    }
}

/// A wrapper representing a 32-bit Small Salted Hash Filter (SSHF32).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sshf32FilterWrapper {
    pub hashes: Vec<u32>,
}

impl Sshf32FilterWrapper {
    /// Builds a new SSHF32 filter from public keys and a 32-bit salt.
    pub fn build_from_public_keys(
        public_keys: &[Vec<u8>],
        salt: &[u8; 4],
    ) -> Result<Self, SshfError> {
        let seed = u32::from_le_bytes(*salt) as u64;
        Self::build(public_keys, seed)
    }

    fn build(public_keys: &[Vec<u8>], seed: u64) -> Result<Self, SshfError> {
        let mut hashes = Vec::with_capacity(public_keys.len());
        for pub_key in public_keys {
            let full_hash = XxHash3_64::oneshot_with_seed(seed, pub_key);
            hashes.push(full_hash as u32);
        }
        Ok(Self { hashes })
    }

    /// Serializes the filter to little-endian bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.hashes.len() * BYTES_PER_HASH_32);
        for &h in &self.hashes {
            bytes.extend_from_slice(&h.to_le_bytes());
        }
        bytes
    }

    /// Deserializes the filter from little-endian bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SshfError> {
        if bytes.len() % BYTES_PER_HASH_32 != 0 {
            return Err(SshfError::DeserializationFailed);
        }
        let mut hashes = Vec::with_capacity(bytes.len() / BYTES_PER_HASH_32);
        for chunk in bytes.chunks_exact(BYTES_PER_HASH_32) {
            hashes.push(u32::from_le_bytes(
                chunk.try_into().map_err(|_| SshfError::DeserializationFailed)?,
            ));
        }
        Ok(Self { hashes })
    }

    /// Checks if the filter contains a public key, given a 32-bit salt.
    pub fn contains_key(&self, pub_key: &[u8], salt: &[u8; 4]) -> bool {
        let seed = u32::from_le_bytes(*salt) as u64;
        self.contains(pub_key, seed)
    }

    fn contains(&self, pub_key: &[u8], seed: u64) -> bool {
        let full_hash = XxHash3_64::oneshot_with_seed(seed, pub_key);
        let target = full_hash as u32;
        self.hashes.contains(&target)
    }
}

/// Legacy alias for compatibility
pub type SshfFilterWrapper = Sshf32FilterWrapper;

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn test_sshf16_filter_basic() -> Result<(), SshfError> {
        let salt = [1, 2];
        let pk1 = vec![10, 20, 30];
        let pk2 = vec![40, 50, 60];
        let pks = vec![pk1.clone(), pk2.clone()];

        let filter = Sshf16FilterWrapper::build_from_public_keys(&pks, &salt)?;

        assert!(filter.contains_key(&pk1, &salt), "Filter should contain pk1");
        assert!(filter.contains_key(&pk2, &salt), "Filter should contain pk2");
        assert!(!filter.contains_key(&[70, 80, 90], &salt), "Filter should not contain unknown pk");

        Ok(())
    }

    #[test]
    fn test_sshf32_filter_basic() -> Result<(), SshfError> {
        let salt = [1, 2, 3, 4];
        let pk1 = vec![10, 20, 30];
        let pk2 = vec![40, 50, 60];
        let pks = vec![pk1.clone(), pk2.clone()];

        let filter = Sshf32FilterWrapper::build_from_public_keys(&pks, &salt)?;

        assert!(filter.contains_key(&pk1, &salt), "Filter should contain pk1");
        assert!(filter.contains_key(&pk2, &salt), "Filter should contain pk2");
        assert!(!filter.contains_key(&[70, 80, 90], &salt), "Filter should not contain unknown pk");

        Ok(())
    }

    #[test]
    fn test_sshf32_filter_serialization() -> Result<(), SshfError> {
        let salt = [5, 6, 7, 8];
        let pk1 = vec![11, 22, 33];
        let pks = vec![pk1.clone()];

        let filter = Sshf32FilterWrapper::build_from_public_keys(&pks, &salt)?;
        let bytes = filter.to_bytes();

        let deserialized = Sshf32FilterWrapper::from_bytes(&bytes)?;

        assert_eq!(deserialized.hashes, filter.hashes);
        assert!(deserialized.contains_key(&pk1, &salt), "Deserialized filter should contain pk1");

        Ok(())
    }
}
