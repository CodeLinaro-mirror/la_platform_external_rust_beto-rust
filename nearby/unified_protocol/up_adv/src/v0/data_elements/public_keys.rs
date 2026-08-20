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

#![cfg(any(feature = "alloc", test))]

use crate::v0::de_type::{DeType, HasDEType};
use crate::v0::deserialize::data_element::DeserializedDataElement;
use crate::v0::salt::{DeSalt, Unsalted};
use crate::v0::serialize::WriteDataElement;
use crate::v0::MAX_DE_LEN;
use alloc::vec::Vec;
use sink::Sink;
use tinyvec::ArrayVec;

/// The maximum number of ephemeral public keys that can be included in a Public Keys Data Element.
pub const MAX_PUBLIC_KEYS: usize = 3;
/// Maximum physical DE payload size bound by MAX_DE_LEN.
pub const MAX_PUBLIC_KEY_LEN: usize = MAX_DE_LEN;

const COSE_LABEL_KTY: i64 = 1;
const COSE_KEY_TYPE_OKP: i64 = 1;
const COSE_LABEL_ALG: i64 = 3;
const COSE_ALG_EDDSA: i64 = -8;
const COSE_LABEL_CRV: i64 = -1;
const COSE_CRV_ED25519: i64 = 6;
const COSE_LABEL_X: i64 = -2;

/// Supported COSE Public Key Types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PublicKeyType {
    /// Ed25519 Public Key.
    #[default]
    Ed25519,
}

/// The Public Keys Data Element (Type 0x0B).
/// Contains a list of distinct ephemeral public keys exchanged out-of-band.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKeysDataElement {
    public_keys: ArrayVec<[(PublicKeyType, ArrayVec<[u8; MAX_PUBLIC_KEY_LEN]>); MAX_PUBLIC_KEYS]>,
}

impl PublicKeysDataElement {
    /// Creates a new PublicKeysDataElement from a list of (PublicKeyType, PublicKeyBytes) pairs.
    /// Returns `None` if the key count or individual key length exceeds constraints, or if duplicate PublicKeyType entries are provided.
    pub fn try_from_typed_keys(keys: &[(PublicKeyType, &[u8])]) -> Option<Self> {
        if keys.len() > MAX_PUBLIC_KEYS {
            return None;
        }
        let mut public_keys = ArrayVec::new();
        for &(key_type, key_bytes) in keys {
            if key_bytes.len() > MAX_PUBLIC_KEY_LEN {
                return None;
            }
            for &(existing_type, _) in &public_keys {
                if existing_type == key_type {
                    return None;
                }
            }
            let mut key_buf = ArrayVec::new();
            key_buf.extend_from_slice(key_bytes);
            public_keys.push((key_type, key_buf));
        }
        Some(Self { public_keys })
    }

    /// Gets the list of public keys as slices.
    pub fn public_keys(&self) -> &[(PublicKeyType, ArrayVec<[u8; MAX_PUBLIC_KEY_LEN]>)] {
        &self.public_keys
    }
}

impl HasDEType for PublicKeysDataElement {
    const DE_TYPE: DeType = DeType::const_from(0x0B);
}

impl WriteDataElement for PublicKeysDataElement {
    type Salt = Unsalted;

    fn write_de_contents<S: Sink<u8>>(&self, _salt: Self::Salt, sink: &mut S) -> Option<()> {
        use ciborium::value::Value;

        // Build the CBOR array of COSE_Key maps
        let mut cose_keys = Vec::new();
        for &(key_type, ref key_bytes) in &self.public_keys {
            let (cose_key_type_val, cose_label_alg_val, cose_label_crv_val) = match key_type {
                PublicKeyType::Ed25519 => (COSE_KEY_TYPE_OKP, COSE_ALG_EDDSA, COSE_CRV_ED25519),
            };

            let cose_key = alloc::vec![
                (Value::Integer(COSE_LABEL_KTY.into()), Value::Integer(cose_key_type_val.into())),
                (Value::Integer(COSE_LABEL_ALG.into()), Value::Integer(cose_label_alg_val.into())),
                (Value::Integer(COSE_LABEL_CRV.into()), Value::Integer(cose_label_crv_val.into())),
                (Value::Integer(COSE_LABEL_X.into()), Value::Bytes(key_bytes.to_vec())),
            ];
            cose_keys.push(Value::Map(cose_key));
        }

        let cbor_array = Value::Array(cose_keys);

        // Serialize into a temporary stack buffer (strictly max MAX_DE_LEN bytes)
        let mut buffer = [0u8; MAX_DE_LEN];
        let mut writer = &mut buffer[..];

        ciborium::into_writer(&cbor_array, &mut writer).ok()?;

        let bytes_written = MAX_DE_LEN - writer.len();
        sink.try_extend_from_slice(&buffer[..bytes_written])
    }
}

