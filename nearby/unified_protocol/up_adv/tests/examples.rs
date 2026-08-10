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

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    missing_docs
)]

use crypto_provider::{CryptoProvider, CryptoRng};
use crypto_provider_default::CryptoProviderImpl;
use np_hkdf::DerivedSectionKeys;
use serde::{Deserialize, Serialize};
use up_adv::buffer::{AdvBuffer, StackBuffer, VecBuffer};
use up_adv::credential::matched::{
    EmptyMatchedCredential, MetadataMatchedCredential, WithMatchedCredential,
};
use up_adv::v0::deserialize::{DeserializedSection, Section};
use up_adv::v0::{IdentityToken, ENCODING_UNENCRYPTED};
use up_adv::{default_vec_buffer, stack_buffer};
const TEST_BUFFER_SIZE: usize = 250;
use up_adv::{
    credential::{
        book::CredentialBookBuilder,
        standard::{BroadcastCredential, DiscoveryCredential, Standard},
        MatchableCredential,
    },
    deserialization_arena, deserialize_advertisement,
    shared_data::TxPower,
    v0::{
        data_elements::TxPowerDataElement,
        de_type::HasDEType,
        deserialize::VerificationMode,
        serialize::{AdvBuilder, MicEncryptedSectionEncoder, UnencryptedSectionEncoder},
        UP_ADV_MAX_SECTION_COUNT,
    },
    AdvDeserializationError, AdvDeserializationErrorDetailsHazmat,
};

use up_adv::credential::fixed::{Fixed, FixedBroadcastCredential};
use up_adv::v0::identity_hint::{IdentityHint, IdentityType};
use up_adv::v0::salt::ShortSalt;
use up_adv::v0::serialize::fixed_format::{EncryptedFixFormatAdvBuilder, LdtFixFormatEncoder};
#[test]
fn v1_deser_plaintext_stack_buffer() {
    let ser_buffer = stack_buffer::<TEST_BUFFER_SIZE>();
    let deser_buffer = stack_buffer::<TEST_BUFFER_SIZE>();
    v1_deser_plaintext_generic::<StackBuffer<TEST_BUFFER_SIZE>>(ser_buffer, deser_buffer);
}

#[test]
fn v1_deser_plaintext_vec_buffer() {
    let ser_buffer = default_vec_buffer();
    let deser_buffer = default_vec_buffer();
    v1_deser_plaintext_generic::<VecBuffer>(ser_buffer, deser_buffer);
}

fn v1_deser_plaintext_generic<B: AdvBuffer>(ser_buffer: B, mut deser_buffer: B) {
    let mut adv_builder = AdvBuilder::<B>::new_unsalted(ser_buffer);
    let mut section_builder = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();
    section_builder.add_de(&TxPowerDataElement::from(TxPower::try_from(6).unwrap())).unwrap();
    section_builder.add_to_advertisement::<CryptoProviderImpl>();
    let adv = adv_builder.into_advertisement();

    let cred_book = CredentialBookBuilder::<EmptyMatchedCredential>::build_cached_slice_book::<
        0,
        0,
        CryptoProviderImpl,
    >(&[], &[]);

    let arena = deserialization_arena!(&mut deser_buffer);
    let contents =
        deserialize_advertisement::<_, _, CryptoProviderImpl>(arena, adv.as_slice(), &cred_book)
            .expect("Should be a valid advertisemement")
            .into_standard()
            .expect("Should be Standard");

    assert_eq!(0, contents.invalid_sections_count());

    let sections = contents.sections().collect::<Vec<_>>();

    assert_eq!(1, sections.len());

    let section = match &sections[0] {
        DeserializedSection::Plaintext(s) => s,
        _ => panic!("this is a plaintext adv"),
    };
    let data_elements = section.iter_data_elements().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(1, data_elements.len());

    let de = &data_elements[0];
    assert_eq!(None, de.salt());
    assert_eq!(TxPowerDataElement::DE_TYPE, de.de_type());
    assert_eq!(&[6], de.contents());
}

/// Sample contents for some encrypted identity metadata
/// which consists of a UUID together with a display name
/// and a general location.
#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
struct IdentityMetadata {
    uuid: String,
    display_name: String,
    location: String,
}

