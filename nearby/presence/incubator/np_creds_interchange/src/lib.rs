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

use crypto_provider::CryptoProvider;
use thiserror::Error;

pub mod proto;

#[cfg(test)]
mod tests;

/// Error raised when attempting to parse some credential
/// proto message's crypto materials into an internal representation, but the
/// message does not correspond to a valid internal representation.
#[derive(Error, Debug)]
pub enum CryptoValidityError {
    /// The field with the given name does not have
    /// the given expected size in bytes.
    #[error("Field `{0}` must contain `{1}` bytes.")]
    InvalidByteFieldSize(&'static str, usize),
    /// We have no cryptographic information whatsoever.
    #[error("No cryptographic information specified.")]
    NoneFound,
}

/// Parsed representation of a valid `proto::V0DiscoveryCryptoMaterials`
/// proto message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V0DiscoveryCryptoMaterials {
    /// The HMAC of the identity token.
    pub expected_identity_token_hmac: [u8; 32],
}

impl V0DiscoveryCryptoMaterials {
    /// Given a key-seed, constructs a V0 discovery credential
    /// with these V0-specific crypto materials.
    fn into_discovery_credential(
        self,
        key_seed: [u8; 32],
    ) -> np_adv::credential::v0::V0DiscoveryCredential {
        np_adv::credential::v0::V0DiscoveryCredential::new(
            key_seed,
            self.expected_identity_token_hmac,
        )
    }
}

impl TryFrom<proto::V0DiscoveryCryptoMaterials> for V0DiscoveryCryptoMaterials {
    type Error = CryptoValidityError;
    fn try_from(proto: proto::V0DiscoveryCryptoMaterials) -> Result<Self, CryptoValidityError> {
        let expected_identity_token_hmac =
            proto.expected_identity_token_hmac.try_into().map_err(|_| {
                CryptoValidityError::InvalidByteFieldSize(
                    "V0DiscoveryCryptoMaterials#expected_identity_token_hmac",
                    32,
                )
            })?;
        Ok(Self { expected_identity_token_hmac })
    }
}

impl From<V0DiscoveryCryptoMaterials> for proto::V0DiscoveryCryptoMaterials {
    fn from(internal: V0DiscoveryCryptoMaterials) -> Self {
        let mut result = Self::new();
        result.expected_identity_token_hmac = internal.expected_identity_token_hmac.to_vec();
        result
    }
}

/// Parsed representation of a valid `proto::V1DiscoveryCryptoMaterials`
/// proto message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V1DiscoveryCryptoMaterials {
    /// The HMAC for MIC+short-salt sections.
    pub expected_mic_short_salt_identity_token_hmac: [u8; 32],
    /// The HMAC for MIC+extended-salt sections.
    pub expected_mic_extended_salt_identity_token_hmac: [u8; 32],
}

impl V1DiscoveryCryptoMaterials {
    /// Given a key-seed, constructs a V1 discovery credential
    /// with these V1-specific crypto materials.
    fn into_discovery_credential(
        self,
        key_seed: [u8; 32],
    ) -> np_adv::credential::v1::V1DiscoveryCredential {
        np_adv::credential::v1::V1DiscoveryCredential::new(
            key_seed,
            self.expected_mic_short_salt_identity_token_hmac,
            self.expected_mic_extended_salt_identity_token_hmac,
        )
    }
}

impl TryFrom<proto::V1DiscoveryCryptoMaterials> for V1DiscoveryCryptoMaterials {
    type Error = CryptoValidityError;

    /// Attempts to parse some V1 discovery crypto-materials from its proto representation.
    fn try_from(proto: proto::V1DiscoveryCryptoMaterials) -> Result<Self, Self::Error> {
        let expected_mic_short_salt_identity_token_hmac =
            proto.expected_mic_short_salt_identity_token_hmac.try_into().map_err(|_| {
                CryptoValidityError::InvalidByteFieldSize(
                    "V1DiscoveryCryptoMaterials#expected_mic_short_salt_identity_token_hmac",
                    32,
                )
            })?;
        let expected_mic_extended_salt_identity_token_hmac =
            proto.expected_mic_extended_salt_identity_token_hmac.try_into().map_err(|_| {
                CryptoValidityError::InvalidByteFieldSize(
                    "V1DiscoveryCryptoMaterials#expected_mic_extended_salt_identity_token_hmac",
                    32,
                )
            })?;

        Ok(Self {
            expected_mic_short_salt_identity_token_hmac,
            expected_mic_extended_salt_identity_token_hmac,
        })
    }
}

