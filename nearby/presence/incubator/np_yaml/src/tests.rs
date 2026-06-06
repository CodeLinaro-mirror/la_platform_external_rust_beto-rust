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

use std::vec;

use crate::boxes::BroadcastCredential;
use crate::checker::check_advertisement;
use crate::checker::CheckedAdvertisement;
use crate::credential_resolution;
use crate::parser::*;
use crate::serialization::serialize_advertisement;
use crypto_provider_rustcrypto::*;
use ldt_np_adv::V0_IDENTITY_TOKEN_LEN;
use ldt_np_adv::{V0IdentityToken, V0Salt};
use np_adv::credential::matched::EmptyMatchedCredential;
use np_adv::legacy::data_elements::actions::ActionType;
use np_adv::shared_data::ContextSyncSeqNum;
use np_adv::{
    credential::{
        book::CredentialBookBuilder, v0::V0BroadcastCredential, v1::V1BroadcastCredential,
        MatchableCredential,
    },
    deserialization_arena,
    extended::{
        data_elements::{
            ActionsDataElement as V1ActionsDataElement,
            ContextSyncSeqNumDataElement as V1ContextSyncSeqNumDataElement,
        },
        serialize::{MicEncryptedSectionEncoder, UnencryptedSectionEncoder},
        V1IdentityToken,
    },
    legacy::{
        self,
        data_elements::actions::{ActionBits, ActionsDataElement as V0ActionsDataElement},
        serialize::LdtEncoder,
        serialize::UnencryptedEncoder,
    },
    ArrayVec, DeserializedAdvertisement,
};
use np_hkdf::v1_salt::ExtendedV1Salt;
use test_helper::*;

/// Calls check_advertisement and returns the [`CheckedAdvertisement`] if successful, or returns a
/// vec of the string representations of the `CheckerError` if failed.
fn check_advertisement_result(
    advertisement: Advertisement,
) -> Result<CheckedAdvertisement, Vec<String>> {
    check_advertisement(advertisement, Ok, |_advertisement, errors| {
        Err(errors.iter().map(|err| err.to_string()).collect())
    })
}

fn expect_invalid_advertisement(advertisement: Advertisement) {
    check_advertisement_result(advertisement).unwrap_err();
}

fn expect_valid_advertisement(advertisement: Advertisement) {
    check_advertisement_result(advertisement).unwrap();
}

fn expect_serialized_public_advertisement(advertisement: Advertisement, expected: Vec<u8>) {
    check_advertisement(
        advertisement,
        |checked_advertisement| {
            let serialized =
                serialize_advertisement::<RustCrypto>(checked_advertisement, std::iter::empty())
                    .expect("Serializing should not fail");
            assert_eq!(serialized.payload(), &expected);
        },
        |_advertisement, errors| {
            panic!("Advertisement to serialize is actually invalid: {errors:?}");
        },
    )
}

#[test]
fn test_invalid_de_type_code() {
    expect_invalid_advertisement(Advertisement::V1 {
        sections: vec![Section {
            salt: None,
            encoding: Encoding::Unencrypted,
            data_elements: vec![DataElement::Generic(GenericDE {
                de_type: 0xFFFFFFFFu32,
                payload: vec![],
            })],
        }],
    })
}

#[test]
fn test_invalid_identity() {
    expect_invalid_advertisement(Advertisement::V0 {
        salt: None,
        encoding: Encoding::Unencrypted,
        data_elements: vec![DataElement::Actions(vec![Action::ActiveUnlock])],
    })
}

#[test]
fn test_invalid_tx_power() {
    expect_invalid_advertisement(Advertisement::V1 {
        sections: vec![Section {
            salt: None,
            encoding: Encoding::Unencrypted,
            data_elements: vec![DataElement::TxPower(-120)],
        }],
    })
}

#[test]
fn test_valid_tx_power() {
    expect_valid_advertisement(Advertisement::V0 {
        salt: None,
        encoding: Encoding::Unencrypted,
        data_elements: vec![DataElement::TxPower(10)],
    })
}

#[test]
fn test_valid_v1_name_filter() {
    expect_valid_advertisement(Advertisement::V1 {
        sections: vec![Section {
            salt: Some(Salt::Random),
            encoding: Encoding::Encrypted(
                Encryption::Mic,
                UserCredential::Name("MyCredential".to_owned()),
            ),
            data_elements: vec![DataElement::ContextSyncSeqNum(2)],
        }],
    })
}