impl IdentityMetadata {
    /// Serialize this identity metadata to a json byte-string.
    fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("Identity metadata serialization is infallible")
    }
    /// Attempt to deserialize identity metadata from a json byte-string.
    fn try_from_bytes(serialized: &[u8]) -> Option<Self> {
        serde_json::from_slice(serialized).ok()
    }
}

#[test]
fn v1_deser_ciphertext_stack_buffer() {
    let ser_buffer = stack_buffer::<TEST_BUFFER_SIZE>();
    let deser_buffer = stack_buffer::<TEST_BUFFER_SIZE>();
    v1_deser_ciphertext_generic::<StackBuffer<TEST_BUFFER_SIZE>>(ser_buffer, deser_buffer);
}

#[test]
fn v1_deser_ciphertext_vec_buffer() {
    let ser_buffer = default_vec_buffer();
    let deser_buffer = default_vec_buffer();
    v1_deser_ciphertext_generic::<VecBuffer>(ser_buffer, deser_buffer);
}

fn v1_deser_ciphertext_generic<B: AdvBuffer>(ser_buffer: B, mut deser_buffer: B) {
    // identity material
    let mut rng = <CryptoProviderImpl as CryptoProvider>::CryptoRng::new();
    let token_array: [u8; 16] = rng.gen();
    let identity_token = IdentityToken::from(token_array);
    let key_seed = rng.gen();
    let hkdf = np_hkdf::NpKeySeedHkdf::<CryptoProviderImpl>::new(&key_seed);

    let broadcast_cred = BroadcastCredential::new(
        key_seed,
        identity_token,
        IdentityHint::new(0, IdentityType::None),
    );

    // Serialize and encrypt some identity metadata (sender-side)
    let sender_metadata = IdentityMetadata {
        uuid: "378845e1-2616-420d-86f5-674177a7504d".to_string(),
        display_name: "Alice".to_string(),
        location: "Wonderland".to_string(),
    };
    let sender_metadata_bytes = sender_metadata.to_bytes();
    let encrypted_sender_metadata = MetadataMatchedCredential::<Vec<u8>>::encrypt_from_plaintext::<
        Standard,
        CryptoProviderImpl,
    >(&hkdf, identity_token, &sender_metadata_bytes);

    // prepare advertisement
    let mut adv_builder = AdvBuilder::<B>::new_unsalted(ser_buffer);

    let salt: ShortSalt = rng.gen::<[u8; 2]>().into();
    let mut section_builder = adv_builder
        .section_builder(MicEncryptedSectionEncoder::new_with_salt::<CryptoProviderImpl>(
            salt,
            &broadcast_cred,
        ))
        .unwrap();
    section_builder.add_de(&TxPowerDataElement::from(TxPower::try_from(7).unwrap())).unwrap();
    section_builder.add_to_advertisement::<CryptoProviderImpl>();
    let adv = adv_builder.into_advertisement();
    println!("adv: {adv:?}");

    let discovery_credential = DiscoveryCredential::new(
        key_seed,
        IdentityHint::new(0, IdentityType::None),
        hkdf.v1_mic_short_salt_keys()
            .identity_token_hmac_key()
            .calculate_hmac::<CryptoProviderImpl>(identity_token.bytes()),
        hkdf.v1_mic_extended_salt_keys()
            .identity_token_hmac_key()
            .calculate_hmac::<CryptoProviderImpl>(identity_token.bytes()),
    );

    let credentials: [MatchableCredential<Standard, MetadataMatchedCredential<_>>; 1] =
        [MatchableCredential {
            discovery_credential,
            match_data: encrypted_sender_metadata.clone(),
        }];
    let cred_book = CredentialBookBuilder::build_cached_slice_book::<0, 0, CryptoProviderImpl>(
        &[],
        &credentials,
    );
    let arena = deserialization_arena!(&mut deser_buffer);
    let contents =
        deserialize_advertisement::<_, _, CryptoProviderImpl>(arena, adv.as_slice(), &cred_book)
            .expect("Should be a valid advertisement")
            .into_standard()
            .expect("Should be Standard");

    assert_eq!(0, contents.invalid_sections_count(), "{contents:?}");

    let sections = contents.sections().collect::<Vec<_>>();
    assert_eq!(1, sections.len());

    let matched: &WithMatchedCredential<_, _> = match sections[0] {
        DeserializedSection::Decrypted(d) => d,
        _ => panic!("this is a ciphertext adv"),
    };

    let decrypted_metadata_bytes = matched
        .decrypt_metadata::<CryptoProviderImpl>()
        .expect("Sender metadata should be decryptable");
    let decrypted_metadata = IdentityMetadata::try_from_bytes(&decrypted_metadata_bytes)
        .expect("Sender metadata should be deserializable");
    assert_eq!(sender_metadata, decrypted_metadata);

    let section = matched.contents();

    assert_eq!(VerificationMode::Mic, section.verification_mode());
    assert_eq!(&identity_token, section.identity_token());

    let data_elements = section.iter_data_elements().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(1, data_elements.len());

    let de = &data_elements[0];
    assert_eq!(TxPowerDataElement::DE_TYPE, de.de_type());
    assert_eq!(&[7], de.contents());
}