impl From<V1DiscoveryCryptoMaterials> for proto::V1DiscoveryCryptoMaterials {
    fn from(internal: V1DiscoveryCryptoMaterials) -> Self {
        let mut result = Self::new();
        result.expected_mic_short_salt_identity_token_hmac =
            internal.expected_mic_short_salt_identity_token_hmac.to_vec();
        result.expected_mic_extended_salt_identity_token_hmac =
            internal.expected_mic_extended_salt_identity_token_hmac.to_vec();
        result
    }
}

/// Parsed representation of a valid `proto::V0BroadcastCryptoMaterials`
/// proto message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V0BroadcastCryptoMaterials {
    /// The V0 identity token for the broadcaster.
    pub identity_token: [u8; 14],
}

impl V0BroadcastCryptoMaterials {
    /// Given a key-seed, constructs a V0 broadcast credential
    /// with these V0-specific crypto materials.
    fn into_broadcast_credential(
        self,
        key_seed: [u8; 32],
    ) -> np_adv::credential::v0::V0BroadcastCredential {
        np_adv::credential::v0::V0BroadcastCredential::new(key_seed, self.identity_token.into())
    }
}

impl TryFrom<proto::V0BroadcastCryptoMaterials> for V0BroadcastCryptoMaterials {
    type Error = CryptoValidityError;
    fn try_from(proto: proto::V0BroadcastCryptoMaterials) -> Result<Self, CryptoValidityError> {
        let identity_token = proto.identity_token.try_into().map_err(|_| {
            CryptoValidityError::InvalidByteFieldSize(
                "V0BroadcastCryptoMaterials#identity_token",
                14,
            )
        })?;
        Ok(Self { identity_token })
    }
}

impl From<V0BroadcastCryptoMaterials> for proto::V0BroadcastCryptoMaterials {
    fn from(internal: V0BroadcastCryptoMaterials) -> Self {
        let mut result = Self::new();
        result.identity_token = internal.identity_token.to_vec();
        result
    }
}

/// Parsed representation of a valid `proto::V1BroadcastCryptoMaterials`
/// proto message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct V1BroadcastCryptoMaterials {
    /// The V1 identity token for the broadcaster.
    pub identity_token: [u8; 16],
}

impl V1BroadcastCryptoMaterials {
    /// Given a key-seed, constructs a V1 broadcast credential
    /// with these V1-specific crypto materials.
    fn into_broadcast_credential(
        self,
        key_seed: [u8; 32],
    ) -> np_adv::credential::v1::V1BroadcastCredential {
        np_adv::credential::v1::V1BroadcastCredential::new(key_seed, self.identity_token.into())
    }
}

impl TryFrom<proto::V1BroadcastCryptoMaterials> for V1BroadcastCryptoMaterials {
    type Error = CryptoValidityError;
    fn try_from(proto: proto::V1BroadcastCryptoMaterials) -> Result<Self, CryptoValidityError> {
        let identity_token = proto.identity_token.try_into().map_err(|_| {
            CryptoValidityError::InvalidByteFieldSize(
                "V1BroadcastCryptoMaterials#identity_token",
                16,
            )
        })?;
        Ok(Self { identity_token })
    }
}

impl From<V1BroadcastCryptoMaterials> for proto::V1BroadcastCryptoMaterials {
    fn from(internal: V1BroadcastCryptoMaterials) -> Self {
        let mut result = Self::new();
        result.identity_token = internal.identity_token.to_vec();
        result
    }
}

