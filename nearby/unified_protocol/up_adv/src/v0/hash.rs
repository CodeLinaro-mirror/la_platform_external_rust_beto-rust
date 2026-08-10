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

//! Hashing functions for v0 advertisements.

use crate::helpers::write_vlq_u128;
use crypto_provider::{hkdf::Hkdf, CryptoProvider};
use sink::Sink;
use tinyvec::ArrayVec;

/// 3-byte Fixed Identity Hash
pub type FixedIdentityHash = [u8; 3];

// The Input Keying Material (IKM) consists of:
// 1. A discovery credential key seed (32 bytes).
// 2. A u128 service ID encoded as a Variable Length Quantity (VLQ) / LEB128.
// A u128 is 128 bits. Under VLQ base-128 encoding (7 bits of data per byte),
// a u128 can occupy at most ceil(128 / 7) = 19 bytes.
// We allocate 20 bytes here for the encoded service ID for safety and alignment
// with write_vlq_u128's internal array allocation.
const IKM_CAPACITY: usize = 32 + 20;

/// Derive a fixed identity hash from a discovery credential key seed and a service ID.
pub fn derive_fixed_identity_hash<C: CryptoProvider>(
    key_seed: &[u8; 32],
    service_id: u128,
    time_slot: u64,
) -> Option<FixedIdentityHash> {
    let mut ikm = ArrayVec::<[u8; IKM_CAPACITY]>::new();
    ikm.try_extend_from_slice(key_seed)?;
    let _ = write_vlq_u128(service_id, &mut ikm)?;

    let mut salt = ArrayVec::<[u8; 10]>::new();
    let _ = write_vlq_u128(time_slot as u128, &mut salt)?;

    let hkdf = C::HkdfSha256::new(Some(&salt), &ikm);
    let mut out = [0u8; 3];
    hkdf.expand(b"UP_DeriveFixedIdentityHash", &mut out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crypto_provider_default::CryptoProviderImpl;

    #[test]
    fn test_derive_fixed_identity_hash() {
        let key_seed = [1u8; 32];
        let service_id = 123456789;
        let time_slot = 12345;

        let hash =
            derive_fixed_identity_hash::<CryptoProviderImpl>(&key_seed, service_id, time_slot)
                .expect("Hash derivation failed in test");
        assert_eq!(hash.len(), 3);
        // We don't have a test vector, but we ensure it runs and returns 3 bytes.
    }

    #[test]
    fn test_derive_fixed_identity_hash_max_sid() {
        let key_seed = [1u8; 32];
        let service_id = u128::MAX;
        let time_slot = 12345;

        let hash =
            derive_fixed_identity_hash::<CryptoProviderImpl>(&key_seed, service_id, time_slot)
                .expect("Hash derivation failed in test");
        assert_eq!(hash.len(), 3);
    }
}