#[test]
fn v1_deser_no_section() {
    // TODO: we shouldn't allow this invalid advertisement to be serialized
    let mut buffer = stack_buffer::<TEST_BUFFER_SIZE>();
    let adv_builder = AdvBuilder::<StackBuffer<TEST_BUFFER_SIZE>>::new_unsalted(buffer);
    let adv = adv_builder.into_advertisement();
    let cred_book = CredentialBookBuilder::<EmptyMatchedCredential>::build_cached_slice_book::<
        0,
        0,
        CryptoProviderImpl,
    >(&[], &[]);
    let arena = deserialization_arena!(&mut buffer);
    let v1_deserialize_error =
        deserialize_advertisement::<_, _, CryptoProviderImpl>(arena, adv.as_slice(), &cred_book)
            .expect_err(" Expected an error");
    assert_eq!(
        v1_deserialize_error,
        AdvDeserializationError::ParseError {
            details_hazmat: AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError
        }
    );
}

#[test]
fn v1_deser_plaintext_over_max_sections() {
    let mut buffer = stack_buffer::<TEST_BUFFER_SIZE>();
    let mut adv_builder = AdvBuilder::<StackBuffer<TEST_BUFFER_SIZE>>::new_unsalted(buffer);
    for _ in 0..UP_ADV_MAX_SECTION_COUNT {
        let mut section_builder = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();
        section_builder.add_de(&TxPowerDataElement::from(TxPower::try_from(7).unwrap())).unwrap();
        section_builder.add_to_advertisement::<CryptoProviderImpl>();
    }
    let mut adv = adv_builder.into_advertisement().as_slice().to_vec();
    // Push an extra section
    adv.extend_from_slice(
        [
            0x01, // Section header
            ENCODING_UNENCRYPTED.byte_value(),
        ]
        .as_slice(),
    );
    let cred_book = CredentialBookBuilder::<EmptyMatchedCredential>::build_cached_slice_book::<
        0,
        0,
        CryptoProviderImpl,
    >(&[], &[]);
    let arena = deserialization_arena!(&mut buffer);
    assert_eq!(
        deserialize_advertisement::<_, _, CryptoProviderImpl>(arena, adv.as_slice(), &cred_book)
            .unwrap_err(),
        AdvDeserializationError::ParseError {
            details_hazmat: AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError
        }
    );
}

#[test]
fn fixed_deser_ciphertext_stack_buffer() {
    let deser_buffer = stack_buffer::<TEST_BUFFER_SIZE>();
    fixed_deser_ciphertext_generic(deser_buffer);
}

#[test]
fn fixed_deser_ciphertext_vec_buffer() {
    let deser_buffer = default_vec_buffer();
    fixed_deser_ciphertext_generic(deser_buffer);
}

