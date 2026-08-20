// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#[cfg(test)]
mod tests {
    use crate::codec_impl::CodecImpl;
    use crypto_provider_default::CryptoProviderImpl;
    use identity_manager::get_identity_manager_for_test;
    use serial_test::serial;
    use std::sync::Arc;

    use crate::{api::Codec, errors::DecodingWithVisibilityError};
    use base64::Engine as _;
    use identity_manager::api::MockIdentityManager;
    use unified_protocol_common::VisibilityScope;
    use up_adv::v0::data_elements::{PublicKeyType, PublicKeysDataElement};

    #[allow(dead_code, clippy::unwrap_used)]
    fn create_codec() -> CodecImpl<CryptoProviderImpl> {
        let identity_manager =
            Arc::new(get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
        CodecImpl::new(identity_manager)
    }

    #[tokio::test]
    #[serial]
    #[allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
    async fn test_oob_encode_decode_loopback() {
        let broadcaster = create_codec();
        let scanner = create_codec();

        // 1. Test OOB Encoding
        let (encoded_payload, handle) = broadcaster.encode_oob_payload().unwrap();
        assert!(!encoded_payload.is_empty());

        // 2. Test OOB Decoding (asserts Ok(()) on success)
        let decoded_handle = scanner.decode_oob_payload(&encoded_payload).unwrap();
        assert_eq!(decoded_handle.credential_id, handle.credential_id);
    }

    #[tokio::test]
    #[serial]
    #[allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
    async fn test_oob_decode_fails_with_multiple_sections() {
        use up_adv::default_vec_buffer;
        use up_adv::v0::serialize::{AdvBuilder, UnencryptedSectionEncoder};

        let codec = create_codec();

        // 1. Manually construct a V1 advertisement with 2 sections
        let buffer = default_vec_buffer();
        let mut adv_builder = AdvBuilder::new_unsalted(buffer);
        let dummy_pub_key_bytes = [0xAA; 32];

        let public_keys_de = PublicKeysDataElement::try_from_typed_keys(&[(
            PublicKeyType::Ed25519,
            &dummy_pub_key_bytes,
        )])
        .unwrap();

        // Section 1
        let mut section1 = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();
        section1.add_de(&public_keys_de).unwrap();
        section1.add_to_advertisement::<CryptoProviderImpl>();

        // Section 2
        let mut section2 = adv_builder.section_builder(UnencryptedSectionEncoder).unwrap();
        section2.add_de(&public_keys_de).unwrap();
        section2.add_to_advertisement::<CryptoProviderImpl>();

        let serialized_adv = adv_builder.into_advertisement();
        let payload_bytes = serialized_adv.as_slice();
        let encoded_payload =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload_bytes);

        // 2. Try decoding (should fail because OOB payloads must only have 1 section)
        let decode_res = codec.decode_oob_payload(&encoded_payload);
        assert!(matches!(decode_res, Err(DecodingWithVisibilityError::InvalidOobFormat)));
    }

    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
    async fn test_oob_decode_fails_with_multiple_public_keys() {
        let dummy_pub_key_bytes = [0xAA; 32];

        // Creating a DE with duplicate PublicKeyType::Ed25519 should fail construction
        let public_keys_de_opt = PublicKeysDataElement::try_from_typed_keys(&[
            (PublicKeyType::Ed25519, &dummy_pub_key_bytes),
            (PublicKeyType::Ed25519, &dummy_pub_key_bytes),
        ]);
        assert!(public_keys_de_opt.is_none());
    }

    #[tokio::test]
    #[serial]
    #[allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
    async fn test_oob_long_device_name_truncation() {
        let broadcaster = create_codec();

        // 1. Set a very long device name on the broadcaster
        let long_name = "a".repeat(200);
        let settings = identity_manager::types::Settings {
            device_name: long_name.clone(),
            device_profile_uri: None,
            max_background_visibility: VisibilityScope::Everyone,
            is_saved_devices_enabled: false,
            is_background_visibility_enabled: true,
        };
        broadcaster.identity_manager.set_settings(settings).await.unwrap();

        // 2. Encode OOB payload (should succeed now with truncation, instead of failing)
        let (encoded_payload, _handle) = broadcaster.encode_oob_payload().unwrap();
        assert!(!encoded_payload.is_empty());

        // 3. Create a mock scanner to verify the decoded name is truncated
        let mut mock_identity_manager = MockIdentityManager::new();

        let dummy_handle = identity_manager::types::IdentityHandle::new_with_domain(
            1,
            VisibilityScope::Contacts,
            identity_manager::types::CredentialDomain::Temporary,
            false,
        );
        let dummy_handle_clone = dummy_handle.clone();

        let _ = mock_identity_manager
            .expect_generate_temp_credentials()
            .with(mockall::predicate::eq(None), mockall::predicate::always())
            .returning(move |_, _| Ok(dummy_handle_clone.clone()));

        // We expect the name to be truncated to MAX_DEVICE_NAME_LEN bytes
        let expected_name = "a".repeat(crate::encode::MAX_DEVICE_NAME_LEN);
        let _ = mock_identity_manager
            .expect_attach_public_key_with_metadata()
            .withf(move |handle, _pub_key, metadata| {
                handle.credential_id == dummy_handle.credential_id
                    && metadata.as_ref().and_then(|m| {
                        if m.device_name().is_empty() {
                            None
                        } else {
                            m.device_name().to_str().ok()
                        }
                    }) == Some(expected_name.as_str())
            })
            .returning(|_, _, _| Ok(()));

        let scanner = CodecImpl::<CryptoProviderImpl>::new(Arc::new(mock_identity_manager));

        // 4. Decode on the mock scanner (should trigger the expectations)
        let decoded_handle = scanner.decode_oob_payload(&encoded_payload).unwrap();
        assert_eq!(decoded_handle.credential_id, dummy_handle.credential_id);
    }
}