/// A `proto::DiscoveryCredential` which has been parsed into
/// a valid internal representation with both V0 and V1 components
/// populated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BothDiscoveryCredential {
    /// The key-seed for both versions.
    pub key_seed: [u8; 32],
    /// V0-specific crypto materials.
    pub v0_crypto: V0DiscoveryCryptoMaterials,
    /// V1-specific crypto materials.
    pub v1_crypto: V1DiscoveryCryptoMaterials,
}

impl BothDiscoveryCredential {
    /// Yields just the V0 discovery-credential of this discovery cred.
    pub fn into_v0(self) -> np_adv::credential::v0::V0DiscoveryCredential {
        self.v0_crypto.into_discovery_credential(self.key_seed)
    }
    /// Yields just the V1 discovery-credential of this discovery cred.
    pub fn into_v1(self) -> np_adv::credential::v1::V1DiscoveryCredential {
        self.v1_crypto.into_discovery_credential(self.key_seed)
    }
}

impl proto::DiscoveryCredential {
    /// Constructs a `proto::DiscoveryCredential` corresponding
    /// to the internal representations of its constituent parts.
    pub(crate) fn from_internal_parts(
        key_seed: [u8; 32],
        maybe_v0_crypto: Option<V0DiscoveryCryptoMaterials>,
        maybe_v1_crypto: Option<V1DiscoveryCryptoMaterials>,
    ) -> Self {
        let mut result = Self::new();
        result.key_seed = key_seed.to_vec();
        let maybe_v0_crypto = maybe_v0_crypto.map(proto::V0DiscoveryCryptoMaterials::from);
        let maybe_v1_crypto = maybe_v1_crypto.map(proto::V1DiscoveryCryptoMaterials::from);
        result.v0_crypto_materials = ::protobuf::MessageField::from_option(maybe_v0_crypto);
        result.v1_crypto_materials = ::protobuf::MessageField::from_option(maybe_v1_crypto);
        result
    }
}

/// A `proto::DiscoveryCredential` which has been parsed into
/// some valid internal representation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiscoveryCredential {
    /// Only a V0 discovery credential.
    V0(np_adv::credential::v0::V0DiscoveryCredential),
    /// Only a V1 discovery credential.
    V1(np_adv::credential::v1::V1DiscoveryCredential),
    /// Both a V0 discovery credential and a V1 discovery credential.
    Both(BothDiscoveryCredential),
}

impl DiscoveryCredential {
    /// Attempts to convert this [`DiscoveryCredential`] into a bare v0
    /// credential for np_adv, returning `None` if this
    /// discovery credential actually has no v0 crypto-materials.
    pub fn into_v0(self) -> Option<np_adv::credential::v0::V0DiscoveryCredential> {
        match self {
            Self::V0(x) => Some(x),
            Self::V1(_) => None,
            Self::Both(x) => Some(x.into_v0()),
        }
    }
    /// Attempts to convert this [`DiscoveryCredential`] into a bare v1
    /// credential for np_adv, returning `None` if this
    /// discovery credential actually has no v1 crypto-materials.
    pub fn into_v1(self) -> Option<np_adv::credential::v1::V1DiscoveryCredential> {
        match self {
            Self::V0(_) => None,
            Self::V1(x) => Some(x),
            Self::Both(x) => Some(x.into_v1()),
        }
    }
}

/// Converts a `np_adv` V0 discovery credential to a key seed + V0 crypto-materials
fn v0_discovery_cred_to_parts(
    cred: np_adv::credential::v0::V0DiscoveryCredential,
) -> ([u8; 32], V0DiscoveryCryptoMaterials) {
    (
        cred.key_seed,
        V0DiscoveryCryptoMaterials {
            expected_identity_token_hmac: cred.expected_identity_token_hmac,
        },
    )
}

/// Converts a `np_adv` V1 discovery credential to a key seed + V1 crypto-materials
fn v1_discovery_cred_to_parts(
    cred: np_adv::credential::v1::V1DiscoveryCredential,
) -> ([u8; 32], V1DiscoveryCryptoMaterials) {
    (
        cred.key_seed,
        V1DiscoveryCryptoMaterials {
            expected_mic_short_salt_identity_token_hmac: cred
                .expected_mic_short_salt_identity_token_hmac,
            expected_mic_extended_salt_identity_token_hmac: cred
                .expected_mic_extended_salt_identity_token_hmac,
        },
    )
}

