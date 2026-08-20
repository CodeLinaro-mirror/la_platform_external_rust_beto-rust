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

//! Cryptographic materials for v1 advertisement-format credentials.

use crate::credential::{protocol_version_seal, DiscoveryMetadataCryptoMaterial, ProtocolVersion};
use crate::v0::{identity_hint::IdentityHint, IdentityToken};
use crypto_provider::{aead::Aead, aes, CryptoProvider};
use np_hkdf::{DerivedSectionKeys, NpKeySeedHkdf};

/// Cryptographic information about a particular Standard discovery credential
/// necessary to match and decrypt encrypted Standard sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveryCredential {
    /// The 32-byte key-seed used for generating other key material.
    pub key_seed: [u8; 32],

    /// The 1-byte identity hint used for quick identity matching.
    pub identity_hint: IdentityHint,

    /// The MIC-short-salt variant of the HMAC of the identity token.
    pub expected_mic_short_salt_identity_token_hmac: [u8; 32],

    /// The MIC-v0-salt variant of the HMAC of the identity token.
    pub expected_mic_extended_salt_identity_token_hmac: [u8; 32],
}

impl DiscoveryCredential {
    /// Construct a Standard discovery credential from the provided identity data.
    pub fn new(
        key_seed: [u8; 32],
        identity_hint: IdentityHint,
        expected_mic_short_salt_identity_token_hmac: [u8; 32],
        expected_mic_extended_salt_identity_token_hmac: [u8; 32],
    ) -> Self {
        Self {
            key_seed,
            identity_hint,
            expected_mic_short_salt_identity_token_hmac,
            expected_mic_extended_salt_identity_token_hmac,
        }
    }

    /// Constructs pre-calculated crypto material from this discovery credential.
    pub(crate) fn to_precalculated<C: CryptoProvider>(
        &self,
    ) -> PrecalculatedDiscoveryCryptoMaterial {
        PrecalculatedDiscoveryCryptoMaterial {
            mic_short_salt_identity_resolution_material: self
                .mic_short_salt_identity_resolution_material::<C>(),
            mic_extended_salt_identity_resolution_material: self
                .mic_extended_salt_identity_resolution_material::<C>(),
            mic_short_salt_verification_material: self.mic_short_salt_verification_material::<C>(),
            mic_extended_salt_verification_material: self
                .mic_extended_salt_verification_material::<C>(),
            metadata_nonce: self.metadata_nonce::<C>(),
            identity_hint: self.identity_hint,
        }
    }
}

impl DiscoveryMetadataCryptoMaterial<Standard> for DiscoveryCredential {
    fn metadata_nonce<C: CryptoProvider>(&self) -> [u8; 12] {
        np_hkdf::NpKeySeedHkdf::<C>::new(&self.key_seed).v1_metadata_nonce()
    }
}

impl DiscoveryCryptoMaterial for DiscoveryCredential {
    fn mic_short_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionIdentityResolutionMaterial {
        let hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&self.key_seed);
        MicShortSaltSectionIdentityResolutionMaterial::from_hkdf_and_expected_identity_token_hmac(
            &hkdf,
            self.expected_mic_short_salt_identity_token_hmac,
        )
    }

    fn mic_extended_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionIdentityResolutionMaterial {
        let hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&self.key_seed);
        MicExtendedSaltSectionIdentityResolutionMaterial::from_hkdf_and_expected_identity_token_hmac(
            &hkdf,
            self.expected_mic_extended_salt_identity_token_hmac,
        )
    }

    fn mic_short_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionVerificationMaterial {
        let hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&self.key_seed);
        let mic_hmac_key = *hkdf.v1_mic_short_salt_keys().mic_hmac_key().as_bytes();
        MicShortSaltSectionVerificationMaterial { mic_hmac_key }
    }

    fn mic_extended_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionVerificationMaterial {
        let hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&self.key_seed);
        let mic_hmac_key = *hkdf.v1_mic_extended_salt_keys().mic_hmac_key().as_bytes();
        MicExtendedSaltSectionVerificationMaterial { mic_hmac_key }
    }

    fn identity_hint(&self) -> IdentityHint {
        self.identity_hint
    }
}

/// Type-level identifier for the Standard protocol version.
#[derive(Debug, Clone)]
pub enum Standard {}

impl protocol_version_seal::ProtocolVersionSeal for Standard {}

impl ProtocolVersion for Standard {
    type DiscoveryCredential = DiscoveryCredential;
    type IdentityToken = IdentityToken;

