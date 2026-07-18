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
//
use crate::{IntermediateCertificate, TrustAnchor, VerificationError, Verifier};
use alloc::vec::Vec;
use coset::cbor::{self, Value};
use coset::cwt::ClaimsSet;
use coset::{CborSerializable, CoseSign1};
use crypto_provider::CryptoProvider;
use std::format;
use std::string::String;
use thiserror::Error;

const CURRENT_VERSION: u32 = 0;

/// The claims defined within a TrustToken.
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum CertifiedClaimsField {
    /// The version.
    Version,
    /// The attestation as an encoded CWT.
    Attestation,
    /// The intermediate authorities as an array of encoded CWTs.
    IntermediateAuthorities,
}

/// Error type for conversion failures.
#[derive(Debug, Error)]
pub enum CertifiedClaimsError {
    /// I/O Error.
    #[error("I/O error: {0:?}")]
    IO(#[from] std::io::Error),
    /// Failed to serialize the payload.
    #[error("failed to serialize the payload: {0}")]
    Serialization(String),
    /// Failed to deserialize the payload.
    #[error("failed to deserialize the payload: {0}")]
    Deserialization(String),
    /// The claims are encoded as an incompatible CBOR structure.
    #[error("the claims are encoded as an incompatible CBOR structure")]
    InvalidStructure,
    /// A required field is missing.
    #[error("a field has an unexpected CBOR type or value: {0:?}")]
    InvalidFieldFormat(CertifiedClaimsField),
}

/// A CertifiedClaims object per UnifiedProtocol spec.
pub struct CertifiedClaims {
    #[allow(unused)]
    version: u32,
    /// The attestsation.
    pub attestation: CoseSign1,
    /// The intermediate authorities.
    pub intermediate_authorities: Vec<CoseSign1>,
}

fn read_value(encoded: &mut &[u8]) -> Result<Value, CertifiedClaimsError> {
    cbor::de::from_reader(encoded).map_err(|e| match e {
        cbor::de::Error::Io(io) => io.into(),
        _ => CertifiedClaimsError::Deserialization(format!("{e:?}")),
    })
}

fn write_value(value: &Value, sink: &mut Vec<u8>) -> Result<(), CertifiedClaimsError> {
    cbor::ser::into_writer(value, sink).map_err(|e| match e {
        cbor::ser::Error::Io(io) => io.into(),
        cbor::ser::Error::Value(serialization_error) => {
            CertifiedClaimsError::Serialization(serialization_error)
        }
    })
}

impl CertifiedClaims {
    /// Creates a new CertifiedClaims.
    pub fn new(
        attestation: CoseSign1,
        intermediate_authorities: Vec<CoseSign1>,
    ) -> CertifiedClaims {
        CertifiedClaims { version: CURRENT_VERSION, attestation, intermediate_authorities }
    }

    /// Deserialize from bytes.
    pub fn from_encoded(mut encoded: &[u8]) -> Result<Self, CertifiedClaimsError> {
        let version = read_value(&mut encoded)?
            .as_integer()
            .ok_or(CertifiedClaimsError::InvalidFieldFormat(CertifiedClaimsField::Version))?
            .try_into()
            .map_err(|_| CertifiedClaimsError::InvalidFieldFormat(CertifiedClaimsField::Version))?;
        let attestation = read_value(&mut encoded)?
            .as_bytes()
            .ok_or(CertifiedClaimsError::InvalidFieldFormat(CertifiedClaimsField::Attestation))
            .and_then(|bytes| {
                CoseSign1::from_slice(bytes.as_slice()).map_err(|e| {
                    CertifiedClaimsError::Deserialization(format!(
                        "failed to deserialize the attestsation: {e:?}"
                    ))
                })
            })?;
        let intermediate_authorities = read_value(&mut encoded)?
            .as_array()
            .ok_or(CertifiedClaimsError::InvalidFieldFormat(
                CertifiedClaimsField::IntermediateAuthorities,
            ))?
            .iter()
            .map(|value| {
                CoseSign1::from_slice(
                    value
                        .as_bytes()
                        .ok_or(CertifiedClaimsError::InvalidFieldFormat(
                            CertifiedClaimsField::IntermediateAuthorities,
                        ))?
                        .as_slice(),
                )
                .map_err(|e| {
                    CertifiedClaimsError::Deserialization(format!(
                        "failed to deserailize intermediate authorities: {e:?}"
                    ))
                })
            })
            .collect::<Result<Vec<CoseSign1>, CertifiedClaimsError>>()?;
        // Allow |encoded| to have remaining data, in case a future version has additional fields.
        Ok(Self { version, attestation, intermediate_authorities })
    }