impl TryFrom<proto::DiscoveryCredential> for DiscoveryCredential {
    type Error = CryptoValidityError;

    fn try_from(proto_cred: proto::DiscoveryCredential) -> Result<Self, Self::Error> {
        let key_seed: [u8; 32] = proto_cred.key_seed.try_into().map_err(|_| {
            CryptoValidityError::InvalidByteFieldSize("DiscoveryCredential#key_seed", 32)
        })?;

        let maybe_v0_crypto = proto_cred
            .v0_crypto_materials
            .into_option()
            .map(V0DiscoveryCryptoMaterials::try_from)
            .transpose()?;

        let maybe_v1_crypto = proto_cred
            .v1_crypto_materials
            .into_option()
            .map(V1DiscoveryCryptoMaterials::try_from)
            .transpose()?;

        match (maybe_v0_crypto, maybe_v1_crypto) {
            (None, None) => Err(CryptoValidityError::NoneFound),
            (Some(v0_crypto), None) => Ok(Self::V0(v0_crypto.into_discovery_credential(key_seed))),
            (None, Some(v1_crypto)) => Ok(Self::V1(v1_crypto.into_discovery_credential(key_seed))),
            (Some(v0_crypto), Some(v1_crypto)) => {
                Ok(Self::Both(BothDiscoveryCredential { key_seed, v0_crypto, v1_crypto }))
            }
        }
    }
}

impl From<DiscoveryCredential> for proto::DiscoveryCredential {
    fn from(internal: DiscoveryCredential) -> Self {
        let (key_seed, maybe_v0_crypto, maybe_v1_crypto) = match internal {
            DiscoveryCredential::V0(v0_cred) => {
                let (key_seed, v0_crypto) = v0_discovery_cred_to_parts(v0_cred);
                (key_seed, Some(v0_crypto), None)
            }
            DiscoveryCredential::V1(v1_cred) => {
                let (key_seed, v1_crypto) = v1_discovery_cred_to_parts(v1_cred);
                (key_seed, None, Some(v1_crypto))
            }
            DiscoveryCredential::Both(both) => {
                (both.key_seed, Some(both.v0_crypto), Some(both.v1_crypto))
            }
        };
        proto::DiscoveryCredential::from_internal_parts(key_seed, maybe_v0_crypto, maybe_v1_crypto)
    }
}

/// A `proto::BroadcastCredential` which has been parsed into
/// a valid internal representation with both V0 and V1 components
/// populated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BothBroadcastCredential {
    /// The key-seed for both versions.
    pub key_seed: [u8; 32],
    /// V0-specific crypto materials.
    pub v0_crypto: V0BroadcastCryptoMaterials,
    /// V1-specific crypto materials.
    pub v1_crypto: V1BroadcastCryptoMaterials,
}

impl BothBroadcastCredential {
    /// Yields just the V0 broadcast-credential of this broadcast cred.
    pub fn into_v0(self) -> np_adv::credential::v0::V0BroadcastCredential {
        self.v0_crypto.into_broadcast_credential(self.key_seed)
    }
    /// Yields just the V1 broadcast-credential of this broadcast cred.
    pub fn into_v1(self) -> np_adv::credential::v1::V1BroadcastCredential {
        self.v1_crypto.into_broadcast_credential(self.key_seed)
    }
    /// Derives a (combined V0+V1) discovery-credential for this broadcast-credential.
    pub fn derive_discovery_credential<C: CryptoProvider>(&self) -> BothDiscoveryCredential {
        let v0_broadcast = self.v0_crypto.clone().into_broadcast_credential(self.key_seed);
        let v1_broadcast = self.v1_crypto.clone().into_broadcast_credential(self.key_seed);
        let v0_discovery = v0_broadcast.derive_discovery_credential::<C>();
        let v1_discovery = v1_broadcast.derive_discovery_credential::<C>();
        let (_, v0_discovery) = v0_discovery_cred_to_parts(v0_discovery);
        let (_, v1_discovery) = v1_discovery_cred_to_parts(v1_discovery);
        BothDiscoveryCredential {
            key_seed: self.key_seed,
            v0_crypto: v0_discovery,
            v1_crypto: v1_discovery,
        }
    }
}

