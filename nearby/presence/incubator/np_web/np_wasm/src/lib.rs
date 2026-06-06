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

mod alert_panic_hook;
mod credentials;

use crypto_provider::{CryptoProvider, CryptoRng};
use crypto_provider_rustcrypto::RustCrypto;
use log::info;
use np_adv::{deserialization_arena, AdvDeserializationError};
use np_yaml::parser::Advertisement;
use serde::Serialize;
use serde_json::json;
use wasm_bindgen::prelude::*;

use crate::credentials::{NpLocalCredentialJson, NpSharedCredentialJson};

#[wasm_bindgen]
pub fn init_log() {
    console_log::init_with_level(log::Level::Trace).expect("error initializing log");
    console_error_panic_hook::set_once();
    alert_panic_hook::set_once();
    info!("Console logger initialized");
}
#[wasm_bindgen]
pub struct NpWasm {
    credentials: std::sync::Mutex<np_creds_interchange::Credentials>,
}

#[wasm_bindgen]
impl NpWasm {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        // Generate some credentials which have appropriately-set additional vendor info fields.
        let mut credentials =
            np_cli_support::credentials::generate_local_credentials::<RustCrypto>();

        let mut rng = <RustCrypto as CryptoProvider>::CryptoRng::new();
        let now = chrono::Utc::now();
        let credential_validity_duration = chrono::TimeDelta::try_days(5).unwrap();

