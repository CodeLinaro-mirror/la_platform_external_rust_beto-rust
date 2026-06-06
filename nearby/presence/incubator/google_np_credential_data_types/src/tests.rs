// Copyright 2024 Google LLC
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

use crate::*;
use crypto_provider_default::CryptoProviderImpl;

/// Common google-specific additional credential information used in
/// these tests. None of this has any real meaning -- they're just
/// set to arbitrary constants (e.g: encrypted_metadata isn't necessarily
/// the representation of the encryption of any metadata.)
fn get_sample_common_credential() -> CommonCredential {
    CommonCredential {
        secret_id: [1u8; 32],
        encrypted_metadata: vec![1u8, 2u8, 3u8],
        not_before: chrono::DateTime::<chrono::Utc>::from_timestamp(0, 0).unwrap(),
        not_after: chrono::DateTime::<chrono::Utc>::from_timestamp(10000, 0).unwrap(),
    }
}

fn get_sample_both_broadcast_credential() -> np_creds_interchange::BothBroadcastCredential {
    let v1_crypto = np_creds_interchange::V1BroadcastCryptoMaterials { identity_token: [5u8; 16] };
    np_creds_interchange::BothBroadcastCredential {
        key_seed: [3u8; 32],
        v0_crypto: np_creds_interchange::V0BroadcastCryptoMaterials { identity_token: [4u8; 14] },
        v1_crypto,
    }
}

fn get_sample_both_discovery_credential() -> np_creds_interchange::BothDiscoveryCredential {
    let broadcast_cred = get_sample_both_broadcast_credential();
    broadcast_cred.derive_discovery_credential::<CryptoProviderImpl>()
}

#[test]
fn broadcast_credential_roundtrip_through_interchange() {
    let google_specific = get_sample_common_credential();
    let vendor_agnostic = get_sample_both_broadcast_credential();
    let broadcast_credential = BroadcastCredential { vendor_agnostic, google_specific };
    let broadcast_credential = Credential::Broadcast(broadcast_credential);

    let interchange = np_creds_interchange::Credential::from(broadcast_credential);
    let roundtripped = Credential::try_from(interchange).unwrap();
    let roundtripped = roundtripped.try_into_broadcast_cred().unwrap();
    assert_eq!(get_sample_common_credential(), roundtripped.google_specific);
}

#[test]
fn discovery_credential_roundtrip_through_interchange() {
    let google_specific = get_sample_common_credential();
    let vendor_agnostic = get_sample_both_discovery_credential();
    let discovery_credential = DiscoveryCredential { vendor_agnostic, google_specific };
    let discovery_credential = Credential::Discovery(discovery_credential);

    let interchange = np_creds_interchange::Credential::from(discovery_credential);
    let roundtripped = Credential::try_from(interchange).unwrap();
    let roundtripped = roundtripped.try_into_discovery_cred().unwrap();
    assert_eq!(get_sample_common_credential(), roundtripped.google_specific);
}