impl proto::BroadcastCredential {
    /// Constructs a `proto::BroadcastCredential` corresponding
    /// to the internal representations of its constituent parts.
    pub(crate) fn from_internal_parts(
        key_seed: [u8; 32],
        maybe_v0_crypto: Option<V0BroadcastCryptoMaterials>,
        maybe_v1_crypto: Option<V1BroadcastCryptoMaterials>,
    ) -> Self {
        let mut result = Self::new();
        result.key_seed = key_seed.to_vec();
        let maybe_v0_crypto = maybe_v0_crypto.map(proto::V0BroadcastCryptoMaterials::from);
        let maybe_v1_crypto = maybe_v1_crypto.map(proto::V1BroadcastCryptoMaterials::from);
        result.v0_crypto_materials = ::protobuf::MessageField::from_option(maybe_v0_crypto);
        result.v1_crypto_materials = ::protobuf::MessageField::from_option(maybe_v1_crypto);
        result
    }
}

/// A `proto::BroadcastCredential` which has been parsed into
/// some valid internal representation.
#[derive(Clone)]
pub enum BroadcastCredential {
    /// Only a V0 broadcast credential.
    V0(np_adv::credential::v0::V0BroadcastCredential),
    /// Only a V1 broadcast credential.
    V1(np_adv::credential::v1::V1BroadcastCredential),
    /// Both a V0 broadcast credential and a V1 broadcast credential.
    Both(BothBroadcastCredential),
}

impl PartialEq for BroadcastCredential {
    fn eq(&self, other: &Self) -> bool {
        fn v1_broadcast_creds_eq(
            one: &np_adv::credential::v1::V1BroadcastCredential,
            two: &np_adv::credential::v1::V1BroadcastCredential,
        ) -> bool {
            one.key_seed == two.key_seed && one.identity_token == two.identity_token
        }

        match self {
            Self::V0(my_cred) => match other {
                Self::V0(other_cred) => my_cred == other_cred,
                _ => false,
            },
            Self::V1(my_cred) => match other {
                Self::V1(other_cred) => v1_broadcast_creds_eq(my_cred, other_cred),
                _ => false,
            },
            Self::Both(my_cred) => match other {
                Self::Both(other_cred) => my_cred == other_cred,
                _ => false,
            },
        }
    }
}

impl Eq for BroadcastCredential {}

impl std::fmt::Debug for BroadcastCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
        match self {
            Self::V0(v0_cred) => {
                f.debug_struct("BroadcastCredential::V0").field("0", &v0_cred).finish()
            }
            Self::V1(v1_cred) => f
                .debug_struct("BroadcastCredential::V1")
                .field("key_seed", &v1_cred.key_seed)
                .field("identity_token", &v1_cred.identity_token)
                .finish(),
            Self::Both(both_cred) => {
                f.debug_struct("BroadcastCredential::Both").field("0", &both_cred).finish()
            }
        }
    }
}

impl BroadcastCredential {
    /// Attempts to convert this [`BroadcastCredential`] into a bare v0
    /// credential for np_adv, returning `None` if this
    /// broadcast credential actually has no v0 crypto-materials.
    pub fn into_v0(self) -> Option<np_adv::credential::v0::V0BroadcastCredential> {
        match self {
            Self::V0(x) => Some(x),
            Self::V1(_) => None,
            Self::Both(x) => Some(x.into_v0()),
        }
    }
    /// Attempts to convert this [`BroadcastCredential`] into a bare v1
    /// credential for np_adv, returning `None` if this
    /// broadcast credential actually has no v1 crypto-materials.
    pub fn into_v1(self) -> Option<np_adv::credential::v1::V1BroadcastCredential> {
        match self {
            Self::V0(_) => None,
            Self::V1(x) => Some(x),
            Self::Both(x) => Some(x.into_v1()),
        }
    }
}