/// Errors raised when attempting to deserialize a Public Keys DE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicKeysDeserializationError {
    /// Invalid length.
    InvalidLength,
    /// Invalid CBOR format.
    InvalidCborFormat,
    /// Key is too long.
    KeyTooLong,
}

impl<'adv> DeserializedDataElement<'adv> for PublicKeysDataElement {
    type DeserializationError = PublicKeysDeserializationError;

    fn try_deserialize(
        _maybe_salt: Option<&DeSalt>,
        contents: &'adv [u8],
    ) -> Result<Self, Self::DeserializationError> {
        use ciborium::value::Value;

        // Parse CBOR Array
        let cbor_array: Value = ciborium::from_reader(contents)
            .map_err(|_| PublicKeysDeserializationError::InvalidCborFormat)?;

        let cose_keys = match cbor_array {
            Value::Array(arr) => arr,
            _ => return Err(PublicKeysDeserializationError::InvalidCborFormat),
        };

        if cose_keys.is_empty() || cose_keys.len() > MAX_PUBLIC_KEYS {
            return Err(PublicKeysDeserializationError::InvalidLength);
        }

        let mut public_keys = ArrayVec::new();

        for key_val in cose_keys {
            let cose_key_map = match key_val {
                Value::Map(map) => map,
                _ => return Err(PublicKeysDeserializationError::InvalidCborFormat),
            };

            let mut kty_opt: Option<i64> = None;
            let mut alg_opt: Option<i64> = None;
            let mut crv_opt: Option<i64> = None;
            let mut x_opt = None;

            for (k, v) in cose_key_map {
                if let (Value::Integer(key_param), val) = (k, v) {
                    let param_val: i64 = i64::try_from(key_param).unwrap_or(0);
                    if param_val == COSE_LABEL_KTY {
                        if let Value::Integer(int_val) = val {
                            kty_opt = Some(i64::try_from(int_val).unwrap_or(0));
                        }
                    } else if param_val == COSE_LABEL_ALG {
                        if let Value::Integer(int_val) = val {
                            alg_opt = Some(i64::try_from(int_val).unwrap_or(0));
                        }
                    } else if param_val == COSE_LABEL_CRV {
                        if let Value::Integer(int_val) = val {
                            crv_opt = Some(i64::try_from(int_val).unwrap_or(0));
                        }
                    } else if param_val == COSE_LABEL_X {
                        if let Value::Bytes(bytes_val) = val {
                            x_opt = Some(bytes_val);
                        }
                    }
                }
            }

            let kty = kty_opt.ok_or(PublicKeysDeserializationError::InvalidCborFormat)?;
            let alg = alg_opt.ok_or(PublicKeysDeserializationError::InvalidCborFormat)?;
            let crv = crv_opt.ok_or(PublicKeysDeserializationError::InvalidCborFormat)?;
            let x = x_opt.ok_or(PublicKeysDeserializationError::InvalidCborFormat)?;

            if kty != COSE_KEY_TYPE_OKP || alg != COSE_ALG_EDDSA || crv != COSE_CRV_ED25519 {
                return Err(PublicKeysDeserializationError::InvalidCborFormat);
            }

            if x.len() > MAX_PUBLIC_KEY_LEN {
                return Err(PublicKeysDeserializationError::KeyTooLong);
            }

            let key_type = PublicKeyType::Ed25519;
            for &(existing_type, _) in &public_keys {
                if existing_type == key_type {
                    return Err(PublicKeysDeserializationError::InvalidCborFormat);
                }
            }

            let mut key_buf = ArrayVec::new();
            key_buf.extend_from_slice(&x);
            public_keys.push((key_type, key_buf));
        }

        Ok(Self { public_keys })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn test_single_key_roundtrip() {
        let original_key = [0xAA; 32];
        let de =
            PublicKeysDataElement::try_from_typed_keys(&[(PublicKeyType::Ed25519, &original_key)])
                .unwrap();

        let mut serialized_payload = Vec::new();
        de.write_de_contents(Unsalted, &mut serialized_payload).unwrap();

        let deserialized_de =
            PublicKeysDataElement::try_deserialize(None, &serialized_payload).unwrap();
        assert_eq!(deserialized_de.public_keys().len(), 1);
        assert_eq!(deserialized_de.public_keys()[0].0, PublicKeyType::Ed25519);
        assert_eq!(deserialized_de.public_keys()[0].1.as_slice(), &original_key[..]);
    }

    #[test]
    fn test_duplicate_keys_fails() {
        let key1 = [0xAA; 32];
        let key2 = [0xBB; 32];
        // Duplicate PublicKeyType::Ed25519 -> fails
        let de = PublicKeysDataElement::try_from_typed_keys(&[
            (PublicKeyType::Ed25519, &key1),
            (PublicKeyType::Ed25519, &key2),
        ]);
        assert!(de.is_none());
    }

    #[test]
    fn test_key_limits_and_serialization_failures() {
        let key_32 = [0xAA; 32];
        let key_65 = [0xBB; 65];
        let key_120 = [0xCC; 120];
        let key_130 = [0xDD; 130];

        // Single 32-byte key -> Ok
        assert!(PublicKeysDataElement::try_from_typed_keys(&[(PublicKeyType::Ed25519, &key_32)])
            .is_some());

        // Single 65-byte key -> Ok
        assert!(PublicKeysDataElement::try_from_typed_keys(&[(PublicKeyType::Ed25519, &key_65)])
            .is_some());

        // Key size exceeds MAX_PUBLIC_KEY_LEN (127) -> fails construction immediately
        assert!(PublicKeysDataElement::try_from_typed_keys(&[(PublicKeyType::Ed25519, &key_130)])
            .is_none());

        // Single 120-byte key -> construction succeeds, but serialization fails
        let de_120 =
            PublicKeysDataElement::try_from_typed_keys(&[(PublicKeyType::Ed25519, &key_120)])
                .unwrap();
        let mut sink = Vec::new();
        assert!(de_120.write_de_contents(Unsalted, &mut sink).is_none());
    }

    #[test]
    fn test_invalid_cbor_parameters_fail_deserialization() {
        use ciborium::value::Value;

        let invalid_cbor = Value::Array(alloc::vec![Value::Map(alloc::vec![
            (Value::Integer(COSE_LABEL_KTY.into()), Value::Integer(COSE_KEY_TYPE_OKP.into())),
            (Value::Integer(COSE_LABEL_ALG.into()), Value::Integer(COSE_ALG_EDDSA.into())),
            (Value::Integer(COSE_LABEL_CRV.into()), Value::Integer(7.into())), // Invalid crv value
            (Value::Integer(COSE_LABEL_X.into()), Value::Bytes([0xAA; 32].to_vec())),
        ])]);

        let mut buffer = Vec::new();
        ciborium::into_writer(&invalid_cbor, &mut buffer).unwrap();

        let res = PublicKeysDataElement::try_deserialize(None, &buffer);
        assert!(matches!(res, Err(PublicKeysDeserializationError::InvalidCborFormat)));
    }

    #[test]
    fn test_write_de_contents_output_length() {
        use ciborium::value::Value;

        let original_key = [0xAA; 32];
        let de =
            PublicKeysDataElement::try_from_typed_keys(&[(PublicKeyType::Ed25519, &original_key)])
                .unwrap();

        // 1. Manual ciborium serialization
        let expected_cbor = Value::Array(alloc::vec![Value::Map(alloc::vec![
            (Value::Integer(COSE_LABEL_KTY.into()), Value::Integer(COSE_KEY_TYPE_OKP.into())),
            (Value::Integer(COSE_LABEL_ALG.into()), Value::Integer(COSE_ALG_EDDSA.into())),
            (Value::Integer(COSE_LABEL_CRV.into()), Value::Integer(COSE_CRV_ED25519.into())),
            (Value::Integer(COSE_LABEL_X.into()), Value::Bytes(original_key.to_vec())),
        ])]);
        let mut manual_buffer = Vec::new();
        ciborium::into_writer(&expected_cbor, &mut manual_buffer).unwrap();

        // 2. DataElement write_de_contents serialization
        let mut de_buffer = Vec::new();
        de.write_de_contents(Unsalted, &mut de_buffer).unwrap();

        // 3. Assert exact length parity
        assert_eq!(de_buffer.len(), manual_buffer.len());
    }
}