fn fixed_deser_ciphertext_generic<B: AdvBuffer>(mut deser_buffer: B) {
    // identity material
    let mut rng = <CryptoProviderImpl as CryptoProvider>::CryptoRng::new();
    let token_array: [u8; 14] = rng.gen();
    let identity_token = ldt_np_adv::V0IdentityToken::from(token_array);
    let key_seed = rng.gen();
    let hkdf = np_hkdf::NpKeySeedHkdf::<CryptoProviderImpl>::new(&key_seed);

    let broadcast_cred = FixedBroadcastCredential::new(key_seed, identity_token);

    // Serialize and encrypt some identity metadata (sender-side)
    let sender_metadata = IdentityMetadata {
        uuid: "378845e1-2616-420d-86f5-674177a7504d".to_string(),
        display_name: "Alice".to_string(),
        location: "Wonderland".to_string(),
    };
    let sender_metadata_bytes = sender_metadata.to_bytes();
    let encrypted_sender_metadata = MetadataMatchedCredential::<Vec<u8>>::encrypt_from_plaintext::<
        Fixed,
        CryptoProviderImpl,
    >(&hkdf, identity_token, &sender_metadata_bytes);

    // prepare advertisement
    let salt_bytes: [u8; 2] = rng.gen();
    let salt = ldt_np_adv::V0Salt::from(salt_bytes);
    let encoder = LdtFixFormatEncoder::<CryptoProviderImpl>::new(salt, &broadcast_cred);

    let psm = 0x1234;
    let service_id = 0x5678;
    let adv_builder = EncryptedFixFormatAdvBuilder::new(encoder, token_array, psm, service_id);
    let adv = adv_builder.into_advertisement().unwrap();
    println!("fixed adv: {adv:?}");

    let discovery_credential = broadcast_cred.derive_discovery_credential::<CryptoProviderImpl>();

    let credentials: [MatchableCredential<Fixed, MetadataMatchedCredential<_>>; 1] =
        [MatchableCredential {
            discovery_credential,
            match_data: encrypted_sender_metadata.clone(),
        }];
    let cred_book = CredentialBookBuilder::build_cached_slice_book::<0, 0, CryptoProviderImpl>(
        &credentials,
        &[],
    );
    let arena = deserialization_arena!(&mut deser_buffer);
    let contents =
        deserialize_advertisement::<_, _, CryptoProviderImpl>(arena, adv.as_slice(), &cred_book)
            .expect("Should be a valid advertisement")
            .into_encrypted_fixed_format()
            .expect("Should be Fixed Format");

    let matched = contents.matched_credential();

    let decrypted_metadata_bytes = matched
        .decrypt_metadata::<CryptoProviderImpl>()
        .expect("Sender metadata should be decryptable");
    let decrypted_metadata = IdentityMetadata::try_from_bytes(&decrypted_metadata_bytes)
        .expect("Sender metadata should be deserializable");
    assert_eq!(sender_metadata, decrypted_metadata);

    let decrypted = matched.contents();

    assert_eq!(&identity_token, decrypted.identity_token());
    assert_eq!(&salt, decrypted.salt());

    let parsed_payload = decrypted.parse_payload().unwrap();
    assert_eq!(psm, parsed_payload.psm);
    assert_eq!(1, parsed_payload.service_ids.len());
    assert_eq!(service_id, parsed_payload.service_ids[0]);
}

#[test]
fn v0_deser_wakeup_with_fih() {
    let buffer = default_vec_buffer();
    let fih: [u8; 3] = [1, 2, 3];
    let adv_builder = AdvBuilder::new_wakeup_with_fih(buffer, fih);
    let adv = adv_builder.into_advertisement();

    let cred_book = CredentialBookBuilder::<EmptyMatchedCredential>::build_cached_slice_book::<
        0,
        0,
        CryptoProviderImpl,
    >(&[], &[]);

    let mut deser_buffer = default_vec_buffer();
    let arena = deserialization_arena!(&mut deser_buffer);
    let contents =
        deserialize_advertisement::<_, _, CryptoProviderImpl>(arena, adv.as_slice(), &cred_book)
            .expect("Should be a valid advertisement")
            .into_standard()
            .expect("Should be Standard");

    assert_eq!(0, contents.invalid_sections_count());
    assert_eq!(0, contents.sections().count());
    assert!(contents.is_wakeup());
    assert_eq!(Some(fih), contents.fixed_identity_hash());
}
