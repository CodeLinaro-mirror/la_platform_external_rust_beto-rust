// Copyright 2023 Google LLC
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

use crypto_provider_rustcrypto::RustCrypto;
use np_adv::{credential::book::CredentialBook, deserialization_arena};

fn deserialize_advertisement_to_yaml<'a, B>(
    payload: &[u8],
    cred_book: &'a B,
) -> np_yaml::parser::Advertisement
where
    B: CredentialBook<'a>,
{
    let arena = deserialization_arena!();
    let deserialized_advertisement =
        np_adv::deserialize_advertisement::<_, RustCrypto>(arena, payload, cred_book)
            .expect("Should be able to deserialize test advertisement");

    np_yaml::parser::Advertisement::try_from(&deserialized_advertisement)
        .expect("Deserialized test advertisement should be formattable as valid YAML")
}

fn test_round_trip_adv(yaml_string: &str) {
    let creds = np_cli_support::credentials::generate_local_credentials::<RustCrypto>();
    let (credential_book, _) = np_cli_support::credentials::get_credential_book_for_credentials::<
        RustCrypto,
    >(creds.clone());
    let broadcast_creds = np_yaml::broadcast_creds_from_interchange_format(creds);

    let loaded_advertisement: np_yaml::parser::Advertisement =
        serde_yaml::from_str(yaml_string).expect("Should be able to load test advertisement");
    let serialized_advertisement = np_yaml::try_serialize_advertisement_print_errors::<RustCrypto>(
        loaded_advertisement.clone(),
        broadcast_creds,
    )
    .expect("Should be able to serialize test advertisement");

    // Now, get the round-tripped YAML adv, and check it against the original
    let round_trip_adv =
        deserialize_advertisement_to_yaml(serialized_advertisement.payload(), &credential_book);

    if !round_trip_adv.possibly_equivalent_if_credentials_unknown(&loaded_advertisement) {
        let actual_yaml = serde_yaml::to_string(&round_trip_adv).unwrap();
        panic!(
            "Expected that this loaded advertisement: {yaml_string} would round-trip to itself, but was instead: {actual_yaml}"
        );
    }
}

#[test]
fn test_round_trip_v0_public_adv() {
    let yaml_string = "!V0 { encoding : !Unencrypted, data_elements: [!TxPower 5] }";
    test_round_trip_adv(yaml_string);
}

#[test]
fn test_round_trip_v0_private_adv() {
    let yaml_string =
        "!V0 { salt : !Random, encoding : !Encrypted [Ldt, Host], data_elements: [!TxPower 5]}";
    test_round_trip_adv(yaml_string);
}

#[test]
fn test_round_trip_v1_mic_adv() {
    let yaml_string = "!V1 { sections : [{encoding : !Encrypted [Mic, Host], salt : !Random, data_elements: [!TxPower 5]}] }";
    test_round_trip_adv(yaml_string);
}
