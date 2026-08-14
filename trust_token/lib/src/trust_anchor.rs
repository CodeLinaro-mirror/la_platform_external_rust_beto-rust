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

use crate::common::get_current_system_time;
use crate::{common, KeyIdentifier, PublicKey};
use crate::{Seconds, SignatureError};
use alloc::string::String;
use alloc::vec::Vec;
use coset::{cbor, cwt, CborSerializable, CoseError, CoseSign1};
use crypto_provider::CryptoProvider;
use thiserror::Error;

pub(crate) const INTERMEDIATE_PUBLIC_KEY_CLAIM_ID: i64 = -11255477;
pub(crate) const INTERMEDIATE_USAGE_CLAIM_ID: i64 = -11255479;

/// A set of verified intermediate certificates which can be used to verify
/// the signature of a TrustToken.
#[derive(Debug, Clone, Default)]
pub struct TrustAnchor {
    roots: Vec<TrustRoot>,
}

/// A root key.
#[derive(Debug, Clone)]
pub struct TrustRoot {
    /// Key identifier for this root.
    subject: KeyIdentifier,
    /// Verifying key extracted from the public_key
    verifying_key: PublicKey,
}

/// Represents a verified intermediate certificate containing its claims.
#[derive(Debug, Clone)]
pub struct IntermediateCertificate {
    #[allow(unused)]
    /// Standard Issuer claim (iss, 1). Key identifier of the issuing root.
    issuer: String,
    /// Standard Subject claim (sub, 2). Key identifier for this intermediate.
    subject: KeyIdentifier,
    /// Standard Expiration time claim (exp, 4).
    expiration_time: Seconds,
    /// Standard Issued at claim (iat, 6).
    issued_at: Seconds,
    /// Custom Usage claim (-11255479). Indicates key usage (Signing or Encryption).
    usage: IntermediateUsage,
    /// Verifying key extracted from the public_key
    verifying_key: PublicKey,
}

/// The claims defined within a TrustToken.
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum IntermediateClaim {
    /// Identifies the principal that issued the token.
    Issuer,
    /// The subject principle. The value is a key identifier which also appears in the `iss` field of every token this authority issues.
    Subject,
    /// The expiration, as a NumericDate value.
    ExpirationTime,
    /// The time of issuance, as a NumericDate value.
    IssuedAt,
    /// The associated authority public key, encoded as a COSE_Key. This key can either be a signing key or an encryption key, as indicated by the usage field.
    PublicKey,
    /// Indicates what the key is to be used for. See [IntermediateUsage].
    Usage,
}

/// Indicates the intended usage of the intermediate certificate's public key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)] // Use u64 to match CBOR integer representation
pub enum IntermediateUsage {
    /// Key is for verifying token signatures (value 1).
    Signing = 1,
    /// Key is for encrypting client parameters (value 2).
    Encryption = 2,
}

/// Error types for TrustAnchor operations
#[derive(Debug, Error)]
pub enum IntermediateCertificateError {
    /// The CoseSign1 payload is missing.
    #[error("The CoseSign1 payload is missing.")]
    MissingPayload,
    /// Failed to serialize the payload as a CWT claims set.
    #[error("Failed to serialize the payload as a CWT claims set: {0}")]
    CborSerialization(CoseError),
    /// Failed to deserialize the payload as a CWT claims set.
    #[error("Failed to deserialize the payload as a CWT claims set: {0}")]
    CborDeserialization(CoseError),
    /// A required claim was missing.
    #[error("A required claim was missing: {0:?}")]
    MissingClaim(IntermediateClaim),
    /// A claim had an unexpected format.
    #[error("A claim had an unexpected format: {0:?}")]
    InvalidClaimFormat(IntermediateClaim),
    /// The intermediate certificate was not signed by a trust anchor.
    #[error("The intermediate certificate was not signed by a trust anchor.")]
    SignatureError,
    /// Multiple errors occurred
    #[error("Multiple errors occurred: {0:?}")]
    ErrorSet(Vec<IntermediateCertificateError>),
}

/// Error types verification
#[derive(Debug, Error)]
pub enum VerificationError {
    /// No Issuer with the given subject was found.
    #[error("no issuer with the given subject was found.")]
    IssuerNotFound,
    /// The signature in the token had an invalid format.
    #[error("The signature in the token had an invalid format.")]
    InvalidSignatureFormat,
    /// The crypto verification failed
    #[error("The crypto verification failed: {0:?}")]
    VerificationFailed(SignatureError),
    /// The intermediate certificate is not used for signatures.
    #[error("The intermediate certificate is not used for signatures.")]
    IncorrectKeyUsage,
    /// The token has a missing payload.
    #[error("The token has a missing payload.")]
    MissingPayload,
    /// The token's payload could not be deserialized.
    #[error("The token's payload could not be deserialized: {0}")]
    CborDeserialization(CoseError),
    /// The token has a missing issuer claim, so we cannot determine which certificate to use.
    #[error(
        "The token has a missing issuer claim, so we cannot determine which certificate to use."
    )]
    MissingIssuerClaim,
    /// The token has a invalid issuer claim.
    #[error("The token has a invalid issuer claim.")]
    InvalidIssuerClaim,
    /// The issuer certificate is invalid.
    #[error("The issuer certificate is invalid: {0}.")]
    InvalidIssuer(IntermediateCertificateError),
    /// The current time has passed the expiration time of the cert.
    #[error("The current time has passed the expiration time of the cert.")]
    ExpiredCertificate,
    /// The issued at time is in the future which is invalid.
    #[error("The issued at time is in the future which is invalid.")]
    InvalidIssuedAtTime,
}