    fn metadata_nonce_from_key_seed<C: CryptoProvider>(
        hkdf: &NpKeySeedHkdf<C>,
    ) -> <C::Aes128Gcm as Aead>::Nonce {
        hkdf.v1_metadata_nonce()
    }

    fn extract_metadata_key<C: CryptoProvider>(
        identity_token: Self::IdentityToken,
    ) -> aes::Aes128Key {
        identity_token.into_bytes().into()
    }
}

/// Trait which exists purely to be able to restrict the protocol
/// version of certain type-bounds to Standard.
pub trait StandardProtocolVersion: ProtocolVersion {}

impl StandardProtocolVersion for Standard {}

/// Cryptographic materials necessary for determining whether or not
/// a given Standard advertisement section matches an identity.
/// Per the construction of the Standard specification, this is also
/// the information necessary to decrypt the raw byte contents
/// of an encrypted Standard section.
#[derive(Clone)]
pub(crate) struct SectionIdentityResolutionMaterial {
    /// The AES key for decrypting section ciphertext
    pub(crate) aes_key: aes::Aes128Key,
    /// The identity token HMAC key for deriving and verifying the identity metadata
    /// key HMAC against the expected value.
    pub(crate) identity_token_hmac_key: [u8; 32],
    /// The expected identity token HMAC to check against for an identity match.
    pub(crate) expected_identity_token_hmac: [u8; 32],
}

/// Cryptographic materials necessary for determining whether or not
/// a given Standard MIC v0 salt advertisement section matches an identity.
#[derive(Clone)]
pub struct MicExtendedSaltSectionIdentityResolutionMaterial(SectionIdentityResolutionMaterial);

impl MicExtendedSaltSectionIdentityResolutionMaterial {
    /// Extracts the underlying section-identity resolution material carried around
    /// within this wrapper for resolution of MIC v0 salt sections.
    pub(crate) fn into_raw_resolution_material(self) -> SectionIdentityResolutionMaterial {
        self.0
    }
    /// Gets the underlying section-identity resolution material carried around
    /// within this wrapper for resolution of MIC v0 salt sections.
    #[cfg(any(test, feature = "devtools"))]
    pub(crate) fn as_raw_resolution_material(&self) -> &SectionIdentityResolutionMaterial {
        &self.0
    }

    /// Constructs identity-resolution material for an MIC v0 salt section whose
    /// discovery credential leverages the provided HKDF and has the given
    /// expected metadata-key HMAC.
    pub(crate) fn from_hkdf_and_expected_identity_token_hmac<C: CryptoProvider>(
        hkdf: &np_hkdf::NpKeySeedHkdf<C>,
        expected_identity_token_hmac: [u8; 32],
    ) -> Self {
        Self(SectionIdentityResolutionMaterial {
            aes_key: hkdf.v1_mic_extended_salt_keys().aes_key(),
            identity_token_hmac_key: *hkdf
                .v1_mic_extended_salt_keys()
                .identity_token_hmac_key()
                .as_bytes(),
            expected_identity_token_hmac,
        })
    }
}

/// Cryptographic materials necessary for determining whether
/// a given Standard MIC short salt advertisement section matches an identity.
#[derive(Clone)]
pub struct MicShortSaltSectionIdentityResolutionMaterial(SectionIdentityResolutionMaterial);