/// Converts a `np_adv` V0 broadcast credential to a key seed + V0 crypto-materials
fn v0_broadcast_cred_to_parts(
    cred: np_adv::credential::v0::V0BroadcastCredential,
) -> ([u8; 32], V0BroadcastCryptoMaterials) {
    (cred.key_seed, V0BroadcastCryptoMaterials { identity_token: cred.identity_token.bytes() })
}

/// Converts a `np_adv` V1 broadcast credential to a key seed + V1 crypto-materials
fn v1_broadcast_cred_to_parts(
    cred: np_adv::credential::v1::V1BroadcastCredential,
) -> ([u8; 32], V1BroadcastCryptoMaterials) {
    (cred.key_seed, V1BroadcastCryptoMaterials { identity_token: *cred.identity_token.bytes() })
}

impl TryFrom<proto::BroadcastCredential> for BroadcastCredential {
    type Error = CryptoValidityError;
    fn try_from(proto_cred: proto::BroadcastCredential) -> Result<Self, CryptoValidityError> {
        let key_seed: [u8; 32] = proto_cred.key_seed.try_into().map_err(|_| {
            CryptoValidityError::InvalidByteFieldSize("BroadcastCredential#key_seed", 32)
        })?;

        let maybe_v0_crypto = proto_cred
            .v0_crypto_materials
            .into_option()
            .map(V0BroadcastCryptoMaterials::try_from)
            .transpose()?;

        let maybe_v1_crypto = proto_cred
            .v1_crypto_materials
            .into_option()
            .map(V1BroadcastCryptoMaterials::try_from)
            .transpose()?;

        match (maybe_v0_crypto, maybe_v1_crypto) {
            (None, None) => Err(CryptoValidityError::NoneFound),
            (Some(v0_crypto), None) => Ok(Self::V0(v0_crypto.into_broadcast_credential(key_seed))),
            (None, Some(v1_crypto)) => Ok(Self::V1(v1_crypto.into_broadcast_credential(key_seed))),
            (Some(v0_crypto), Some(v1_crypto)) => {
                Ok(Self::Both(BothBroadcastCredential { key_seed, v0_crypto, v1_crypto }))
            }
        }
    }
}

impl From<BroadcastCredential> for proto::BroadcastCredential {
    fn from(internal: BroadcastCredential) -> Self {
        let (key_seed, maybe_v0_crypto, maybe_v1_crypto) = match internal {
            BroadcastCredential::V0(v0_cred) => {
                let (key_seed, v0_crypto) = v0_broadcast_cred_to_parts(v0_cred);
                (key_seed, Some(v0_crypto), None)
            }
            BroadcastCredential::V1(v1_cred) => {
                let (key_seed, v1_crypto) = v1_broadcast_cred_to_parts(v1_cred);
                (key_seed, None, Some(v1_crypto))
            }
            BroadcastCredential::Both(both) => {
                (both.key_seed, Some(both.v0_crypto), Some(both.v1_crypto))
            }
        };
        proto::BroadcastCredential::from_internal_parts(key_seed, maybe_v0_crypto, maybe_v1_crypto)
    }
}

/// Vendor-specific information fields. Just a type-alias because
/// the proper internal representation of this is identical to
/// the generated in-memory proto struct. Further parsing of
/// vendor-specific fields is not handled by this crate.
pub type VendorInformation = proto::VendorInformation;

/// Parsed representation of a valid proto message for the `proto::Credential`
/// "data" field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredentialVariant {
    /// A parsed, validated discovery credential.
    DiscoveryCred(DiscoveryCredential),
    /// A parsed, validated broadcast credential.
    BroadcastCred(BroadcastCredential),
}

impl CredentialVariant {
    /// Attempts to coerce this credential-variant to a discovery cred.
    pub fn try_into_discovery(self) -> Option<DiscoveryCredential> {
        match self {
            Self::DiscoveryCred(x) => Some(x),
            _ => None,
        }
    }
    /// Attempts to coerce this credential-variant to a broadcast cred.
    pub fn try_into_broadcast(self) -> Option<BroadcastCredential> {
        match self {
            Self::BroadcastCred(x) => Some(x),
            _ => None,
        }
    }
}