    /// Verifies the object is correctly signed.
    pub fn verify<C: CryptoProvider>(
        &self,
        trust_anchor: &TrustAnchor,
    ) -> Result<ClaimsSet, VerificationError> {
        let mut intermediate = self
            .intermediate_authorities
            .last()
            .ok_or(VerificationError::IssuerNotFound)
            .and_then(|intermediate| Self::process_intermediate::<C>(trust_anchor, intermediate))?;
        for next in self.intermediate_authorities.iter().rev().skip(1) {
            intermediate = Self::process_intermediate::<C>(intermediate, next)?;
        }
        intermediate.verify::<C>(&self.attestation)
    }

    fn process_intermediate<C: CryptoProvider>(
        verifier: impl Verifier,
        intermediate: &CoseSign1,
    ) -> Result<IntermediateCertificate, VerificationError> {
        verifier.verify::<C>(intermediate).and_then(|claims| {
            IntermediateCertificate::new::<C>(claims)
                .map_err(|e| VerificationError::InvalidIssuer(e))
        })
    }

    /// Encodes the CertifiedClaims into CBOR bytes.
    #[cfg(feature = "create")]
    pub fn encode(&self) -> Result<Vec<u8>, CertifiedClaimsError> {
        let mut encoded = Vec::<u8>::new();
        write_value(&Value::from(CURRENT_VERSION), &mut encoded)?;
        let attestation_bytes = self.attestation.clone().to_vec().map_err(|e| {
            CertifiedClaimsError::Serialization(format!(
                "failed to serialize the attestation: {e:?}"
            ))
        })?;
        write_value(&Value::Bytes(attestation_bytes), &mut encoded)?;
        let intermediate_bytes = self
            .intermediate_authorities
            .iter()
            .map(|auth| {
                auth.clone()
                    .to_vec()
                    .map_err(|e| {
                        CertifiedClaimsError::Serialization(format!(
                            "failed to serialize intermediate authorities: {e:?}"
                        ))
                    })
                    .map(Value::Bytes)
            })
            .collect::<Result<Vec<Value>, CertifiedClaimsError>>()?;
        write_value(&Value::Array(intermediate_bytes), &mut encoded)?;
        Ok(encoded)
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use coset::{CoseSign1Builder, HeaderBuilder};
    use std::vec;

    #[test]
    fn test_encode_from_encoded_roundtrip() {
        let attestation = CoseSign1Builder::new()
            .protected(HeaderBuilder::new().build())
            .payload(vec![1, 2, 3])
            .build();
        let intermediate = CoseSign1Builder::new()
            .protected(HeaderBuilder::new().build())
            .payload(vec![4, 5, 6])
            .build();

        let claims = CertifiedClaims::new(attestation.clone(), vec![intermediate.clone()]);
        let encoded = claims.encode().expect("should encode successfully");
        let decoded = CertifiedClaims::from_encoded(&encoded).expect("should decode successfully");

        assert_eq!(decoded.version, claims.version);
        assert_eq!(decoded.attestation.payload, claims.attestation.payload);
        assert_eq!(
            decoded.intermediate_authorities[0].payload,
            claims.intermediate_authorities[0].payload
        );
        assert_eq!(decoded.encode().unwrap(), encoded);
    }
}
