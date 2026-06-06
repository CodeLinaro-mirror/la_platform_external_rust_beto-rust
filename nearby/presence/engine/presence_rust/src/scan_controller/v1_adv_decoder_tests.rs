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

use crate::scan_controller::adv_decoder::AdvDecoder;
use crate::scan_controller::discovery_credential::{DiscoveryCredential, DiscoveryCredentialV1};
use crypto_provider::CryptoProvider;
use crypto_provider::CryptoRng;
use crypto_provider_default::CryptoProviderImpl;
use np_adv::credential::matched::{MatchedCredential, MetadataMatchedCredential};
use np_adv::credential::v1::{V1BroadcastCredential, V1};
use np_adv::extended::data_elements::TxPowerDataElement;
use np_adv::extended::serialize::{
    AdvBuilder, EncodedAdvertisement, MicEncryptedSectionEncoder, UnencryptedSectionEncoder,
};
use np_adv::extended::V1IdentityToken;
use np_adv::shared_data::TxPower;
use np_hkdf::DerivedSectionKeys;
use serde::{Deserialize, Serialize};

const TX_POWER: i8 = 6;
const UUID: &str = "378845e1-2616-420d-86f5-674177a7504d";
const NAME: &str = "Alice";
const LOCATION: &str = "Wonderland";

/// Sample of metadata for testing, following the example of "np_adv/tests/example_v1.rs".
#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
struct IdentityMetadataV1 {
    uuid: String,
    display_name: String,
    location: String,
}

impl IdentityMetadataV1 {
    /// Serialize this identity metadata to a JSON byte-string.
    fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&self).expect("serialization should always succeed")
    }
    /// Attempt to deserialize identity metadata from a JSON byte-string.
    fn try_from_bytes(serialized: &[u8]) -> Option<Self> {
        serde_json::from_slice(serialized).ok()
    }
}

fn get_plaintext_adv_v1() -> EncodedAdvertisement {
    let mut adv_builder = AdvBuilder::new();
    let mut section_builder = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();
    section_builder
        .add_de(&TxPowerDataElement::from(TxPower::try_from(TX_POWER).unwrap()))
        .unwrap();
    section_builder.add_to_advertisement::<CryptoProviderImpl>();
    adv_builder.into_advertisement()
}

fn get_encrypted_adv_and_credential() -> (EncodedAdvertisement, DiscoveryCredential) {
    // identity material
    let mut rng = <CryptoProviderImpl as CryptoProvider>::CryptoRng::new();
    let token_array: [u8; 16] = rng.gen();
    let identity_token = V1IdentityToken::from(token_array);
    let key_seed = rng.gen();
    let hkdf = np_hkdf::NpKeySeedHkdf::<CryptoProviderImpl>::new(&key_seed);

    let broadcast_cred = V1BroadcastCredential::new(key_seed, identity_token);

    // prepare advertisement
    let mut adv_builder = AdvBuilder::new();

    let mut section_builder = adv_builder
        .section_builder(MicEncryptedSectionEncoder::new_random_salt::<CryptoProviderImpl>(
            &mut rng,
            &broadcast_cred,
        ))
        .unwrap();
    section_builder
        .add_de(&TxPowerDataElement::from(TxPower::try_from(TX_POWER).unwrap()))
        .unwrap();
    section_builder.add_to_advertisement::<CryptoProviderImpl>();
    let adv = adv_builder.into_advertisement();

    // Prepare DiscoveryCredential.
    let expected_mic_short_salt_identity_token_hmac = hkdf
        .v1_mic_short_salt_keys()
        .identity_token_hmac_key()
        .calculate_hmac::<CryptoProviderImpl>(identity_token.bytes());
    let expected_mic_extended_salt_identity_token_hmac = hkdf
        .v1_mic_extended_salt_keys()
        .identity_token_hmac_key()
        .calculate_hmac::<CryptoProviderImpl>(identity_token.bytes());
    // `sender_metadata` is encrypted and sent over cloud from the broadcaster to discoverer.
    let sender_metadata = IdentityMetadataV1 {
        uuid: UUID.to_string(),
        display_name: NAME.to_string(),
        location: LOCATION.to_string(),
    };
    let encrypted_metadata = MetadataMatchedCredential::<Vec<u8>>::encrypt_from_plaintext::<
        V1,
        CryptoProviderImpl,
    >(&hkdf, identity_token, &sender_metadata.to_bytes())
    .fetch_encrypted_metadata()
    .unwrap();
    let discovery_credential = DiscoveryCredentialV1 {
        key_seed,
        expected_mic_short_salt_identity_token_hmac,
        expected_mic_extended_salt_identity_token_hmac,
        encrypted_metadata,
    };

    (adv, DiscoveryCredential::V1(discovery_credential))
}

#[test]
fn decode_plaintext() {
    let adv_decoder = AdvDecoder::default();
    let discovered_infos = adv_decoder.decode(get_plaintext_adv_v1().as_slice()).unwrap();
    assert_eq!(discovered_infos.len(), 1);
    assert_eq!(discovered_infos[0].tx_power, Some(TX_POWER));
}

#[test]
fn decode_encrypted() {
    let (adv, credential) = get_encrypted_adv_and_credential();
    let mut adv_decoder = AdvDecoder::default();
    adv_decoder.update_credentials(Vec::from([credential]));
    let result = adv_decoder.decode(adv.as_slice()).unwrap();
    assert_eq!(result.len(), 1);
    let info = &result[0];
    assert_eq!(info.tx_power, Some(TX_POWER));
    let decoded_metadata = IdentityMetadataV1::try_from_bytes(&info.decrypted_metadata).unwrap();
    assert_eq!(decoded_metadata.uuid, UUID);
    assert_eq!(decoded_metadata.display_name, NAME);
    assert_eq!(decoded_metadata.location, LOCATION);
}
