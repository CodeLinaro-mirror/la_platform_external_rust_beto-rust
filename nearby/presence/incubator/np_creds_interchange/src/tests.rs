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
use crypto_provider_rustcrypto::RustCrypto;

#[test]
fn test_v0_discovery_crypto_validation_failure() {
    // Default proto has empty byte-field crypto materials.
    let proto = proto::V0DiscoveryCryptoMaterials::default();
    assert!(V0DiscoveryCryptoMaterials::try_from(proto).is_err());
}

const V0_DISCOVERY_CRYPTO_MATERIALS_INTERNAL: V0DiscoveryCryptoMaterials =
    V0DiscoveryCryptoMaterials { expected_identity_token_hmac: [1u8; 32] };

#[test]
fn test_v0_discovery_crypto_roundtrip() {
    let proto = proto::V0DiscoveryCryptoMaterials::from(V0_DISCOVERY_CRYPTO_MATERIALS_INTERNAL);
    let actual = V0DiscoveryCryptoMaterials::try_from(proto).unwrap();
    assert_eq!(actual, V0_DISCOVERY_CRYPTO_MATERIALS_INTERNAL);
}

/// Helper func which returns valid (internal-representation) V1 discovery
/// crypto-materials.
fn v1_discovery_crypto_materials_internal() -> V1DiscoveryCryptoMaterials {
    V1DiscoveryCryptoMaterials {
        expected_mic_short_salt_identity_token_hmac: [2u8; 32],
        expected_mic_extended_salt_identity_token_hmac: [3u8; 32],
    }
}

#[test]
fn test_v1_discovery_crypto_invalid_mic_short_salt_hmac() {
    let mut proto =
        proto::V1DiscoveryCryptoMaterials::from(v1_discovery_crypto_materials_internal());
    proto.expected_mic_short_salt_identity_token_hmac = Vec::new();
    assert!(V1DiscoveryCryptoMaterials::try_from(proto).is_err());
}

#[test]
fn test_v1_discovery_crypto_invalid_mic_extended_salt_hmac() {
    let mut proto =
        proto::V1DiscoveryCryptoMaterials::from(v1_discovery_crypto_materials_internal());
    proto.expected_mic_extended_salt_identity_token_hmac = Vec::new();
    assert!(V1DiscoveryCryptoMaterials::try_from(proto).is_err());
}

#[test]
fn test_v1_discovery_crypto_roundtrip() {
    let proto = proto::V1DiscoveryCryptoMaterials::from(v1_discovery_crypto_materials_internal());
    let actual = V1DiscoveryCryptoMaterials::try_from(proto).unwrap();
    assert_eq!(actual, v1_discovery_crypto_materials_internal());
}

#[test]
fn test_v0_broadcast_crypto_validation_failure() {
    // Default proto has empty byte-field crypto materials.
    let proto = proto::V0BroadcastCryptoMaterials::default();
    assert!(V0BroadcastCryptoMaterials::try_from(proto).is_err());
}

const V0_BROADCAST_CRYPTO_MATERIALS_INTERNAL: V0BroadcastCryptoMaterials =
    V0BroadcastCryptoMaterials { identity_token: [1u8; 14] };

#[test]
fn test_v0_broadcast_crypto_roundtrip() {
    let proto = proto::V0BroadcastCryptoMaterials::from(V0_BROADCAST_CRYPTO_MATERIALS_INTERNAL);
    let actual = V0BroadcastCryptoMaterials::try_from(proto).unwrap();
    assert_eq!(actual, V0_BROADCAST_CRYPTO_MATERIALS_INTERNAL);
}

/// Helper which returns valid (internal) `V1BroadcastCryptoMaterials`.
fn v1_broadcast_crypto_materials_internal() -> V1BroadcastCryptoMaterials {
    V1BroadcastCryptoMaterials { identity_token: [1u8; 16] }
}

#[test]
fn test_v1_broadcast_crypto_wrong_length_identity_token() {
    let mut proto =
        proto::V1BroadcastCryptoMaterials::from(v1_broadcast_crypto_materials_internal());
    proto.identity_token = Vec::new();
    assert!(V1BroadcastCryptoMaterials::try_from(proto).is_err());
}

#[test]
fn test_v1_broadcast_crypto_roundtrip() {
    let proto = proto::V1BroadcastCryptoMaterials::from(v1_broadcast_crypto_materials_internal());
    let actual = V1BroadcastCryptoMaterials::try_from(proto).unwrap();
    assert_eq!(actual, v1_broadcast_crypto_materials_internal());
}

#[test]
fn test_discovery_credential_no_crypto_materials() {
    let proto = proto::DiscoveryCredential { key_seed: [1u8; 32].to_vec(), ..Default::default() };
    assert!(DiscoveryCredential::try_from(proto).is_err());
}

