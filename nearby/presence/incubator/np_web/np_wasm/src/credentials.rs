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

use base64::prelude::*;
use crypto_provider_rustcrypto::RustCrypto;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Serializable JSON representation of the `location.nearby.presence.v1.PublicCredential`, returned
/// from API calls to Nearby server and stored in localStorage.
///
/// This should match np_web's NpCredentialJson interface in TypeScript, as it's also used by
/// serde_wasm_bindgen to pass the credentials to Rust.
#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct NpSharedCredentialJson {
    /// The secret (symmetric) identifier used when identifying the ShareTarget's
    /// BLE advertisement.
    ///
    /// Format: Base64 encoded bytes.
    #[serde(rename = "secretId")]
    secret_id: String,
    /// The secret (symmetric) key is used to decrypt the name field of the
    /// ShareTarget's BLE advertisement.
    ///
    /// Format: Base64 encoded bytes.
    #[serde(rename = "secretKey")]
    secret_key: String,
    /// The public key is used to create a secure connection with the ShareTarget.
    ///
    /// Note: This documentation copied from the proto file is probably outdated, since
    /// `ShareTarget` is a Nearby Share concept, not Nearby Presence.
    ///
    /// Format: Base64 encoded bytes. None for V0 credentials.
    #[serde(rename = "publicKey")]
    public_key: Option<String>,
    /// The time that certificate validity begins.
    ///
    /// Format: ISO-8601 encoded timestamp (e.g. "2023-09-12T23:40:35Z").
    #[serde(rename = "startTime")]
    start_time: Option<String>,
    /// The time that certificate validity ends.
    ///
    /// Format: ISO-8601 encoded timestamp (e.g. "2023-09-12T23:40:35Z").
    #[serde(rename = "endTime")]
    end_time: Option<String>,
    /// The encrypted metadata in bytes, contains personal information of the
    /// device/user who created this certificate. Needs to be decrypted into
    /// bytes, and converted back to EncryptedMetadata object to access fields.
    /// Definition of this object see:
    /// location/nearby/presence/proto/contact_certificates.proto
    ///
    /// Format: Base64 encoded bytes.
    #[serde(rename = "encryptedMetadataBytes", default)]
    encrypted_metadata_bytes: String,
    /// The tag for verifying metadata_encryption_key.
    ///
    /// Format: Base64 encoded bytes.
    #[serde(rename = "metadataEncryptionKeyTag")]
    metadata_encryption_key_tag: String,
    /// The trust type, see the comments in the enum TrustType.
    /// Valid values: "TRUST_TYPE_UNSPECIFIED", "TRUST_TYPE_PRIVATE", "TRUST_TYPE_TRUSTED"
    #[serde(rename = "trustType")]
    trust_type: String,
}

impl NpSharedCredentialJson {
    pub(crate) fn try_into_v0_interchange(
        &self,
    ) -> Result<np_creds_interchange::Credential, JsonCredentialDecodeError> {
        let vendor_info = google_np_credential_data_types::CommonCredential::try_from(self)?;
        let vendor_info = np_creds_interchange::VendorInformation::from(&vendor_info);

        let expected_identity_token_hmac: [u8; 32] =
            try_from_base64(&self.metadata_encryption_key_tag)?;
        let key_seed: [u8; 32] = try_from_base64(&self.secret_key)?;

        let data = np_adv::credential::v0::V0DiscoveryCredential {
            key_seed,
            expected_identity_token_hmac,
        };
        let data = np_creds_interchange::DiscoveryCredential::V0(data).into();
        Ok(np_creds_interchange::Credential { data, vendor_info })
    }
}

