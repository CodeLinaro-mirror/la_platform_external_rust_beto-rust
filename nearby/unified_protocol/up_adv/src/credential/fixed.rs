// Copyright 2023 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Cryptographic materials for v0 advertisement-format credentials.
use crate::credential::{protocol_version_seal, DiscoveryMetadataCryptoMaterial, ProtocolVersion};
use crypto_provider::{aead::Aead, aes, aes::ctr, CryptoProvider};
use ldt_np_adv::V0IdentityToken;
use np_hkdf::NpKeySeedHkdf;

/// Cryptographic information about a particular Fixed discovery credential
/// necessary to match and decrypt encrypted Fixed advertisements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixedDiscoveryCredential {
    /// The 32-byte key-seed used for generating other key material.
    pub key_seed: [u8; 32],

    /// The (LDT-variant) HMAC of the identity token.
    pub expected_identity_token_hmac: [u8; 32],
}

impl FixedDiscoveryCredential {
    /// Construct an [FixedDiscoveryCredential] from the provided identity data.
    pub fn new(key_seed: [u8; 32], expected_identity_token_hmac: [u8; 32]) -> Self {
        Self { key_seed, expected_identity_token_hmac }
    }
}

impl DiscoveryMetadataCryptoMaterial<Fixed> for FixedDiscoveryCredential {
    fn metadata_nonce<C: CryptoProvider>(&self) -> [u8; 12] {
        np_hkdf::NpKeySeedHkdf::<C>::new(&self.key_seed).v0_metadata_nonce()
    }
}

impl FixedDiscoveryCryptoMaterial for FixedDiscoveryCredential {
    fn ldt_adv_cipher<C: CryptoProvider>(&self) -> ldt_np_adv::AuthenticatedNpLdtDecryptCipher<C> {
        let hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&self.key_seed);
        ldt_np_adv::build_np_adv_decrypter(
            &hkdf.v0_ldt_key(),
            self.expected_identity_token_hmac,
            hkdf.v0_identity_token_hmac_key(),
        )
    }
}

/// Type-level identifier for the Fixed protocol version.
#[derive(Debug, Clone)]
pub enum Fixed {}

impl protocol_version_seal::ProtocolVersionSeal for Fixed {}

impl ProtocolVersion for Fixed {
    type DiscoveryCredential = FixedDiscoveryCredential;
    type IdentityToken = V0IdentityToken;

    fn metadata_nonce_from_key_seed<C: CryptoProvider>(
        hkdf: &NpKeySeedHkdf<C>,
    ) -> <C::Aes128Gcm as Aead>::Nonce {
        hkdf.v0_metadata_nonce()
    }

    // TODO should be IdP specific
    fn extract_metadata_key<C: CryptoProvider>(metadata_key: V0IdentityToken) -> aes::Aes128Key {
        np_hkdf::v0_metadata_expanded_key::<C>(&metadata_key.bytes()).into()
    }
}

/// Trait which exists purely to be able to restrict the protocol
/// version of certain type-bounds to Fixed.
pub trait FixedProtocolVersion: ProtocolVersion {}

impl FixedProtocolVersion for Fixed {}

/// Cryptographic material for an individual UP credential used to decrypt v0 advertisements.
/// Unlike [`FixedDiscoveryCredential`], derived information about cryptographic materials may
/// be stored in implementors of this trait.
// Space-time tradeoffs:
// - LDT keys (64b) take about 1.4us.
pub trait FixedDiscoveryCryptoMaterial: DiscoveryMetadataCryptoMaterial<Fixed> {
    /// Returns an LDT UP advertisement cipher built with the provided `Aes`
    fn ldt_adv_cipher<C: CryptoProvider>(&self) -> ldt_np_adv::AuthenticatedNpLdtDecryptCipher<C>;
}

/// [`FixedDiscoveryCryptoMaterial`] that minimizes CPU time when providing key material at
/// the expense of occupied memory.
pub struct PrecalculatedFixedDiscoveryCryptoMaterial {
    pub(crate) legacy_ldt_key: ldt::LdtKey<xts_aes::XtsAes128Key>,
    pub(crate) legacy_identity_token_hmac: [u8; 32],
    pub(crate) legacy_identity_token_hmac_key: [u8; 32],
    pub(crate) metadata_nonce: ctr::AesCtrNonce,
}