        let vendor_info = google_np_credential_data_types::CommonCredential {
            secret_id: rng.gen(),
            encrypted_metadata: vec![],
            not_before: now,
            not_after: now + credential_validity_duration,
        };
        let vendor_info: np_creds_interchange::VendorInformation = (&vendor_info).into();
        for credential in credentials.cred_list.iter_mut() {
            credential.vendor_info = vendor_info.clone();
        }
        let credentials = std::sync::Mutex::new(credentials);
        NpWasm { credentials }
    }

    fn get_credentials_snapshot(&self) -> np_creds_interchange::Credentials {
        let credentials_guard = self.credentials.lock().unwrap();
        credentials_guard.clone()
    }

    fn add_credentials(&self, creds: impl Iterator<Item = np_creds_interchange::Credential>) {
        let mut credentials_guard = self.credentials.lock().unwrap();
        credentials_guard.cred_list.extend(creds);
    }

    pub fn get_local_credentials(&self) -> Result<Vec<JsValue>, JsError> {
        let mut result = Vec::new();
        for credential in self.get_credentials_snapshot().cred_list.into_iter() {
            let google_credential =
                google_np_credential_data_types::Credential::try_from(credential);
            if let Ok(google_np_credential_data_types::Credential::Broadcast(
                broadcast_credential,
            )) = google_credential
            {
                let v0_cred_json = NpLocalCredentialJson::for_google_v0(&broadcast_credential);
                let v1_cred_json = NpLocalCredentialJson::for_google_v1(&broadcast_credential);
                let v0_cred_json = serde_wasm_bindgen::to_value(&v0_cred_json).unwrap();
                let v1_cred_json = serde_wasm_bindgen::to_value(&v1_cred_json).unwrap();
                result.push(v0_cred_json);
                result.push(v1_cred_json);
            }
        }
        Ok(result)
    }

    pub fn save_shared_credentials(&self, js_credentials: Vec<JsValue>) -> Result<(), JsError> {
        // TODO: Only saves V0 creds for now, and it's heccin' awkward, since
        // this means that the credential list winds up getting a combination of
        // bona-fide Google credentials and kinda sus V0-only credentials.
        let credentials = js_credentials
            .into_iter()
            .map(|val| serde_wasm_bindgen::from_value(val).unwrap())
            .map(|cred: NpSharedCredentialJson| cred.try_into_v0_interchange())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| JsError::new("JSON credential decode failed"))?;
        self.add_credentials(credentials.into_iter());
        Ok(())
    }

    pub fn yaml_to_advertisement_debug_string(&self, yaml: &str) -> Result<String, JsError> {
        let advertisements: Vec<Advertisement> = serde_yaml::from_str(yaml)?;
        let [adv] = <[Advertisement; 1]>::try_from(advertisements)
            .map_err(|_| JsError::new("YAML should have exactly one advertisement"))?;
        Ok(format!("{adv:#?}"))
    }

    pub fn yaml_to_advertisement_bytes(
        &self,
        yaml: &str,
    ) -> Result<Vec<u8>, wasm_bindgen::JsError> {
        let credentials =
            np_yaml::broadcast_creds_from_interchange_format(self.get_credentials_snapshot());
        let advertisements: Vec<Advertisement> = serde_yaml::from_str(yaml)?;
        let [adv] = <[Advertisement; 1]>::try_from(advertisements)
            .map_err(|_| JsError::new("YAML should have exactly one advertisement"))?;
        let serialized_adv = np_yaml::try_serialize_advertisement::<RustCrypto>(adv, credentials)
            .map_err(|e| JsError::new(&format!("{e}")))?;
        Ok(serialized_adv.into_payload().to_vec())
    }

    pub fn adv_bytes_to_debug_string(&self, bytes: Vec<u8>) -> Result<String, JsError> {
        let credentials = self.get_credentials_snapshot();
        let (cred_book, _) = np_cli_support::credentials::get_credential_book_for_credentials::<
            RustCrypto,
        >(credentials);
        let arena = deserialization_arena!();
        let deserialized_adv =
            np_adv::deserialize_advertisement::<_, RustCrypto>(arena, &bytes, &cred_book)
                .map_err(|e| JsError::new(&e.to_string_with_hazmat()))?;
        Ok(format!("{deserialized_adv:#?}"))
    }

    pub fn adv_bytes_to_yaml(&self, bytes: Vec<u8>) -> Result<String, JsError> {
        let credentials = self.get_credentials_snapshot();
        let (cred_book, _) = np_cli_support::credentials::get_credential_book_for_credentials::<
            RustCrypto,
        >(credentials);
        let arena = deserialization_arena!();
        let deserialized_adv =
            np_adv::deserialize_advertisement::<_, RustCrypto>(arena, &bytes, &cred_book)
                .map_err(|e| JsError::new(&e.to_string_with_hazmat()))?;
        let yaml_adv = np_yaml::parser::Advertisement::try_from(&deserialized_adv)?;
        Ok(serde_yaml::to_string(&[yaml_adv])?)
    }

    pub fn build_info() -> JsValue {
        json!({
            "timestamp": env!("VERGEN_BUILD_TIMESTAMP"),
            "commit": env!("VERGEN_GIT_SHA"),
        })
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .unwrap_throw()
    }
}

trait ErrorWithHazmat {
    fn to_string_with_hazmat(&self) -> String;
}

impl ErrorWithHazmat for AdvDeserializationError {
    fn to_string_with_hazmat(&self) -> String {
        match self {
            AdvDeserializationError::VersionHeaderParseError => {
                String::from("The advertisement header could not be parsed")
            }
            AdvDeserializationError::ParseError { details_hazmat } => match details_hazmat {
                np_adv::AdvDeserializationErrorDetailsHazmat::AdvertisementDeserializeError => {
                    String::from("Parsing the overall advertisement or DE structure failed")
                }
                np_adv::AdvDeserializationErrorDetailsHazmat::V0DataElementDeserializeError(
                    data_element_error,
                ) => {
                    format!("Deserializing DE contents failed: {data_element_error:?}")
                }
                np_adv::AdvDeserializationErrorDetailsHazmat::NoPublicDataElements => {
                    String::from("Non-identity DE contents must not be empty")
                }
            },
        }
    }
}

impl Default for NpWasm {
    fn default() -> Self {
        Self::new()
    }
}