#[test]
fn test_invalid_v1_context_sync_seq_num_value() {
    expect_invalid_advertisement(Advertisement::V1 {
        sections: vec![Section {
            salt: Some(Salt::Random),
            encoding: Encoding::Encrypted(Encryption::Mic, UserCredential::Host),
            data_elements: vec![DataElement::ContextSyncSeqNum(16)],
        }],
    })
}

#[test]
fn test_valid_v1_context_sync_seq_num() {
    expect_valid_advertisement(Advertisement::V1 {
        sections: vec![Section {
            salt: Some(Salt::Random),
            encoding: Encoding::Encrypted(Encryption::Mic, UserCredential::Host),
            data_elements: vec![DataElement::ContextSyncSeqNum(2)],
        }],
    })
}

#[test]
fn test_invalid_v0_context_sync_seq_num_in_de() {
    expect_invalid_advertisement(Advertisement::V0 {
        salt: None,
        encoding: Encoding::Unencrypted,
        data_elements: vec![DataElement::ContextSyncSeqNum(2)],
    })
}

#[test]
fn test_valid_v0_public_advertisement() {
    expect_valid_advertisement(Advertisement::V0 {
        salt: None,
        encoding: Encoding::Unencrypted,
        data_elements: vec![DataElement::TxPower(5)],
    })
}

#[test]
fn test_valid_v1_private_advertisement() {
    expect_valid_advertisement(Advertisement::V1 {
        sections: vec![Section {
            salt: Some(Salt::Random),
            encoding: Encoding::Encrypted(Encryption::Mic, UserCredential::Host),
            data_elements: vec![DataElement::ContextSyncSeqNum(3)],
        }],
    })
}

#[test]
fn test_serialize_v1_plaintext_advertisement() {
    expect_serialized_public_advertisement(
        Advertisement::V1 {
            sections: vec![Section {
                salt: None,
                encoding: Encoding::Unencrypted,
                data_elements: vec![DataElement::TxPower(5)],
            }],
        },
        vec![32, 0, 2, 21, 5],
    )
}

#[test]
fn test_serialize_v0_public_advertisement() {
    expect_serialized_public_advertisement(
        Advertisement::V0 {
            salt: None,
            encoding: Encoding::Unencrypted,
            data_elements: vec![DataElement::TxPower(5)],
        },
        vec![0, 21, 5],
    );
}

#[test]
fn test_serialize_v0_public_actions() {
    expect_serialized_public_advertisement(
        Advertisement::V0 {
            salt: None,
            encoding: Encoding::Unencrypted,
            data_elements: vec![DataElement::Actions(vec![Action::NearbyShare])],
        },
        vec![
            0,          // V0 Header
            0b00100110, // Length 2 Type 6 (Actions)
            0x00, 0b01000000, // actions payload
        ],
    );
}

// TODO tests
// [de]serialize v0 unencrypted with salt
// [de]serialize v1 unencrypted with short salt
// [de]serialize v1 unencrypted with extended salt
// [de]serialize v1 encrypted with mic and short salt

#[test]
fn test_invalid_action_unsupported_identity() {
    expect_invalid_advertisement(Advertisement::V0 {
        salt: None,
        encoding: Encoding::Unencrypted,
        data_elements: vec![DataElement::Actions(vec![Action::ActiveUnlock])],
    })
}

#[test]
fn test_invalid_action_version() {
    expect_invalid_advertisement(Advertisement::V0 {
        salt: None,
        encoding: Encoding::Unencrypted,
        data_elements: vec![DataElement::Actions(vec![Action::TapToTransfer])],
    })
}

#[test]
fn test_v1_actions_too_long() {
    let mut actions = Vec::new();
    for i in 0u8..255u8 {
        actions.push(Action::Generic(i));
    }
    expect_invalid_advertisement(Advertisement::V1 {
        sections: vec![Section {
            salt: Some(Salt::Random),
            encoding: Encoding::Encrypted(Encryption::Mic, UserCredential::Host),
            data_elements: vec![DataElement::Actions(actions)],
        }],
    })
}

fn parse_advertisement_file(file: &str) -> Advertisement {
    let file_path = format!("presence/incubator/np_yaml/resources/test/{file}");
    let file_contents = load_data_file_contents_as_string(&file_path);
    let mut advertisements: Vec<Advertisement> = serde_yaml::from_str(&file_contents).unwrap();
    advertisements.pop().unwrap()
}

#[test]
fn test_invalid_yaml_v0_advertisement() {
    expect_invalid_advertisement(parse_advertisement_file("v0_invalid_advertisement.yaml"));
}

#[test]
fn test_valid_yaml_v1_advertisement() {
    expect_valid_advertisement(parse_advertisement_file("v1_valid_advertisement.yaml"));
}

