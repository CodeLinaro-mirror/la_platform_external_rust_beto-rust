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

use np_adv::credential::matched::MetadataMatchedCredential;
use np_adv::credential::v0::{V0DiscoveryCredential, V0};
use np_adv::credential::v1::{V1DiscoveryCredential, V1};
use np_adv::credential::MatchableCredential;

/// [`DiscoveryCredential`] is shared from the broadcasting device through cloud and used to decrypt
/// and match advertisements from the broadcaster. The [`V0`] and [`V1`] credentials are used for
/// V0 and V1 advertisements respectively.
///
/// [`DiscoveryCredential`] also includes metadata, personal information (device name etc.) shared
/// from the broadcasting device. metadata is encrypted and can be decrypted by the metadata key,
/// which is sent from the broadcaster to the discoverer through advertisements and
/// retrieved after the advertisements are decrypted.
/// See [Spec](https://g3doc.corp.google.com/location/nearby/g3doc/internal/presence/spec/spec.md?cl=head#metadata).
///
/// [`DiscoveryCredential`] represents the credential struct from cloud, and will be converted to
/// [`MatchableCredentialV0`] or [`MatchableCredentialV1`] for more compact representations in
/// devices.
#[derive(Clone, Debug)]
pub enum DiscoveryCredential {
    V0(DiscoveryCredentialV0),
    V1(DiscoveryCredentialV1),
}

/// Discovery credential for V0 advertisements.
#[derive(Clone, Default, Debug)]
pub struct DiscoveryCredentialV0 {
    /// The 32-byte key-seed used for generating other key material to decrypt V0 advertisements.
    pub(crate) key_seed: [u8; 32],
    /// The expected HMAC to match the identity of an advertisement.
    pub(crate) expected_identity_token_hmac: [u8; 32],
    /// The metadata shared from the broadcaster.
    pub(crate) encrypted_metadata: Vec<u8>,
}

/// Discovery credential for V1 advertisements.
/// A V1 Advertisement may contain multiple sections. A [`DiscoveryCredentialV1`] is used to decrypt
/// and match each section.
#[derive(Clone, Debug)]
pub struct DiscoveryCredentialV1 {
    /// The 32-byte key-seed used for generating other key material to decrypt V1 sections.
    pub(crate) key_seed: [u8; 32],
    /// The MIC-short-salt variant of the HMAC of the identity token.
    pub(crate) expected_mic_short_salt_identity_token_hmac: [u8; 32],
    /// The MIC-extended-salt variant of the HMAC of the identity token.
    pub(crate) expected_mic_extended_salt_identity_token_hmac: [u8; 32],
    /// The metadata shared from the broadcaster.
    pub(crate) encrypted_metadata: Vec<u8>,
}

/// Represent a metadata encrypted into a byte array.
pub type EncryptedMetadata = MetadataMatchedCredential<Vec<u8>>;

/// Include a V0 discovery credential plus the metadata shared from a broadcaster.
pub(crate) type MatchableCredentialV0 = MatchableCredential<V0, EncryptedMetadata>;

impl From<DiscoveryCredentialV0> for MatchableCredentialV0 {
    fn from(val: DiscoveryCredentialV0) -> Self {
        let discovery_credential =
            V0DiscoveryCredential::new(val.key_seed, val.expected_identity_token_hmac);
        let match_data = MetadataMatchedCredential::new(val.encrypted_metadata);
        MatchableCredential { discovery_credential, match_data }
    }
}

/// Include a V1 discovery credential plus the metadata shared from a broadcaster.
pub(crate) type MatchableCredentialV1 = MatchableCredential<V1, EncryptedMetadata>;

impl From<DiscoveryCredentialV1> for MatchableCredentialV1 {
    fn from(val: DiscoveryCredentialV1) -> Self {
        let discovery_credential = V1DiscoveryCredential::new(
            val.key_seed,
            val.expected_mic_short_salt_identity_token_hmac,
            val.expected_mic_extended_salt_identity_token_hmac,
        );
        let match_data = MetadataMatchedCredential::new(val.encrypted_metadata);
        MatchableCredential { discovery_credential, match_data }
    }
}
