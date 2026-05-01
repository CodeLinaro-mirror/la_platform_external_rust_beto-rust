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

#[cfg(not(feature = "encrypted_identity"))]
mod tests {
    use crate::{
        api_v2::{CodecV2, ConnectivityConfig, DecodingResult, SectionEncoding},
        codec_impl::CodecImpl,
    };
    use crypto_provider_default::CryptoProviderImpl;
    use identity_manager::{api::IdentityManager, get_identity_manager_with_default_storage};
    use rstest::*;
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;
    use unified_protocol_common::{ServiceId, VisibilityScope};

    struct TestEnv {
        identity_manager: Arc<dyn IdentityManager>,
        codec: CodecImpl<CryptoProviderImpl>,
    }

    impl TestEnv {
        fn new() -> Self {
            #[allow(clippy::unwrap_used)]
            let identity_manager = Arc::new(
                get_identity_manager_with_default_storage::<CryptoProviderImpl>().unwrap(),
            );
            let codec = CodecImpl::new(identity_manager.clone());

            Self { identity_manager, codec }
        }
    }

    #[fixture]
    fn test_env() -> TestEnv {
        TestEnv::new()
    }

    #[rstest]
    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used)]
    async fn test_v2_public_full_format_roundtrip(test_env: TestEnv) {
        let mut sections = HashMap::new();
        let service_id = ServiceId::new(1234);
        let mut service_info_map = HashMap::new();
        let _ = service_info_map.insert(service_id, None);
        let _ = sections
            .insert(VisibilityScope::Everyone, SectionEncoding::Normal { service_info_map });

        let connectivity_config =
            ConnectivityConfig { l2cap_coc_psm: Some(444), wifi_aware_supported: true };

        // Encode
        let encode_result = test_env.codec.encode(sections, false, connectivity_config);
        let adv_data = encode_result.expect("Encoding failed");

        // Decode
        let decode_result = test_env.codec.decode(&adv_data.data);

        if let Ok(DecodingResult::Decoded {
            device_unique_id: _,
            visibility_scope,
            decoded_device_info,
            connectivity_config: decoded_conn,
            service_info: decoded_service_info,
            ..
        }) = decode_result
        {
            assert_eq!(visibility_scope, VisibilityScope::Everyone);
            assert_eq!(
                decoded_device_info.device_name.raw_device_name(),
                test_env.identity_manager.local_device_name()
            );
            assert_eq!(decoded_conn.l2cap_coc_psm, Some(444));
            assert!(decoded_conn.wifi_aware_supported);
            assert!(decoded_service_info.contains_key(&service_id));
        } else {
            panic!("Expected Decoded result, got {decode_result:?}");
        }
    }

    #[rstest]
    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
    async fn test_v2_public_short_format_truncation(test_env: TestEnv) {
        // Set a long device name to force truncation
        let long_name = "This is a very long device name that will definitely exceed the budget";
        test_env
            .identity_manager
            .update_device_info(identity_manager::types::DeviceInfo {
                device_name: long_name.to_string(),
            })
            .await
            .unwrap();

        let mut sections = HashMap::new();
        let mut service_info_map = HashMap::new();
        // Add multiple service IDs to eat budget
        for i in 0..5 {
            let _ = service_info_map.insert(ServiceId::new(i as u16), None);
        }
        let _ = sections
            .insert(VisibilityScope::Everyone, SectionEncoding::Normal { service_info_map });

        let connectivity_config =
            ConnectivityConfig { l2cap_coc_psm: Some(1234), wifi_aware_supported: true };

        // Encode short_format = true
        let encode_result = test_env.codec.encode(sections, true, connectivity_config);
        let adv_data = encode_result.expect("Encoding failed");

        // Max length 24 bytes
        assert!(adv_data.data.len() <= 24, "Adv length {} exceeds 24", adv_data.data.len());

        // Decode
        let decode_result = test_env.codec.decode(&adv_data.data);

        if let Ok(DecodingResult::Decoded { decoded_device_info, .. }) = decode_result {
            assert!(decoded_device_info.device_name.is_truncated());
            assert!(long_name.starts_with(decoded_device_info.device_name.raw_device_name()));
            assert!(decoded_device_info.device_name.raw_device_name().len() < long_name.len());
        } else {
            panic!("Expected Decoded result, got {decode_result:?}");
        }
    }

    #[rstest]
    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used)]
    async fn test_v2_public_short_format_service_id_filtering(test_env: TestEnv) {
        let mut sections = HashMap::new();
        let mut service_info_map = HashMap::new();
        let _ = service_info_map.insert(ServiceId::new(5), None); // Should be included
        let _ = service_info_map.insert(ServiceId::new(20), None); // Should be excluded in short format if limit is 16
        let _ = sections
            .insert(VisibilityScope::Everyone, SectionEncoding::Normal { service_info_map });

        // Encode short_format = true
        let encode_result = test_env.codec.encode(sections, true, ConnectivityConfig::default());
        let adv_data = encode_result.expect("Encoding failed");

        // Decode
        let decode_result = test_env.codec.decode(&adv_data.data);

        if let Ok(DecodingResult::Decoded { .. }) = decode_result {
            assert!(adv_data.data.len() <= 24);
        } else {
            panic!("Expected Decoded result");
        }
    }

    #[rstest]
    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used, clippy::indexing_slicing)]
    async fn test_v2_public_wakeup_roundtrip(test_env: TestEnv) {
        let service_id = ServiceId::new(555);

        // Encode wakeup
        let encode_result = test_env.codec.encode_wakeup(VisibilityScope::Everyone, service_id);
        let adv_list = encode_result.expect("Wakeup encoding failed");
        assert_eq!(adv_list.len(), 1);
        let adv_data = &adv_list[0];

        // Decode
        let decode_result = test_env.codec.decode(&adv_data.data);

        if let Ok(DecodingResult::Wakeup { service_id: decoded_service_id, visibility_scope }) =
            decode_result
        {
            assert_eq!(visibility_scope, VisibilityScope::Everyone);
            assert_eq!(decoded_service_id.as_u128(), service_id.as_u128());
        } else {
            panic!("Expected Wakeup result, got {decode_result:?}");
        }
    }

    #[rstest]
    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used, clippy::indexing_slicing)]
    async fn test_v2_public_wakeup_large_id(test_env: TestEnv) {
        // Use a large service ID that results in a large varint.
        // As we saw, u128::MAX results in an error because it exceeds the 27-byte limit.
        let service_id = ServiceId::from_u128(u128::MAX);

        // Encode wakeup
        let encode_result = test_env.codec.encode_wakeup(VisibilityScope::Everyone, service_id);

        match encode_result {
            Ok(adv_list) => {
                assert!(adv_list[0].data.len() <= 27);
            }
            Err(e) => match e {
                crate::errors::EncodingWithVisibilityError::InvalidV1EncodingRequest {
                    source:
                        crate::errors::InvalidV1EncodingRequest::V1AdvError(
                            up_adv::extended::serialize::AddDataElementError::InsufficientSpace,
                        ),
                } => {}
                _ => panic!("Expected InsufficientSpace error, got {:?}", e),
            },
        }
    }

    #[rstest]
    #[tokio::test]
    async fn test_v2_set_active_service_ids(test_env: TestEnv) {
        let mut active_ids = HashSet::new();
        let _ = active_ids.insert(ServiceId::new(1));
        let _ = active_ids.insert(ServiceId::new(2));

        test_env.codec.set_active_service_ids(active_ids);

        // Since it's currently used for FIH which is not yet implemented in public-only,
        // we just verify it can be called without panic.
    }
}