pub(crate) trait Verifier {
    fn verify<C: CryptoProvider>(
        &self,
        signed_claims: &CoseSign1,
    ) -> Result<cwt::ClaimsSet, VerificationError> {
        let payload_bytes =
            signed_claims.payload.as_ref().ok_or(VerificationError::MissingPayload)?;
        let claims = cwt::ClaimsSet::from_slice(payload_bytes)
            .map_err(|e| VerificationError::CborDeserialization(e))?;
        let issuer = claims
            .issuer
            .as_ref()
            .ok_or(VerificationError::MissingIssuerClaim)?
            .as_str()
            .try_into()
            .map_err(|_| VerificationError::InvalidIssuerClaim)?;
        self.verify_impl::<C>(&issuer, &signed_claims.tbs_data(b""), &signed_claims.signature)?;
        Ok(claims)
    }

    fn verify_impl<C: CryptoProvider>(
        &self,
        issuer: &KeyIdentifier,
        tbs_data: &[u8],
        signature: &[u8],
    ) -> Result<(), VerificationError>;
}

impl<V: Verifier> Verifier for &V {
    fn verify_impl<C: CryptoProvider>(
        &self,
        issuer: &KeyIdentifier,
        tbs_data: &[u8],
        signature: &[u8],
    ) -> Result<(), VerificationError> {
        (**self).verify_impl::<C>(issuer, tbs_data, signature)
    }
}

impl TryFrom<u64> for IntermediateUsage {
    type Error = IntermediateCertificateError;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(IntermediateUsage::Signing),
            2 => Ok(IntermediateUsage::Encryption),
            _ => Err(IntermediateCertificateError::InvalidClaimFormat(IntermediateClaim::Usage)),
        }
    }
}

impl TrustAnchor {
    /// Construct a new TrustAnchor using only the intermediate certificates which are signed by one of the roots.
    pub fn new<C: CryptoProvider>(roots: &coset::CoseKeySet) -> Self {
        let roots: Vec<TrustRoot> = roots
            .0 // Access the Vec<CoseKey> within CoseKeySet
            .iter()
            .filter_map(|root_key| {
                PublicKey::from_cose_key::<C>(root_key)
                    .ok()
                    .zip(KeyIdentifier::try_from_cose_key::<C>(root_key.clone()).ok())
                    .map(|(key, key_id)| TrustRoot { subject: key_id, verifying_key: key })
            })
            .collect();
        TrustAnchor { roots }
    }

    /// Returns the number of trust roots.
    pub fn size(&self) -> usize {
        self.roots.len()
    }
}

impl Verifier for TrustAnchor {
    fn verify_impl<C: CryptoProvider>(
        &self,
        issuer: &KeyIdentifier,
        tbs_data: &[u8],
        signature: &[u8],
    ) -> Result<(), VerificationError> {
        let root = self
            .roots
            .iter()
            .find(|root| root.subject.eq(issuer))
            .ok_or(VerificationError::IssuerNotFound)?;
        root.verifying_key
            .verify::<C>(tbs_data, signature)
            .map_err(|e| VerificationError::VerificationFailed(e))
    }
}

impl IntermediateCertificate {
    /// Constructs an |IntermediateCertificate| from its encoded form.
    pub fn from_encoded<C: CryptoProvider>(
        encoded: &[u8],
    ) -> Result<Self, IntermediateCertificateError> {
        let cose_sign1 = CoseSign1::from_slice(encoded)
            .map_err(|err| IntermediateCertificateError::CborDeserialization(err))?;
        let payload_bytes =
            cose_sign1.payload.ok_or(IntermediateCertificateError::MissingPayload)?;
        let claims = cwt::ClaimsSet::from_slice(&payload_bytes)?;
        Self::new::<C>(claims)
    }