#[test]
fn test_discovery_credential_no_key_seed() {
    let mut proto = proto::DiscoveryCredential::from_internal_parts(
        [1u8; 32],
        Some(V0DiscoveryCryptoMaterials { expected_identity_token_hmac: [1u8; 32] }),
        None,
    );
    proto.key_seed = Vec::new();
    assert!(DiscoveryCredential::try_from(proto).is_err());
}

const V0_DISCOVERY_CREDENTIAL_INTERNAL: np_adv::credential::v0::V0DiscoveryCredential =
    np_adv::credential::v0::V0DiscoveryCredential {
        key_seed: [1u8; 32],
        expected_identity_token_hmac: [2u8; 32],
    };

#[test]
fn test_v0_discovery_credential_roundtrip() {
    let internal = DiscoveryCredential::V0(V0_DISCOVERY_CREDENTIAL_INTERNAL);
    let expected = internal.clone();
    let proto = proto::DiscoveryCredential::from(internal);
    let actual = DiscoveryCredential::try_from(proto).unwrap();
    assert_eq!(actual, expected);
}

/// Helper which yields a valid V1 discovery credential.
fn v1_discovery_credential_internal() -> np_adv::credential::v1::V1DiscoveryCredential {
    np_adv::credential::v1::V1DiscoveryCredential {
        key_seed: [1u8; 32],
        expected_mic_short_salt_identity_token_hmac: [2u8; 32],
        expected_mic_extended_salt_identity_token_hmac: [3u8; 32],
    }
}

#[test]
fn test_v1_discovery_credential_roundtrip() {
    let internal = DiscoveryCredential::V1(v1_discovery_credential_internal());
    let expected = internal.clone();
    let proto = proto::DiscoveryCredential::from(internal);
    let actual = DiscoveryCredential::try_from(proto).unwrap();
    assert_eq!(actual, expected);
}

fn both_discovery_credential_internal() -> BothDiscoveryCredential {
    let v0_crypto = V0_DISCOVERY_CRYPTO_MATERIALS_INTERNAL;
    let v1_crypto = v1_discovery_crypto_materials_internal();
    BothDiscoveryCredential { key_seed: [1u8; 32], v0_crypto, v1_crypto }
}