impl MicShortSaltSectionIdentityResolutionMaterial {
    /// Extracts the underlying section-identity resolution material carried around
    /// within this wrapper for resolution of MIC short salt sections.
    pub(crate) fn into_raw_resolution_material(self) -> SectionIdentityResolutionMaterial {
        self.0
    }
    /// Gets the underlying section-identity resolution material carried around
    /// within this wrapper for resolution of MIC short salt sections.
    #[cfg(any(test, feature = "devtools"))]
    pub(crate) fn as_raw_resolution_material(&self) -> &SectionIdentityResolutionMaterial {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn as_mut_raw_resolution_material(
        &mut self,
    ) -> &mut SectionIdentityResolutionMaterial {
        &mut self.0
    }

    /// Constructs identity-resolution material for a MIC short salt section whose
    /// discovery credential leverages the provided HKDF and has the given
    /// expected metadata-key HMAC.
    pub(crate) fn from_hkdf_and_expected_identity_token_hmac<C: CryptoProvider>(
        hkdf: &np_hkdf::NpKeySeedHkdf<C>,
        expected_identity_token_hmac: [u8; 32],
    ) -> Self {
        Self(SectionIdentityResolutionMaterial {
            aes_key: hkdf.v1_mic_short_salt_keys().aes_key(),
            identity_token_hmac_key: *hkdf
                .v1_mic_short_salt_keys()
                .identity_token_hmac_key()
                .as_bytes(),
            expected_identity_token_hmac,
        })
    }
}

/// Crypto materials for Standard MIC short salt sections which are not employed in identity resolution,
/// but may be necessary to fully decrypt a MIC short salt section.
#[derive(Clone)]
pub struct MicShortSaltSectionVerificationMaterial {
    /// The MIC HMAC key for verifying the integrity of MIC short salt sections.
    pub(crate) mic_hmac_key: [u8; 32],
}

impl MicSectionVerificationMaterial for MicShortSaltSectionVerificationMaterial {
    fn mic_hmac_key(&self) -> np_hkdf::NpHmacSha256Key {
        self.mic_hmac_key.into()
    }
}

/// Crypto materials for Standard MIC v0 salt sections which are not employed in identity
/// resolution, but may be necessary to fully decrypt a MIC v0 salt section.
#[derive(Clone)]
pub struct MicExtendedSaltSectionVerificationMaterial {
    /// The MIC HMAC key for verifying the integrity of MIC v0 salt sections.
    pub(crate) mic_hmac_key: [u8; 32],
}

impl MicSectionVerificationMaterial for MicExtendedSaltSectionVerificationMaterial {
    fn mic_hmac_key(&self) -> np_hkdf::NpHmacSha256Key {
        self.mic_hmac_key.into()
    }
}

pub(crate) trait MicSectionVerificationMaterial {
    /// Returns the HMAC key for calculating the MIC of the sections
    fn mic_hmac_key(&self) -> np_hkdf::NpHmacSha256Key;
}

// Space-time tradeoffs:
// - Calculating an HKDF from the key seed costs about 2us on a gLinux laptop, and occupies 80b.
// - Calculating an AES (16b) or HMAC (32b) key from the HKDF costs about 700ns.
// The right tradeoff may also vary by use case. For frequently used identities we should
// probably pre-calculate everything. For occasionally used ones, or ones that are loaded from
// disk, used once, and discarded, we might want to precalculate on a separate thread or the
// like.
// The AES key and metadata key HMAC key are the most frequently used ones, as the MIC HMAC key
// is only used on the matching identity, not all identities.

/// Cryptographic material for an individual UP credential used to decrypt and verify v1 sections.
pub trait DiscoveryCryptoMaterial: DiscoveryMetadataCryptoMaterial<Standard> {
    /// Constructs or copies the identity resolution material for MIC short salt sections
    fn mic_short_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionIdentityResolutionMaterial;

    /// Constructs or copies the identity resolution material for MIC v0 salt sections
    fn mic_extended_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionIdentityResolutionMaterial;

    /// Constructs or copies non-identity-resolution deserialization material for MIC short salt
    /// sections.
    fn mic_short_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionVerificationMaterial;

    /// Constructs or copies non-identity-resolution deserialization material for MIC v0 salt
    /// sections.
    fn mic_extended_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionVerificationMaterial;

    /// Returns the identity hint associated with this credential.
    fn identity_hint(&self) -> IdentityHint;
}

/// [`DiscoveryCryptoMaterial`] that minimizes CPU time when providing key material at
/// the expense of occupied memory
pub struct PrecalculatedDiscoveryCryptoMaterial {
    pub(crate) mic_short_salt_identity_resolution_material:
        MicShortSaltSectionIdentityResolutionMaterial,
    pub(crate) mic_extended_salt_identity_resolution_material:
        MicExtendedSaltSectionIdentityResolutionMaterial,
    pub(crate) mic_short_salt_verification_material: MicShortSaltSectionVerificationMaterial,
    pub(crate) mic_extended_salt_verification_material: MicExtendedSaltSectionVerificationMaterial,
    pub(crate) metadata_nonce: [u8; 12],
    pub(crate) identity_hint: IdentityHint,
}

impl DiscoveryMetadataCryptoMaterial<Standard> for PrecalculatedDiscoveryCryptoMaterial {
    fn metadata_nonce<C: CryptoProvider>(&self) -> [u8; 12] {
        self.metadata_nonce
    }
}

impl DiscoveryCryptoMaterial for PrecalculatedDiscoveryCryptoMaterial {
    fn mic_short_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionIdentityResolutionMaterial {
        self.mic_short_salt_identity_resolution_material.clone()
    }

