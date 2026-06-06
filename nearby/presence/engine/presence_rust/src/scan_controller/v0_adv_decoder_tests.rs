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

use crate::scan_controller::adv_decoder::AdvDecoder;
use crate::scan_controller::discovery_credential::DiscoveryCredential;
use crate::scan_controller::discovery_credential::DiscoveryCredentialV0;
use crypto_provider_default::CryptoProviderImpl;
use ldt_np_adv::*;
use np_adv::credential::matched::{MatchedCredential, MetadataMatchedCredential};
use np_adv::credential::v0::V0;
use rstest::*;
use serde::{Deserialize, Serialize};

pub(crate) const ALICE_NAME: &str = "Alice";
const ALICE_EMAIL: &str = "alice@gmail.com";

struct TestEnv {
    adv_decoder: AdvDecoder,
    plaintext_adv_v0: Vec<u8>,
    encrypted_adv_v0: Vec<u8>,
    // can decrypt the `encrypted_adv_v0` above.
    discovery_credential_v0: DiscoveryCredential,
}

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
struct IdentityMetadata {
    name: String,
    email: String,
}

impl IdentityMetadata {
    /// Serialize this identity metadata to a JSON byte-string.
    fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&self).expect("serialization should always succeed")
    }
    /// Attempt to deserialize identity metadata from a JSON byte-string.
    fn try_from_bytes(serialized: &[u8]) -> Option<Self> {
        serde_json::from_slice(serialized).ok()
    }
}

impl TestEnv {
    // Maintain the `advertisement` format for human-readable.
    #[rustfmt::skip]
    fn plaintext_adv_v0() -> Vec<u8> {
        Vec::from([
            0x00, // version header
            0x15, 0x03, // Length 1 Tx Power DE with value 3
        ])
    }

    #[rustfmt::skip]
    fn encrypted_adv_v0() -> Vec<u8> {
        Vec::from([
            0x04, // version header
            0x22, 0x22, // salt
            // ciphertext for metadata key & tx_power DE
            0xD8, 0x22, 0x12, 0xEF, 0x16, 0xDB, 0xF8, 0x72, 0xF2, 0xA3, 0xA7,
            0xC0, 0xFA, 0x52, 0x48, 0xEC
        ])
    }
    fn new() -> TestEnv {
        let key_seed = [0x11_u8; 32];
        let identity_token = V0IdentityToken::from([0x33; V0_IDENTITY_TOKEN_LEN]);
        let hkdf = np_hkdf::NpKeySeedHkdf::<CryptoProviderImpl>::new(&key_seed);
        let identity_token_hmac = hkdf
            .v0_identity_token_hmac_key()
            .calculate_hmac::<CryptoProviderImpl>(&identity_token.bytes());

        // Serialize and encrypt some identity metadata (sender-side)
        let sender_metadata =
            IdentityMetadata { name: ALICE_NAME.to_string(), email: ALICE_EMAIL.to_string() };
        let sender_metadata_bytes: Vec<u8> = sender_metadata.to_bytes();
        let metadata_matched_cred = MetadataMatchedCredential::<Vec<u8>>::encrypt_from_plaintext::<
            V0,
            CryptoProviderImpl,
        >(&hkdf, identity_token, &sender_metadata_bytes);

        let discovery_credential = DiscoveryCredential::V0(DiscoveryCredentialV0 {
            key_seed,
            expected_identity_token_hmac: identity_token_hmac,
            encrypted_metadata: metadata_matched_cred.fetch_encrypted_metadata().unwrap(),
        });

        Self {
            adv_decoder: AdvDecoder::default(),
            plaintext_adv_v0: Self::plaintext_adv_v0(),
            encrypted_adv_v0: Self::encrypted_adv_v0(),
            discovery_credential_v0: discovery_credential,
        }
    }
}

#[fixture]
fn test_env() -> TestEnv {
    TestEnv::new()
}
#[rstest]
fn decode_plaintext(test_env: TestEnv) {
    let adv_decoder = AdvDecoder::default();
    let result = adv_decoder.decode(&test_env.plaintext_adv_v0).unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].tx_power, Some(3));
}

#[rstest]
fn decode_encrypted(test_env: TestEnv) {
    let mut adv_decoder = AdvDecoder::default();
    adv_decoder.update_credentials([test_env.discovery_credential_v0]);
    let result = adv_decoder.decode(&test_env.encrypted_adv_v0).unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].tx_power, Some(3));
    let decrypted_metadata =
        IdentityMetadata::try_from_bytes(&result[0].decrypted_metadata).unwrap();
    assert_eq!(decrypted_metadata.name, ALICE_NAME);
    assert_eq!(decrypted_metadata.email, ALICE_EMAIL);
}