#[derive(Debug, Error)]
pub enum JsonCredentialDecodeError {
    #[error(transparent)]
    Base64DecodeFailed(#[from] base64::DecodeError),
    #[error(transparent)]
    DateParseFailed(#[from] chrono::ParseError),
    #[error("Invalid format")]
    InvalidFormat,
}

fn try_from_base64<T>(base64_str: &str) -> Result<T, JsonCredentialDecodeError>
where
    T: for<'a> TryFrom<&'a [u8]>,
{
    let bytes = BASE64_STANDARD.decode(base64_str)?;
    T::try_from(&bytes).map_err(|_| JsonCredentialDecodeError::InvalidFormat)
}

impl TryFrom<&NpSharedCredentialJson> for google_np_credential_data_types::CommonCredential {
    type Error = JsonCredentialDecodeError;
    fn try_from(cred: &NpSharedCredentialJson) -> Result<Self, JsonCredentialDecodeError> {
        Ok(google_np_credential_data_types::CommonCredential {
            secret_id: try_from_base64(&cred.secret_id)?,
            encrypted_metadata: BASE64_STANDARD.decode(&cred.encrypted_metadata_bytes)?,
            not_before: if let Some(time) = &cred.start_time {
                chrono::DateTime::parse_from_rfc3339(time)?.into()
            } else {
                chrono::DateTime::<chrono::Utc>::MIN_UTC
            },
            not_after: if let Some(time) = &cred.end_time {
                chrono::DateTime::parse_from_rfc3339(time)?.into()
            } else {
                chrono::DateTime::<chrono::Utc>::MAX_UTC
            },
        })
    }
}

impl From<&google_np_credential_data_types::CommonCredential> for NpSharedCredentialJson {
    fn from(cred: &google_np_credential_data_types::CommonCredential) -> Self {
        Self {
            secret_id: BASE64_STANDARD.encode(cred.secret_id),
            secret_key: "".to_owned(),
            public_key: None,
            start_time: cred.not_before.to_rfc3339().into(),
            end_time: cred.not_after.to_rfc3339().into(),
            encrypted_metadata_bytes: "".to_owned(),
            metadata_encryption_key_tag: "".to_owned(),
            trust_type: String::from("TRUST_TYPE_UNSPECIFIED"),
        }
    }
}

/// Serializable JSON representation of the `location.nearby.presence.v1.PublicCredential`, returned
/// from API calls to Nearby server and stored in localStorage.
///
/// This should match np_web's NpCredentialJson interface in TypeScript, as it's also used by
/// serde_wasm_bindgen to pass the credentials to Rust.
#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct NpLocalCredentialJson {
    shared_credential: NpSharedCredentialJson,
    /// Format: Base64 encoded bytes
    raw_metadata_key: String,
}

impl NpLocalCredentialJson {
    pub(crate) fn for_google_v0(
        broadcast_cred: &google_np_credential_data_types::BroadcastCredential,
    ) -> Self {
        let discovery_cred = broadcast_cred.to_discovery_credential::<RustCrypto>();

        let mut shared_credential: NpSharedCredentialJson =
            (&discovery_cred.google_specific).into();
        shared_credential.secret_key =
            BASE64_STANDARD.encode(discovery_cred.vendor_agnostic.key_seed);
        shared_credential.encrypted_metadata_bytes =
            BASE64_STANDARD.encode(discovery_cred.google_specific.encrypted_metadata);
        shared_credential.metadata_encryption_key_tag = BASE64_STANDARD
            .encode(discovery_cred.vendor_agnostic.v0_crypto.expected_identity_token_hmac);
        let shared_credential = shared_credential;

        let raw_metadata_key =
            BASE64_STANDARD.encode(broadcast_cred.vendor_agnostic.v0_crypto.identity_token);
        Self { shared_credential, raw_metadata_key }
    }
    pub(crate) fn for_google_v1(
        broadcast_cred: &google_np_credential_data_types::BroadcastCredential,
    ) -> Self {
        let discovery_cred = broadcast_cred.to_discovery_credential::<RustCrypto>();

        let mut shared_credential: NpSharedCredentialJson =
            (&discovery_cred.google_specific).into();
        shared_credential.secret_key =
            BASE64_STANDARD.encode(discovery_cred.vendor_agnostic.key_seed);
        shared_credential.encrypted_metadata_bytes =
            BASE64_STANDARD.encode(&discovery_cred.google_specific.encrypted_metadata);
        shared_credential.metadata_encryption_key_tag = BASE64_STANDARD.encode(
            discovery_cred.vendor_agnostic.v1_crypto.expected_mic_extended_salt_identity_token_hmac,
        );
        let shared_credential = shared_credential;

        let raw_metadata_key =
            BASE64_STANDARD.encode(broadcast_cred.vendor_agnostic.v1_crypto.identity_token);
        Self { shared_credential, raw_metadata_key }
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::json;

    use super::NpSharedCredentialJson;

    #[test]
    fn convert_shared_credential_json_to_rust() {
        let json = json!(
            {
                "secretId": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",  // Arbitrary 32-byte ID
                "secretKey": "zNskien8rEKzk0i4lB7Rmh02DnXgmMjBXmscwrYgzTk=",
                "metadataEncryptionKeyTag": "37kKH5sf4o0Yu8ylIkC1zCzLX41SiaPLZOs1QcphS7Q=",
                "trustType": "TRUST_TYPE_PRIVATE"
            }
        );
        let cred_json = NpSharedCredentialJson::deserialize(json).unwrap();
        let cred_rust = cred_json.try_into_v0_interchange().unwrap();
        let cred_rust = cred_rust.data.try_into_discovery().unwrap();
        let cred_rust = cred_rust.into_v0().unwrap();
        // Compare against the constants copied from https://github.com/google/nearby/blob/fb1f01717f5f11f726ac1aaa8b8f35accb51c5ba/presence/implementation/advertisement_decoder_test.cc#L73s
        assert_eq!(
            &cred_rust.key_seed,
            &[
                204, 219, 36, 137, 233, 252, 172, 66, 179, 147, 72, 184, 148, 30, 209, 154, 29, 54,
                14, 117, 224, 152, 200, 193, 94, 107, 28, 194, 182, 32, 205, 57
            ]
        );
        assert_eq!(
            &cred_rust.expected_identity_token_hmac,
            &[
                223, 185, 10, 31, 155, 31, 226, 141, 24, 187, 204, 165, 34, 64, 181, 204, 44, 203,
                95, 141, 82, 137, 163, 203, 100, 235, 53, 65, 202, 97, 75, 180
            ]
        );
    }
}