    fn mic_extended_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionIdentityResolutionMaterial {
        self.mic_extended_salt_identity_resolution_material.clone()
    }

    fn mic_short_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionVerificationMaterial {
        self.mic_short_salt_verification_material.clone()
    }

    fn mic_extended_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionVerificationMaterial {
        self.mic_extended_salt_verification_material.clone()
    }

    fn identity_hint(&self) -> IdentityHint {
        self.identity_hint
    }
}

// Implementations for reference types -- we don't provide a blanket impl for references
// due to the potential to conflict with downstream crates' implementations.

impl DiscoveryMetadataCryptoMaterial<Standard> for &DiscoveryCredential {
    fn metadata_nonce<C: CryptoProvider>(&self) -> [u8; 12] {
        (*self).metadata_nonce::<C>()
    }
}

impl DiscoveryCryptoMaterial for &DiscoveryCredential {
    fn mic_short_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionIdentityResolutionMaterial {
        (*self).mic_short_salt_identity_resolution_material::<C>()
    }

    fn mic_extended_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionIdentityResolutionMaterial {
        (*self).mic_extended_salt_identity_resolution_material::<C>()
    }

    fn mic_short_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionVerificationMaterial {
        (*self).mic_short_salt_verification_material::<C>()
    }

    fn mic_extended_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionVerificationMaterial {
        (*self).mic_extended_salt_verification_material::<C>()
    }

    fn identity_hint(&self) -> IdentityHint {
        (*self).identity_hint()
    }
}

impl DiscoveryMetadataCryptoMaterial<Standard> for &PrecalculatedDiscoveryCryptoMaterial {
    fn metadata_nonce<C: CryptoProvider>(&self) -> [u8; 12] {
        (*self).metadata_nonce::<C>()
    }
}

impl DiscoveryCryptoMaterial for &PrecalculatedDiscoveryCryptoMaterial {
    fn mic_short_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionIdentityResolutionMaterial {
        (*self).mic_short_salt_identity_resolution_material::<C>()
    }

    fn mic_extended_salt_identity_resolution_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionIdentityResolutionMaterial {
        (*self).mic_extended_salt_identity_resolution_material::<C>()
    }

    fn mic_short_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicShortSaltSectionVerificationMaterial {
        (*self).mic_short_salt_verification_material::<C>()
    }

    fn mic_extended_salt_verification_material<C: CryptoProvider>(
        &self,
    ) -> MicExtendedSaltSectionVerificationMaterial {
        (*self).mic_extended_salt_verification_material::<C>()
    }

    fn identity_hint(&self) -> IdentityHint {
        (*self).identity_hint()
    }
}

/// Crypto material for creating Standard sections.
#[derive(Clone)]
pub struct BroadcastCredential {
    /// The 32-byte key-seed used for generating other key material.
    pub key_seed: [u8; 32],

    /// The 16-byte identity-token which identifies the sender.
    pub identity_token: IdentityToken,

    /// The 1-byte identity hint used for quick identity matching.
    pub identity_hint: IdentityHint,
}

impl BroadcastCredential {
    /// Builds some simple Standard encrypted broadcast crypto-materials out of
    /// the provided key-seed and identity token.
    pub fn new(
        key_seed: [u8; 32],
        identity_token: IdentityToken,
        identity_hint: IdentityHint,
    ) -> Self {
        Self { key_seed, identity_token, identity_hint }
    }

    /// Key seed from which other keys are derived.
    pub(crate) fn key_seed(&self) -> [u8; 32] {
        self.key_seed
    }

    /// Identity token that will be incorporated into encrypted advertisements.
    pub(crate) fn identity_token(&self) -> IdentityToken {
        self.identity_token
    }

    /// Derive a discovery credential with the data necessary to discover advertisements produced
    /// by this broadcast credential.
    pub fn derive_discovery_credential<C: CryptoProvider>(&self) -> DiscoveryCredential {
        let key_seed = self.key_seed();
        let hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&key_seed);

        DiscoveryCredential::new(
            key_seed,
            self.identity_hint,
            hkdf.v1_mic_short_salt_keys()
                .identity_token_hmac_key()
                .calculate_hmac::<C>(self.identity_token.as_slice()),
            hkdf.v1_mic_extended_salt_keys()
                .identity_token_hmac_key()
                .calculate_hmac::<C>(self.identity_token.as_slice()),
        )
    }
}