impl From<DiscoveryCredential> for CredentialVariant {
    fn from(cred: DiscoveryCredential) -> Self {
        Self::DiscoveryCred(cred)
    }
}

impl From<BroadcastCredential> for CredentialVariant {
    fn from(cred: BroadcastCredential) -> Self {
        Self::BroadcastCred(cred)
    }
}

/// Errors with the cryptographic information behind a credential,
/// possibly with the name of the credential, if it has one.
#[derive(Debug, Error)]
#[error("Error in credential {name:?}: {crypto_error:?}")]
pub struct CredentialValidityError {
    /// If non-empty, the name of the credential which is invalid.
    name: String,
    /// The underlying validity error with the credential's crypto materials.
    crypto_error: CryptoValidityError,
}

/// Parsed representation of a valid `proto::Credential` proto message.
#[derive(Clone, Debug, PartialEq)]
pub struct Credential {
    /// The underlying vendor-agnostic data for the credential.
    pub data: CredentialVariant,
    /// Any vendor-specific data stored with the credential.
    pub vendor_info: VendorInformation,
}

// asserts VendorInformation is Eq
impl Eq for Credential {}

impl TryFrom<proto::Credential> for Credential {
    type Error = CredentialValidityError;

    fn try_from(proto_cred: proto::Credential) -> Result<Self, Self::Error> {
        // If the vendor information field is absent, we interpret it as the
        // default value, which has empty strings for the name and description
        // and no additional vendor-specific fields.
        let vendor_info = proto_cred.vendor_info.into_option().unwrap_or_default();
        let data = match proto_cred.data {
            Some(proto::credential::Data::DiscoveryCred(proto_cred)) => {
                DiscoveryCredential::try_from(proto_cred).map(CredentialVariant::from)
            }
            Some(proto::credential::Data::BroadcastCred(proto_cred)) => {
                BroadcastCredential::try_from(proto_cred).map(CredentialVariant::from)
            }
            None => Err(CryptoValidityError::NoneFound),
        }
        .map_err(|crypto_error| CredentialValidityError {
            name: vendor_info.name.clone(),
            crypto_error,
        })?;
        Ok(Self { data, vendor_info })
    }
}

impl From<Credential> for proto::Credential {
    fn from(internal: Credential) -> Self {
        let mut result = proto::Credential::new();
        result.vendor_info = ::protobuf::MessageField::some(internal.vendor_info);
        let data = match internal.data {
            CredentialVariant::DiscoveryCred(x) => proto::credential::Data::DiscoveryCred(x.into()),
            CredentialVariant::BroadcastCred(x) => proto::credential::Data::BroadcastCred(x.into()),
        };
        result.data = Some(data);
        result
    }
}

/// A collection of `CredentialValidityError`s found
/// from an attempt to parse a `proto::Credentials`.
pub struct CredentialValidityErrors {
    /// The individual errors, together with the 0-based indices
    /// which they occur at in the list of credentials.
    errors: Vec<(usize, CredentialValidityError)>,
}

impl std::fmt::Debug for CredentialValidityErrors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
        <Self as std::fmt::Display>::fmt(self, f)
    }
}

impl std::fmt::Display for CredentialValidityErrors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
        for (index, error) in self.errors.iter() {
            write!(f, "Error in credential at index {index}: {error}")?;
        }
        Ok(())
    }
}

impl std::error::Error for CredentialValidityErrors {}

/// Parsed representation of a valid `proto::Credentials` proto message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credentials {
    /// The parsed credentials.
    pub cred_list: Vec<Credential>,
}

impl TryFrom<proto::Credentials> for Credentials {
    type Error = CredentialValidityErrors;