#[test]
fn test_v0_no_matching_credentials_to_yaml() {
    let adv = DeserializedAdvertisement::V0(
        legacy::V0AdvertisementContents::<EmptyMatchedCredential>::NoMatchingCredentials,
    );
    let err: ConversionToYamlError = Advertisement::try_from(&adv).unwrap_err();
    assert_eq!(err, ConversionToYamlError::NoMatchingCredential);
}

#[test]
fn test_v0_plaintext_to_yaml() {
    let mut adv_builder = legacy::serialize::AdvBuilder::new(UnencryptedEncoder);
    let mut action_bits = ActionBits::default();
    action_bits.set_action(ActionType(9));
    adv_builder.add_data_element(V0ActionsDataElement::from(action_bits)).unwrap();
    let adv_bytes = adv_builder.into_advertisement().unwrap();
    let cred_book = CredentialBookBuilder::<EmptyMatchedCredential>::build_precalculated_owned_book::<
        RustCrypto,
    >(core::iter::empty(), core::iter::empty());
    let arena = deserialization_arena!();
    let adv =
        np_adv::deserialize_advertisement::<_, RustCrypto>(arena, adv_bytes.as_slice(), &cred_book)
            .unwrap();
    assert_eq!(
        Advertisement::try_from(&adv).unwrap(),
        Advertisement::V0 {
            salt: None,
            encoding: Encoding::Unencrypted,
            data_elements: vec![DataElement::Actions(vec![Action::NearbyShare]),],
        }
    );
}

#[test]
fn test_v0_private_to_yaml() {
    let key_seed = [4; 32];
    let salt = V0Salt::from([2, 3]);
    let identity_token = V0IdentityToken::from([3; V0_IDENTITY_TOKEN_LEN]);

    let broadcast_cred = V0BroadcastCredential::new(key_seed, identity_token);

    let mut adv_builder =
        legacy::serialize::AdvBuilder::new(LdtEncoder::<RustCrypto>::new(salt, &broadcast_cred));

    let mut action_bits = ActionBits::default();
    action_bits.set_action(ActionType(9));
    adv_builder.add_data_element(V0ActionsDataElement::from(action_bits)).unwrap();
    let adv_bytes = adv_builder.into_advertisement().unwrap();
    let credential = MatchableCredential {
        discovery_credential: broadcast_cred.derive_discovery_credential::<RustCrypto>(),
        match_data: EmptyMatchedCredential,
    };
    let cred_book = CredentialBookBuilder::<_>::build_precalculated_owned_book::<RustCrypto>(
        core::iter::once(credential),
        core::iter::empty(),
    );
    let arena = deserialization_arena!();
    let adv =
        np_adv::deserialize_advertisement::<_, RustCrypto>(arena, adv_bytes.as_slice(), &cred_book)
            .unwrap();
    assert_eq!(
        Advertisement::try_from(&adv).unwrap(),
        Advertisement::V0 {
            salt: Some(Salt::Specific(vec![2, 3])),
            encoding: Encoding::Encrypted(
                Encryption::Ldt,
                UserCredential::IdentityToken(vec![3; V0_IDENTITY_TOKEN_LEN]),
            ),
            data_elements: vec![DataElement::Actions(vec![Action::NearbyShare])],
        }
    );
}

#[test]
#[ignore]
fn test_v1_plaintext_to_yaml() {
    let mut adv_builder = np_adv::extended::serialize::AdvBuilder::new();
    let mut section_builder = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();
    let mut actions = ArrayVec::new();
    actions.extend_from_slice(&[9u16].map(|v| v.try_into().unwrap()));
    section_builder.add_de(&V1ActionsDataElement::try_from_actions(actions).unwrap()).unwrap(); // Nearby share
    section_builder
        .add_de(&V1ContextSyncSeqNumDataElement::from(ContextSyncSeqNum::try_from(15).unwrap()))
        .unwrap();
    section_builder.add_to_advertisement::<RustCrypto>();
    let adv_bytes = adv_builder.into_advertisement();
    let cred_book = CredentialBookBuilder::<EmptyMatchedCredential>::build_precalculated_owned_book::<
        RustCrypto,
    >(core::iter::empty(), core::iter::empty());
    let arena = deserialization_arena!();
    let adv =
        np_adv::deserialize_advertisement::<_, RustCrypto>(arena, adv_bytes.as_slice(), &cred_book)
            .unwrap();
    assert_eq!(
        Advertisement::try_from(&adv).unwrap(),
        Advertisement::V1 {
            sections: vec![Section {
                salt: None,
                encoding: Encoding::Unencrypted,
                data_elements: vec![
                    DataElement::Actions(vec![Action::NearbyShare]),
                    DataElement::ContextSyncSeqNum(15),
                ],
            }]
        }
    );
}

