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
use crate::errors::EncodingWithVisibilityError;
use crypto_provider::CryptoProvider;
use identity_manager::types::IdentityHandle;
use up_adv::v0::data_elements::{
    DeviceInformationDataElement, PublicKeyType, PublicKeysDataElement,
};
use up_adv::v0::serialize::UriPayloadAdvBuilder;

/// Maximum length of a device name in a DeviceInformation Data Element.
/// This is bound by MAX_DE_LEN (127) minus 1 byte for the DE header.
pub const MAX_DEVICE_NAME_LEN: usize = 126;

impl<C: CryptoProvider + Send + Sync + 'static> CodecImpl<C> {
    pub(crate) fn encode_oob_payload_internal(
        &self,
    ) -> Result<(String, IdentityHandle), EncodingWithVisibilityError> {
        use base64::Engine as _;

        // 1. Key Generation
        let (handle, raw_pub_key_bytes) = self
            .identity_manager
            .generate_temp_signing_key_pair()
            .map_err(|_| EncodingWithVisibilityError::SerializationError)?;

        // 2. Create Public Keys DE
        let public_keys_de = PublicKeysDataElement::try_from_typed_keys(&[(
            PublicKeyType::Ed25519,
            &raw_pub_key_bytes,
        )])
        .ok_or(EncodingWithVisibilityError::SerializationError)?;

        // 3. Serialize using specialized URI payload builder, including device info
        let name = self.identity_manager.local_device_name();
        let device_type = self.identity_manager.local_device_type();
        let (name_to_use, name_truncated) =
            up_adv::helpers::truncate_device_name(&name, MAX_DEVICE_NAME_LEN);
        let device_info_de = DeviceInformationDataElement::new(
            device_type,
            name_truncated,
            if name_to_use.is_empty() { None } else { Some(name_to_use) },
        );

        let payload_bytes =
            UriPayloadAdvBuilder::build_payload::<C>(&public_keys_de, Some(&device_info_de))
                .map_err(|_| EncodingWithVisibilityError::SerializationError)?;

        // 4. Base64url-encode
        let payload_str = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&payload_bytes);

        // 5. Temp Credential Derivation
        let derived_handle = self
            .identity_manager
            .generate_temp_credentials(Some(handle), payload_str.as_bytes())
            .map_err(|_| EncodingWithVisibilityError::SerializationError)?;

        Ok((payload_str, derived_handle))
    }
}