impl PrecalculatedFixedDiscoveryCryptoMaterial {
    /// Construct a new instance from the provided credential material.
    pub(crate) fn new<C: CryptoProvider>(discovery_credential: &FixedDiscoveryCredential) -> Self {
        let hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&discovery_credential.key_seed);
        Self {
            legacy_ldt_key: hkdf.v0_ldt_key(),
            legacy_identity_token_hmac: discovery_credential.expected_identity_token_hmac,
            legacy_identity_token_hmac_key: *hkdf.v0_identity_token_hmac_key().as_bytes(),
            metadata_nonce: hkdf.v0_metadata_nonce(),
        }
    }
}

impl DiscoveryMetadataCryptoMaterial<Fixed> for PrecalculatedFixedDiscoveryCryptoMaterial {
    fn metadata_nonce<C: CryptoProvider>(&self) -> [u8; 12] {
        self.metadata_nonce
    }
}

impl FixedDiscoveryCryptoMaterial for PrecalculatedFixedDiscoveryCryptoMaterial {
    fn ldt_adv_cipher<C: CryptoProvider>(&self) -> ldt_np_adv::AuthenticatedNpLdtDecryptCipher<C> {
        ldt_np_adv::build_np_adv_decrypter(
            &self.legacy_ldt_key,
            self.legacy_identity_token_hmac,
            self.legacy_identity_token_hmac_key.into(),
        )
    }
}

// Implementations for reference types -- we don't provide a blanket impl for references
// due to the potential to conflict with downstream crates' implementations.

impl DiscoveryMetadataCryptoMaterial<Fixed> for &FixedDiscoveryCredential {
    fn metadata_nonce<C: CryptoProvider>(&self) -> [u8; 12] {
        (*self).metadata_nonce::<C>()
    }
}

impl FixedDiscoveryCryptoMaterial for &FixedDiscoveryCredential {
    fn ldt_adv_cipher<C: CryptoProvider>(&self) -> ldt_np_adv::AuthenticatedNpLdtDecryptCipher<C> {
        (*self).ldt_adv_cipher::<C>()
    }
}

impl DiscoveryMetadataCryptoMaterial<Fixed> for &PrecalculatedFixedDiscoveryCryptoMaterial {
    fn metadata_nonce<C: CryptoProvider>(&self) -> [u8; 12] {
        (*self).metadata_nonce::<C>()
    }
}

impl FixedDiscoveryCryptoMaterial for &PrecalculatedFixedDiscoveryCryptoMaterial {
    fn ldt_adv_cipher<C: CryptoProvider>(&self) -> ldt_np_adv::AuthenticatedNpLdtDecryptCipher<C> {
        (*self).ldt_adv_cipher::<C>()
    }
}

/// Crypto material for creating Standard advertisements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixedBroadcastCredential {
    /// The 32-byte key-seed used for generating other key material.
    pub key_seed: [u8; 32],

    /// The 14-byte identity-token which identifies the sender.
    pub identity_token: V0IdentityToken,
}

impl FixedBroadcastCredential {
    /// Builds some simple broadcast crypto-materials out of
    /// the provided key-seed and version-specific metadata-key.
    pub fn new(key_seed: [u8; 32], identity_token: V0IdentityToken) -> Self {
        Self { key_seed, identity_token }
    }

    /// Key seed from which other keys are derived.
    pub(crate) fn key_seed(&self) -> [u8; 32] {
        self.key_seed
    }

    /// Identity token that will be incorporated into encrypted advertisements.
    pub(crate) fn identity_token(&self) -> V0IdentityToken {
        self.identity_token
    }

    /// Derive a discovery credential with the data necessary to discover advertisements produced
    /// by this broadcast credential.
    pub fn derive_discovery_credential<C: CryptoProvider>(&self) -> FixedDiscoveryCredential {
        let hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&self.key_seed);

        FixedDiscoveryCredential::new(
            self.key_seed,
            hkdf.v0_identity_token_hmac_key().calculate_hmac::<C>(&self.identity_token.bytes()),
        )
    }
}