#[test]
#[ignore]
fn test_v1_private_to_yaml() {
    let key_seed = [4; 32];
    let salt = ExtendedV1Salt::from([2; 16]);
    let identity_token = V1IdentityToken::from([3; 16]);

    let broadcast_cred = V1BroadcastCredential::new(key_seed, identity_token);

    let mut adv_builder = np_adv::extended::serialize::AdvBuilder::new();
    let mut section_builder = adv_builder
        .section_builder(MicEncryptedSectionEncoder::<_>::new_with_salt::<RustCrypto>(
            salt,
            &broadcast_cred,
        ))
        .unwrap();
    let mut actions = ArrayVec::new();
    actions.extend_from_slice(&[9].map(|a| a.try_into().unwrap()));
    section_builder.add_de(&V1ActionsDataElement::try_from_actions(actions).unwrap()).unwrap(); // Nearby share
    section_builder
        .add_de(&V1ContextSyncSeqNumDataElement::from(ContextSyncSeqNum::try_from(15).unwrap()))
        .unwrap();
    section_builder.add_to_advertisement::<RustCrypto>();

    let adv_bytes = adv_builder.into_advertisement();
    let credential = MatchableCredential {
        discovery_credential: broadcast_cred.derive_discovery_credential::<RustCrypto>(),
        match_data: EmptyMatchedCredential,
    };
    let cred_book = CredentialBookBuilder::<_>::build_precalculated_owned_book::<RustCrypto>(
        core::iter::empty(),
        core::iter::once(credential),
    );

    let arena = deserialization_arena!();
    let adv =
        np_adv::deserialize_advertisement::<_, RustCrypto>(arena, adv_bytes.as_slice(), &cred_book)
            .unwrap();
    assert_eq!(
        Advertisement::try_from(&adv).unwrap(),
        Advertisement::V1 {
            sections: vec![Section {
                salt: Some(Salt::Specific(vec![2; 16])),
                encoding: Encoding::Encrypted(
                    Encryption::Mic,
                    UserCredential::IdentityToken(vec![3; 16]),
                ),
                data_elements: vec![
                    DataElement::Actions(vec![Action::NearbyShare]),
                    DataElement::ContextSyncSeqNum(15),
                ],
            }]
        }
    );
}

#[test]
fn test_name_based_identity_resolution() {
    // The actual cryptographic content of all the creds will be the same - we
    // just want to verify that we get name-based matches in the proper ordering.
    let data = np_creds_interchange::BroadcastCredential::V0(
        np_adv::credential::v0::V0BroadcastCredential {
            key_seed: [1u8; 32],
            identity_token: [2u8; 14].into(),
        },
    );
    let broadcast_cred_one = BroadcastCredential {
        data: data.clone(),
        vendor_info: np_creds_interchange::VendorInformation {
            name: "one".to_owned(),
            ..Default::default()
        },
    };
    let broadcast_cred_two = BroadcastCredential {
        data: data.clone(),
        vendor_info: np_creds_interchange::VendorInformation {
            name: "two".to_owned(),
            ..Default::default()
        },
    };
    let broadcast_cred_three = BroadcastCredential {
        data: data.clone(),
        vendor_info: np_creds_interchange::VendorInformation {
            name: "three".to_owned(),
            ..Default::default()
        },
    };
    let broadcast_creds = vec![broadcast_cred_one, broadcast_cred_two, broadcast_cred_three];

    let user_creds = vec![
        UserCredential::Name("two".to_owned()),
        UserCredential::Name("one".to_owned()),
        UserCredential::Name("one".to_owned()),
        UserCredential::Name("two".to_owned()),
        UserCredential::Name("bananas".to_owned()),
        UserCredential::Name("two".to_owned()),
    ];

    let results =
        credential_resolution::try_get_resolutions(&user_creds, broadcast_creds.into_iter());

    assert_eq!(results[0].as_ref().unwrap().vendor_info.name, "two");
    assert_eq!(results[1].as_ref().unwrap().vendor_info.name, "one");
    assert_eq!(results[2].as_ref().unwrap().vendor_info.name, "one");
    assert_eq!(results[3].as_ref().unwrap().vendor_info.name, "two");
    assert!(results[4].is_err());
    assert_eq!(results[5].as_ref().unwrap().vendor_info.name, "two");
}

// TODO: V1 Serialization -> Deserialization section identity consistency tests
// - May require more descriptive match-data (if we want deser to spit out unique names)
//   and probably full, proper support for identity token `UserCredential`s in base64.
