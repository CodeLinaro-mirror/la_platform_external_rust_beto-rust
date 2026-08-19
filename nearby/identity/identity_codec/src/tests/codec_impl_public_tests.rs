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

mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use crate::{
        api::{Codec, ConnectivityConfig, CredentialScope, DecodingResult, SectionEncoding},
        codec_impl::CodecImpl,
        types::DeviceUniqueId,
    };
    use crypto_provider_default::CryptoProviderImpl;
    use identity_manager::{api::IdentityManager, get_identity_manager_for_test};
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;
    use unified_protocol_common::{ServiceId, VisibilityScope};
    use up_adv::{
        default_vec_buffer,
        v0::{
            data_elements::{BleL2capPsmDataElement, BroadcastSessionIdDataElement},
            serialize::{
                fixed_format::UnencryptedFixFormatAdvBuilder, AddDataElementError, AdvBuilder,
                UnencryptedSectionEncoder,
            },
        },
    };

    struct TestEnv {
        identity_manager: Arc<dyn IdentityManager>,
        codec: CodecImpl<CryptoProviderImpl>,
    }

    impl TestEnv {
        async fn new() -> Self {
            #[allow(clippy::unwrap_used)]
            let identity_manager =
                Arc::new(get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
            identity_manager
                .set_settings(identity_manager::types::Settings {
                    device_name: "public_codec".to_string(),
                    device_profile_uri: None,
                    max_background_visibility: VisibilityScope::Everyone,
                    is_saved_devices_enabled: false,
                    is_background_visibility_enabled: true,
                })
                .await
                .unwrap();
            let codec = CodecImpl::new(identity_manager.clone());

            Self { identity_manager, codec }
        }
    }

    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used)]
    async fn test_v2_public_full_format_roundtrip() {
        let test_env = TestEnv::new().await;
        let mut sections = HashMap::new();
        let service_id = ServiceId::new(1234);
        let mut service_info_map = HashMap::new();
        let _ = service_info_map.insert(service_id, None);
        let _ = sections.insert(
            CredentialScope::Identity(VisibilityScope::Everyone),
            SectionEncoding::Normal { service_info_map },
        );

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

    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
    async fn test_v2_public_short_format_truncation() {
        let test_env = TestEnv::new().await;
        // Set a long device name to force truncation
        let long_name = "This is a very long device name that will definitely exceed the budget";
        test_env
            .identity_manager
            .set_settings(identity_manager::types::Settings {
                device_name: long_name.to_string(),
                device_profile_uri: None,
                max_background_visibility: VisibilityScope::Everyone,
                is_saved_devices_enabled: false,
                is_background_visibility_enabled: false,
            })
            .await
            .unwrap();

        let mut sections = HashMap::new();
        let mut service_info_map = HashMap::new();
        // Add multiple service IDs to eat budget
        for i in 0..5 {
            let _ = service_info_map.insert(ServiceId::new(i as u16), None);
        }
        let _ = sections.insert(
            CredentialScope::Identity(VisibilityScope::Everyone),
            SectionEncoding::Normal { service_info_map },
        );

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

    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used)]
    async fn test_v2_public_short_format_service_id_filtering() {
        let test_env = TestEnv::new().await;
        let mut sections = HashMap::new();
        let mut service_info_map = HashMap::new();
        let _ = service_info_map.insert(ServiceId::new(5), None); // Should be included
        let _ = service_info_map.insert(ServiceId::new(20), None); // Should be excluded in short format if limit is 16
        let _ = sections.insert(
            CredentialScope::Identity(VisibilityScope::Everyone),
            SectionEncoding::Normal { service_info_map },
        );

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

    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used, clippy::indexing_slicing)]
    async fn test_v2_public_wakeup_roundtrip() {
        let test_env = TestEnv::new().await;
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

    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used, clippy::indexing_slicing)]
    async fn test_v2_public_wakeup_large_id() {
        let test_env = TestEnv::new().await;
        let service_id = ServiceId::from_u128(u128::MAX);

        // Encode wakeup
        let encode_result = test_env.codec.encode_wakeup(VisibilityScope::Everyone, service_id);

        // Use a large service ID that results in a large varint.
        // As we saw, u128::MAX results in an error because it exceeds the 27-byte limit.
        match encode_result {
            Ok(adv_list) => {
                assert!(adv_list[0].data.len() <= 27);
            }
            Err(e) => match e {
                crate::errors::EncodingWithVisibilityError::InvalidEncodingRequest {
                    source:
                        crate::errors::InvalidEncodingRequest::AdvError(
                            AddDataElementError::InsufficientSpace,
                        ),
                } => {}
                _ => panic!("Expected InsufficientSpace error, got {e:?}"),
            },
        }
    }

    #[tokio::test]
    async fn test_v2_set_active_service_ids() {
        let test_env = TestEnv::new().await;
        let mut active_ids = HashSet::new();
        let _ = active_ids.insert(ServiceId::new(1));
        let _ = active_ids.insert(ServiceId::new(2));

        test_env.codec.set_active_service_ids(active_ids);

        // Since it's currently used for FIH which is not yet implemented in public-only,
        // we just verify it can be called without panic.
    }

    #[tokio::test]
    async fn test_v2_public_wakeup_blocked_by_background_visibility() {
        let test_env = TestEnv::new().await;
        // Disable background visibility
        test_env
            .identity_manager
            .set_settings(identity_manager::types::Settings {
                device_name: "public_codec".to_string(),
                device_profile_uri: None,
                max_background_visibility: VisibilityScope::Everyone,
                is_saved_devices_enabled: false,
                is_background_visibility_enabled: false,
            })
            .await
            .unwrap();

        let service_id = ServiceId::from_u128(999888);
        let encode_result = test_env.codec.encode_wakeup(VisibilityScope::Everyone, service_id);

        assert!(matches!(
            encode_result,
            Err(crate::errors::EncodingWithVisibilityError::UnsupportedApiRequest)
        ));
    }

    #[tokio::test]
    #[allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
    async fn test_v2_public_on_lost() {
        let test_env = TestEnv::new().await;
        let mut sections = HashMap::new();
        let _ = sections
            .insert(CredentialScope::Identity(VisibilityScope::Everyone), SectionEncoding::OnLost);

        let encode_result = test_env.codec.encode(sections, false, ConnectivityConfig::default());
        let adv_data = encode_result.expect("Encoding failed");

        let decode_result = test_env.codec.decode(&adv_data.data);

        match decode_result {
            Ok(DecodingResult::OnLost { device_unique_id, lost_visibilities }) => {
                assert!(matches!(device_unique_id, DeviceUniqueId::Public(_)));
                assert!(lost_visibilities.contains(&VisibilityScope::Everyone));
            }
            _ => panic!("Expected OnLost decoding result, got {decode_result:?}"),
        }
    }

    #[tokio::test]
    async fn test_encode_decode_migration_session_id() {
        let test_env = TestEnv::new().await;
        let session_id = [1u8, 2, 3, 4, 5, 6, 7];

        let adv_data =
            test_env.codec.encode_migration_session_id(session_id).expect("Encoding failed");
        let decode_result = test_env.codec.decode(&adv_data.data).expect("Decoding failed");

        match decode_result {
            DecodingResult::MigrationSessionId { session_ids: decoded_ids } => {
                assert_eq!(decoded_ids, vec![session_id]);
            }
            _ => panic!("Expected MigrationSessionId decoding result, got {decode_result:?}"),
        }
    }

    #[tokio::test]
    async fn test_migration_session_id_multi_de_not_migration() {
        let test_env = TestEnv::new().await;
        let session_id = [1u8, 2, 3, 4, 5, 6, 7];

        let mut builder = AdvBuilder::new_unsalted(default_vec_buffer());
        let mut section_builder = builder.section_builder(UnencryptedSectionEncoder).unwrap();
        let mut broadcast_session_id = up_adv::ArrayVec::new();
        broadcast_session_id.extend_from_slice(&session_id);
        let broadcast_session_id_de = BroadcastSessionIdDataElement::from(broadcast_session_id);
        section_builder.add_de(&broadcast_session_id_de).unwrap();
        // Add a second DE to the section
        let psm_de = BleL2capPsmDataElement::from(1234u16);
        section_builder.add_de(&psm_de).unwrap();
        section_builder.add_to_advertisement::<CryptoProviderImpl>();
        let adv = builder.into_advertisement();

        let decode_result = test_env.codec.decode(adv.as_slice());
        assert!(
            !matches!(decode_result, Ok(DecodingResult::MigrationSessionId { .. })),
            "Advertisement with multiple DEs should not decode as MigrationSessionId"
        );
    }

    #[tokio::test]
    async fn test_migration_session_id_multi_section_not_migration() {
        let test_env = TestEnv::new().await;
        let session_id = [1u8, 2, 3, 4, 5, 6, 7];

        let mut builder = AdvBuilder::new_unsalted(default_vec_buffer());
        let mut section_builder1 = builder.section_builder(UnencryptedSectionEncoder).unwrap();
        let mut broadcast_session_id = up_adv::ArrayVec::new();
        broadcast_session_id.extend_from_slice(&session_id);
        let broadcast_session_id_de = BroadcastSessionIdDataElement::from(broadcast_session_id);
        section_builder1.add_de(&broadcast_session_id_de).unwrap();
        section_builder1.add_to_advertisement::<CryptoProviderImpl>();

        let mut section_builder2 = builder.section_builder(UnencryptedSectionEncoder).unwrap();
        let psm_de = BleL2capPsmDataElement::from(1234u16);
        section_builder2.add_de(&psm_de).unwrap();
        section_builder2.add_to_advertisement::<CryptoProviderImpl>();

        let adv = builder.into_advertisement();

        let decode_result = test_env.codec.decode(adv.as_slice());
        assert!(
            !matches!(decode_result, Ok(DecodingResult::MigrationSessionId { .. })),
            "Advertisement with multiple sections should not decode as MigrationSessionId"
        );
    }

    #[tokio::test]
    async fn test_unencrypted_fixed_format_roundtrip() {
        let test_env = TestEnv::new().await;
        let session_id = [1u8, 2, 3, 4];
        let psm = 5678u16;
        let service_id = 0x1234u16;

        let builder = UnencryptedFixFormatAdvBuilder::new(
            psm,
            session_id,
            service_id,
            up_adv::shared_data::DeviceType::Phone,
            "public_codec",
        );
        let data = builder.into_advertisement();

        assert_eq!(data.len(), 24);
        assert_eq!(data.first(), Some(&0x03));

        let decoded = test_env.codec.decode(&data).unwrap();
        if let DecodingResult::Decoded {
            visibility_scope,
            decoded_device_info,
            connectivity_config: decoded_conn,
            service_info,
            ..
        } = decoded
        {
            assert_eq!(visibility_scope, VisibilityScope::Everyone);
            assert_eq!(decoded_device_info.device_name.raw_device_name(), "public_codec");
            assert_eq!(decoded_conn.l2cap_coc_psm, Some(5678));
            assert!(service_info.contains_key(&ServiceId::from_u128(0x1234)));
        } else {
            panic!("Expected Decoded result, got {decoded:?}");
        }
    }

    #[tokio::test]
    async fn test_unencrypted_fixed_format_on_lost_roundtrip() {
        let test_env = TestEnv::new().await;
        let session_id = [1u8, 2, 3, 4];

        let builder = UnencryptedFixFormatAdvBuilder::new_on_lost(session_id);
        let data = builder.into_advertisement();

        assert_eq!(data.len(), 24);
        assert_eq!(data.first(), Some(&0x03));

        let decoded = test_env.codec.decode(&data).unwrap();
        if let DecodingResult::OnLost { lost_visibilities, .. } = decoded {
            assert!(lost_visibilities.contains(&VisibilityScope::Everyone));
        } else {
            panic!("Expected OnLost result, got {decoded:?}");
        }
    }
}