    /// Creates a new IntermediateCertificate by extracting required claims.
    /// Returns an error if any required claim is missing or invalid.
    pub(crate) fn new<C>(claims: cwt::ClaimsSet) -> Result<Self, IntermediateCertificateError>
    where
        C: CryptoProvider,
    {
        let issuer = claims
            .issuer
            .ok_or(IntermediateCertificateError::MissingClaim(IntermediateClaim::Issuer))?;
        let subject = claims
            .subject
            .ok_or(IntermediateCertificateError::MissingClaim(IntermediateClaim::Subject))?
            .try_into()
            .map_err(|_| {
                IntermediateCertificateError::InvalidClaimFormat(IntermediateClaim::Subject)
            })?;

        let expiration_time = common::get_timestamp_claim_as_seconds(&claims.expiration_time)
            .ok_or(IntermediateCertificateError::MissingClaim(IntermediateClaim::ExpirationTime))?;
        let issued_at = common::get_timestamp_claim_as_seconds(&claims.issued_at)
            .ok_or(IntermediateCertificateError::MissingClaim(IntermediateClaim::IssuedAt))?;

        // Extract Public Key
        let public_key_value =
            common::get_private_claim_value(&claims.rest, INTERMEDIATE_PUBLIC_KEY_CLAIM_ID)
                .ok_or(IntermediateCertificateError::MissingClaim(IntermediateClaim::PublicKey))?;
        let verifying_key = PublicKey::from_claim::<C>(&public_key_value).map_err(|_| {
            IntermediateCertificateError::InvalidClaimFormat(IntermediateClaim::PublicKey)
        })?;

        // Extract Usage
        let usage_value =
            common::get_private_claim_value(&claims.rest, INTERMEDIATE_USAGE_CLAIM_ID)
                .ok_or(IntermediateCertificateError::MissingClaim(IntermediateClaim::Usage))?;
        let usage_uint = match usage_value {
            cbor::Value::Integer(ival) => u64::try_from(*ival).map_err(|_| {
                IntermediateCertificateError::InvalidClaimFormat(IntermediateClaim::Usage)
            })?,
            _ => {
                return Err(IntermediateCertificateError::InvalidClaimFormat(
                    IntermediateClaim::Usage,
                ))
            }
        };
        let usage = IntermediateUsage::try_from(usage_uint)?;

        Ok(Self { issuer, subject, expiration_time, issued_at, verifying_key, usage })
    }

    /// Returns the identifier.
    pub fn identifier(&self) -> &KeyIdentifier {
        &self.subject
    }
}

impl Verifier for IntermediateCertificate {
    fn verify_impl<C: CryptoProvider>(
        &self,
        issuer: &KeyIdentifier,
        tbs_data: &[u8],
        signature: &[u8],
    ) -> Result<(), VerificationError> {
        if self.usage != IntermediateUsage::Signing {
            return Err(VerificationError::IncorrectKeyUsage);
        }
        let current_time = get_current_system_time();
        if current_time >= self.expiration_time {
            return Err(VerificationError::ExpiredCertificate);
        }
        if self.issued_at > current_time {
            return Err(VerificationError::InvalidIssuedAtTime);
        }
        if self.subject.ne(issuer) {
            return Err(VerificationError::IssuerNotFound);
        }
        self.verifying_key
            .verify::<C>(tbs_data, signature)
            .map_err(|e| VerificationError::VerificationFailed(e))
    }
}

impl From<CoseError> for IntermediateCertificateError {
    fn from(err: CoseError) -> Self {
        IntermediateCertificateError::CborDeserialization(err)
    }
}

impl From<SignatureError> for IntermediateCertificateError {
    fn from(_: SignatureError) -> Self {
        IntermediateCertificateError::SignatureError
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::key::generate_key;
    use crate::{KeyIdentifier, TrustTokenBuilder, TrustTokenPolicy};
    use crypto_provider_default::CryptoProviderImpl;

    #[test]
    fn intermediate_verify_expired_cert() {
        let (public_key, _) = generate_key::<CryptoProviderImpl>();
        let expired_cert = IntermediateCertificate {
            issuer: "abcd".into(),
            subject: KeyIdentifier::new([0, 1, 2, 3, 4, 5, 6, 7, 8]),
            expiration_time: Seconds(3),
            issued_at: Seconds(1),
            usage: IntermediateUsage::Signing,
            verifying_key: public_key,
        };

        assert!(matches!(
            expired_cert.verify::<CryptoProviderImpl>(&default_token()).unwrap_err(),
            VerificationError::ExpiredCertificate
        ))
    }

    #[test]
    fn intermediate_verify_invalid_issued_at_cert() {
        let (public_key, _) = generate_key::<CryptoProviderImpl>();
        let expired_cert = IntermediateCertificate {
            issuer: "abcd".into(),
            subject: KeyIdentifier::new([0, 1, 2, 3, 4, 5, 6, 7, 8]),
            expiration_time: Seconds(u32::MAX),
            issued_at: Seconds(u32::MAX),
            usage: IntermediateUsage::Signing,
            verifying_key: public_key,
        };

        assert!(matches!(
            expired_cert.verify::<CryptoProviderImpl>(&default_token()).unwrap_err(),
            VerificationError::InvalidIssuedAtTime
        ))
    }

    fn default_token() -> CoseSign1 {
        let (public_key, private_key) = generate_key::<CryptoProviderImpl>();
        let token = TrustTokenBuilder::new()
            .issuer(KeyIdentifier::new([0, 1, 2, 3, 4, 5, 6, 7, 8]))
            .issued_at(Seconds(1))
            .expiration_time(Seconds(u32::MAX))
            .public_key(public_key)
            .policy(TrustTokenPolicy::VerifiedDevice)
            .calling_package_name(crate::trust_token::SYSTEM)
            .build::<CryptoProviderImpl>()
            .unwrap();
        token.sign::<CryptoProviderImpl>(&private_key).unwrap()
    }
}
