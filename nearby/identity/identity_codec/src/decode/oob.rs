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

use crate::codec_impl::CodecImpl;
use crate::errors::DecodingWithVisibilityError;
use credential_proto::proto::DeviceIdentityMetaData;
use crypto_provider::CryptoProvider;
use identity_manager::types::IdentityHandle;
use up_adv::v0::data_elements::PublicKeyType;
use up_adv::v0::deserialize::uri_payloads::UriPayloadParseError;
use up_adv::v0::deserialize::UriPayloadAdvParser;

impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C> {
    pub(crate) fn decode_oob_payload_internal(
        &self,
        payload: &str,
    ) -> Result<IdentityHandle, DecodingWithVisibilityError> {
        use base64::Engine as _;

        // 1. Decode base64url
        let payload_bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|_| DecodingWithVisibilityError::InvalidOobFormat)?;

        // 2. Parse payload using specialized URI payload parser
        let parsed_uri_payload =
            UriPayloadAdvParser::parse_payload::<C>(&payload_bytes).map_err(|e| match e {
                UriPayloadParseError::MissingPublicKey => {
                    DecodingWithVisibilityError::MissingPublicKeyDE
                }
                _ => DecodingWithVisibilityError::InvalidOobFormat,
            })?;

        // 3. Enforce exactly 1 public key in V1 OOB payloads
        if parsed_uri_payload.public_keys.public_keys().len() != 1 {
            return Err(DecodingWithVisibilityError::InvalidOobFormat);
        }

        let ed25519_key = parsed_uri_payload
            .public_keys
            .public_keys()
            .iter()
            .find(|&&(key_type, _)| key_type == PublicKeyType::Ed25519)
            .ok_or(DecodingWithVisibilityError::InvalidOobFormat)?;
        let pub_key_bytes: [u8; 32] = ed25519_key
            .1
            .as_slice()
            .try_into()
            .map_err(|_| DecodingWithVisibilityError::InvalidOobFormat)?;

        // 4. Derive temporary credentials & attach peer public key with metadata
        let handle = self
            .identity_manager
            .generate_temp_credentials(None, payload.as_bytes())
            .map_err(|_| DecodingWithVisibilityError::InvalidOobFormat)?;

        let mut metadata = DeviceIdentityMetaData::new();
        if let Some(name) = parsed_uri_payload.device_name {
            metadata.set_device_name(name.to_string());
        }
        if let Some(dtype) = parsed_uri_payload.device_type {
            metadata.set_device_type(credential_proto::device_type_to_proto(dtype));
        }

        self.identity_manager
            .attach_public_key_with_metadata(&handle, &pub_key_bytes, Some(metadata))
            .map_err(|_| DecodingWithVisibilityError::InvalidOobFormat)?;

        Ok(handle)
    }
}