#[test]
fn test_both_discovery_credential_roundtrip() {
    let internal = both_discovery_credential_internal();
    let internal = DiscoveryCredential::Both(internal);
    let expected = internal.clone();
    let proto = proto::DiscoveryCredential::from(internal);
    let actual = DiscoveryCredential::try_from(proto).unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn test_broadcast_credential_no_crypto_materials() {
    let proto = proto::BroadcastCredential { key_seed: [1u8; 32].to_vec(), ..Default::default() };
    assert!(BroadcastCredential::try_from(proto).is_err());
}

#[test]
fn test_broadcast_credential_no_key_seed() {
    let mut proto = proto::BroadcastCredential::from_internal_parts(
        [1u8; 32],
        Some(V0BroadcastCryptoMaterials { identity_token: [2u8; 14] }),
        None,
    );
    proto.key_seed = Vec::new();
    assert!(BroadcastCredential::try_from(proto).is_err());
}

const V0_BROADCAST_CREDENTIAL_INTERNAL: np_adv::credential::v0::V0BroadcastCredential =
    np_adv::credential::v0::V0BroadcastCredential {
        key_seed: [1u8; 32],
        identity_token: ldt_np_adv::V0IdentityToken::new([2u8; 14]),
    };

#[test]
fn test_v0_broadcast_credential_roundtrip() {
    let internal = BroadcastCredential::V0(V0_BROADCAST_CREDENTIAL_INTERNAL);
    let expected = internal.clone();
    let proto = proto::BroadcastCredential::from(internal);
    let actual = BroadcastCredential::try_from(proto).unwrap();
    assert_eq!(actual, expected);
}

/// Helper which yields a valid V1 broadcast credential.
fn v1_broadcast_credential_internal() -> np_adv::credential::v1::V1BroadcastCredential {
    np_adv::credential::v1::V1BroadcastCredential {
        key_seed: [1u8; 32],
        identity_token: [2u8; 16].into(),
    }
}

#[test]
fn test_v1_broadcast_credential_roundtrip() {
    let internal = BroadcastCredential::V1(v1_broadcast_credential_internal());
    let expected = internal.clone();
    let proto = proto::BroadcastCredential::from(internal);
    let actual = BroadcastCredential::try_from(proto).unwrap();
    assert_eq!(actual, expected);
}

fn both_broadcast_credential_internal() -> BothBroadcastCredential {
    let v0_crypto = V0_BROADCAST_CRYPTO_MATERIALS_INTERNAL;
    let v1_crypto = v1_broadcast_crypto_materials_internal();
    BothBroadcastCredential { key_seed: [1u8; 32], v0_crypto, v1_crypto }
}

#[test]
fn test_both_broadcast_credential_roundtrip() {
    let internal = both_broadcast_credential_internal();
    let internal = BroadcastCredential::Both(internal);
    let expected = internal.clone();
    let proto = proto::BroadcastCredential::from(internal);
    let actual = BroadcastCredential::try_from(proto).unwrap();
    assert_eq!(actual, expected);
}

impl Eq for VendorInformation {}

fn make_simple_vendor_info(name: &str, description: &str) -> VendorInformation {
    let mut result = VendorInformation::default();
    name.clone_into(&mut result.name);
    description.clone_into(&mut result.description);
    result
}

/// Helper which yields a comprehensive `Credentials` instance containing all
/// of the different representable credential variants.
fn comprehensive_credentials() -> Credentials {
    let cred_list = vec![
        // Discovery cred variants
        Credential {
            data: CredentialVariant::from(DiscoveryCredential::V0(
                V0_DISCOVERY_CREDENTIAL_INTERNAL,
            )),
            vendor_info: make_simple_vendor_info("V0Discovery", "A V0 Discovery Credential"),
        },
        Credential {
            data: CredentialVariant::from(DiscoveryCredential::V1(
                v1_discovery_credential_internal(),
            )),
            vendor_info: make_simple_vendor_info("V1Discovery", "A V1 Discovery Credential"),
        },
        Credential {
            data: CredentialVariant::from(DiscoveryCredential::Both(
                both_discovery_credential_internal(),
            )),
            vendor_info: make_simple_vendor_info("BothDiscovery", "A V0+V1 Discovery Credential"),
        },
        // Broadcast cred variants
        Credential {
            data: CredentialVariant::from(BroadcastCredential::V0(
                V0_BROADCAST_CREDENTIAL_INTERNAL,
            )),
            vendor_info: make_simple_vendor_info("V0Broadcast", "A V0 Broadcast Credential"),
        },
        Credential {
            data: CredentialVariant::from(BroadcastCredential::V1(
                v1_broadcast_credential_internal(),
            )),
            vendor_info: make_simple_vendor_info("V1Broadcast", "A V1 Broadcast Credential"),
        },
        Credential {
            data: CredentialVariant::from(BroadcastCredential::Both(
                both_broadcast_credential_internal(),
            )),
            vendor_info: make_simple_vendor_info("BothBroadcast", "A V0+V1 Broadcast Credential"),
        },
    ];

    Credentials { cred_list }
}

#[test]
fn roundtrip_comprehensive_credentials_interchange() {
    let internal = comprehensive_credentials();
    let mut interchange_bytes = Vec::new();
    internal
        .try_write_as_interchange_format(&mut interchange_bytes, flate2::Compression::best())
        .unwrap();
    //panic!("{:?}", interchange_bytes.as_slice());
    let roundtripped = Credentials::try_parse_from_interchange_format::<_, RustCrypto>(
        interchange_bytes.as_slice(),
    )
    .unwrap();
    assert_eq!(roundtripped, internal);
}

/// Bytes of a compressed version of the comprehensive credential set.
/// If the test reading these fails, but the `roundtrip_comprehensive_credentials_interchange` test succeeds,
/// there was likely a breakage in the compatibility w.r.t. the interchange format spec.
const COMPREHENSIVE_CREDENTIALS_BYTES: &[u8] = &[
    31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 237, 85, 65, 79, 194, 48, 20, 254, 43, 75, 175, 122, 96,
    225, 130, 38, 28, 216, 32, 113, 10, 9, 100, 74, 136, 198, 67, 215, 62, 161, 48, 218, 165, 171,
    192, 66, 246, 223, 93, 171, 16, 76, 28, 29, 8, 120, 241, 240, 146, 165, 233, 251, 222, 123,
    223, 190, 247, 117, 141, 136, 4, 218, 101, 169, 66, 183, 206, 203, 26, 81, 150, 18, 177, 0,
    153, 249, 197, 113, 113, 180, 70, 51, 200, 66, 48, 223, 168, 53, 232, 120, 21, 163, 137, 174,
    29, 180, 168, 249, 50, 75, 148, 232, 97, 5, 146, 225, 56, 53, 128, 176, 74, 128, 40, 160, 1, 5,
    174, 152, 202, 30, 197, 12, 248, 221, 28, 19, 83, 98, 28, 248, 21, 163, 137, 242, 92, 23, 1,
    78, 133, 12, 248, 155, 48, 232, 28, 207, 65, 3, 13, 107, 237, 205, 40, 186, 21, 10, 41, 145,
    44, 81, 76, 112, 83, 198, 25, 214, 156, 237, 5, 71, 15, 171, 155, 193, 177, 193, 60, 53, 13,
    238, 62, 26, 122, 140, 132, 19, 33, 85, 136, 99, 245, 123, 74, 138, 114, 59, 192, 157, 149, 42,
    216, 1, 90, 142, 189, 236, 181, 43, 198, 55, 236, 144, 141, 57, 80, 43, 188, 87, 157, 42, 3,
    159, 188, 71, 49, 35, 15, 144, 233, 100, 38, 166, 211, 250, 104, 112, 223, 120, 30, 221, 60,
    169, 84, 245, 187, 9, 37, 105, 194, 253, 168, 65, 99, 47, 136, 26, 245, 48, 104, 69, 131, 126,
    228, 46, 45, 82, 112, 45, 82, 112, 47, 39, 133, 35, 54, 226, 144, 18, 249, 191, 220, 254, 92,
    110, 158, 80, 19, 155, 247, 92, 237, 215, 92, 36, 5, 166, 4, 167, 234, 124, 154, 99, 187, 4,
    150, 252, 119, 155, 195, 122, 155, 54, 203, 28, 118, 123, 225, 220, 35, 186, 199, 142, 88, 68,
    243, 83, 11, 146, 45, 138, 236, 47, 49, 28, 182, 116, 123, 189, 199, 66, 146, 123, 57, 146, 42,
    234, 224, 48, 95, 169, 146, 175, 247, 237, 39, 146, 79, 245, 214, 235, 141, 179, 105, 241, 170,
    156, 233, 215, 252, 3, 213, 116, 136, 202, 6, 9, 0, 0,
];

#[test]
fn read_comprehensive_credentials_interchange() {
    let actual = Credentials::try_parse_from_interchange_format::<_, RustCrypto>(
        COMPREHENSIVE_CREDENTIALS_BYTES,
    )
    .unwrap();
    assert_eq!(actual, comprehensive_credentials());
}

const COMPREHENSIVE_CREDENTIALS_JSON: &str = r#"
{
  "credList": [
    {
      "discoveryCred": {
        "keySeed": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=",
        "v0CryptoMaterials": {
          "expectedIdentityTokenHmac": "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI="
        }
      },
      "vendorInfo": {
        "name": "V0Discovery",
        "description": "A V0 Discovery Credential"
      }
    },
    {
      "discoveryCred": {
        "keySeed": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=",
        "v1CryptoMaterials": {
          "expectedMicShortSaltIdentityTokenHmac": "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=",
          "expectedMicExtendedSaltIdentityTokenHmac": "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM="
        }
      },
      "vendorInfo": {
        "name": "V1Discovery",
        "description": "A V1 Discovery Credential"
      }
    },
    {
      "discoveryCred": {
        "keySeed": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=",
        "v0CryptoMaterials": {
          "expectedIdentityTokenHmac": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE="
        },
        "v1CryptoMaterials": {
          "expectedMicShortSaltIdentityTokenHmac": "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=",
          "expectedMicExtendedSaltIdentityTokenHmac": "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM="
        }
      },
      "vendorInfo": {
        "name": "BothDiscovery",
        "description": "A V0+V1 Discovery Credential"
      }
    },
    {
      "broadcastCred": {
        "keySeed": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=",
        "v0CryptoMaterials": {
          "identityToken": "AgICAgICAgICAgICAgI="
        }
      },
      "vendorInfo": {
        "name": "V0Broadcast",
        "description": "A V0 Broadcast Credential"
      }
    },
    {
      "broadcastCred": {
        "keySeed": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=",
        "v1CryptoMaterials": {
          "identityToken": "AgICAgICAgICAgICAgICAg=="
        }
      },
      "vendorInfo": {
        "name": "V1Broadcast",
        "description": "A V1 Broadcast Credential"
      }
    },
    {
      "broadcastCred": {
        "keySeed": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=",
        "v0CryptoMaterials": {
          "identityToken": "AQEBAQEBAQEBAQEBAQE="
        },
        "v1CryptoMaterials": {
          "identityToken": "AQEBAQEBAQEBAQEBAQEBAQ=="
        }
      },
      "vendorInfo": {
        "name": "BothBroadcast",
        "description": "A V0+V1 Broadcast Credential"
      }
    }
  ]
}
"#;

/// Checks that the JSON of the comprehensive credentials-set used in the above tests
/// correctly parses to the internal representation.
#[test]
fn check_credentials_interchange_json() {
    let expected = comprehensive_credentials();
    // Uncomment these two lines to auto-gen the JSON rep.
    // let json = expected.try_write_as_json().unwrap();
    // panic!("{}", json);
    let actual =
        Credentials::try_parse_from_json_format::<RustCrypto>(COMPREHENSIVE_CREDENTIALS_JSON)
            .unwrap();
    assert_eq!(actual, expected);
}