    fn try_from(proto: proto::Credentials) -> Result<Self, Self::Error> {
        let mut cred_list = Vec::new();
        let mut errors = Vec::new();
        for (cred_index, proto_cred) in proto.cred_list.into_iter().enumerate() {
            match Credential::try_from(proto_cred) {
                Ok(cred) => cred_list.push(cred),
                Err(cred_validity_error) => errors.push((cred_index, cred_validity_error)),
            };
        }
        if errors.is_empty() {
            Ok(Credentials { cred_list })
        } else {
            Err(CredentialValidityErrors { errors })
        }
    }
}

impl From<Credentials> for proto::Credentials {
    fn from(internal: Credentials) -> Self {
        proto::Credentials {
            cred_list: internal.cred_list.into_iter().map(proto::Credential::from).collect(),
            ..Default::default()
        }
    }
}

/// Errors which can originate from attempts to read
/// `Credentials` from a gzipped reader.
#[derive(Debug, Error)]
pub enum CredentialsInterchangeReaderError {
    /// The error originated from the underlying Gzip stream reader.
    #[error(transparent)]
    GzipReaderError(std::io::Error),
    /// The Gzip stream could be read, but its contents were not a valid
    /// JSON-encoded protobuf with the schema for `proto::Credentials`.
    #[error(transparent)]
    ProtobufJsonError(protobuf_json_mapping::ParseError),
    /// The Gzip stream could be read, and so could the included protobuf,
    /// but the resulting data did not represent a valid collection of credentials.
    #[error(transparent)]
    ParserErrors(CredentialValidityErrors),
}

#[derive(Debug, Error)]
pub enum CredentialsInterchangeWriterError {
    /// The error originated from the underlying Gzip stream writer.
    #[error(transparent)]
    GzipWriterError(std::io::Error),
    /// The error originated from attempting to JSON-encode the credentials.
    #[error(transparent)]
    ProtobufJsonError(protobuf_json_mapping::PrintError),
}

impl Credentials {
    /// Attempts to parse credentials from an in-memory JSON-encoded proto.
    pub fn try_parse_from_json_format<C: CryptoProvider>(
        json: &str,
    ) -> Result<Self, CredentialsInterchangeReaderError> {
        // JSON->Proto
        let proto = protobuf_json_mapping::parse_from_str::<proto::Credentials>(json)
            .map_err(CredentialsInterchangeReaderError::ProtobufJsonError)?;

        // Proto->internal
        Credentials::try_from(proto).map_err(CredentialsInterchangeReaderError::ParserErrors)
    }

    /// Attempts to output credentials to a JSON-encoded proto.
    pub fn try_write_as_json(&self) -> Result<String, protobuf_json_mapping::PrintError> {
        // Internal->Proto
        let proto = proto::Credentials::from(self.clone());

        // Proto->JSON
        protobuf_json_mapping::print_to_string(&proto)
    }

    /// Attempts to parse credentials from a gzipped, JSON-encoded proto.
    pub fn try_parse_from_interchange_format<R: std::io::BufRead, C: CryptoProvider>(
        reader: R,
    ) -> Result<Self, CredentialsInterchangeReaderError> {
        use std::io::Read;

        // Gzip->JSON
        let mut gz = flate2::bufread::GzDecoder::new(reader);
        let mut json = String::new();
        gz.read_to_string(&mut json).map_err(CredentialsInterchangeReaderError::GzipReaderError)?;
        let json = json;

        Credentials::try_parse_from_json_format::<C>(&json)
    }
    /// Attempts to write credentials as a gzipped, JSON-encoded proto.
    /// The specified `flate2` compression-level will be used.
    pub fn try_write_as_interchange_format<W: std::io::Write>(
        &self,
        writer: W,
        compression_level: flate2::Compression,
    ) -> Result<(), CredentialsInterchangeWriterError> {
        use std::io::Write;

        let json = self
            .try_write_as_json()
            .map_err(CredentialsInterchangeWriterError::ProtobufJsonError)?;

        // JSON->Gzip
        let mut gz = flate2::write::GzEncoder::new(writer, compression_level);
        gz.write_all(json.as_bytes())
            .map_err(CredentialsInterchangeWriterError::GzipWriterError)?;
        gz.try_finish().map_err(CredentialsInterchangeWriterError::GzipWriterError)?;
        Ok(())
    }
}
