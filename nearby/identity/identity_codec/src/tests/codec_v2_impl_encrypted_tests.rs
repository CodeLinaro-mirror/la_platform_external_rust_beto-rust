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

use crate::{
    api_v2::{CodecV2, ConnectivityConfig, DecodingResult, SectionEncoding},
    codec_impl::CodecImpl,
};
use crypto_provider_default::CryptoProviderImpl;
use identity_manager::types::{DeviceInfo, IdentityProviderConfig};
use identity_manager::{api::IdentityManager, get_identity_manager_with_default_storage};
use identity_provider::fake_provider::FakeIdentityProvider;
use rstest::*;
use std::{collections::HashMap, sync::Arc};
use unified_protocol_common::{ProviderName, VisibilityScope};

struct TestEnv {
    identity_manager: Arc<dyn IdentityManager>,
    codec: CodecImpl<CryptoProviderImpl>,
}

impl TestEnv {
    #[allow(clippy::unwrap_used)]
    async fn new() -> Self {
        let path = storage::get_local_app_data_dir()
            .unwrap()
            .join("Google/Nearby/identity/preferences.json");
        let _ = std::fs::remove_file(path);
        let cred_path = storage::get_local_app_data_dir()
            .unwrap()
            .join("Google/Nearby/identity/credentials.json");
        let _ = std::fs::remove_file(cred_path);

        let identity_manager =
            Arc::new(get_identity_manager_with_default_storage::<CryptoProviderImpl>().unwrap());
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

        let codec = CodecImpl::new(identity_manager.clone());

        assert!(identity_manager
            .update_device_info(DeviceInfo { device_name: "test_device".to_string() })
            .await
            .is_ok());

        Self { identity_manager, codec }
    }
}

async fn register_test_identity_provider(
    provider_name: ProviderName,
    test_env: &mut TestEnv,
) -> Arc<FakeIdentityProvider> {
    let fake_provider = Arc::new(FakeIdentityProvider::new());
    let config = IdentityProviderConfig {
        provider_name: provider_name.clone(),
        visibility_scopes: vec![VisibilityScope::SelfScope, VisibilityScope::Contacts],
    };
    test_env
        .identity_manager
        .register_identity_provider(Box::new((*fake_provider).clone()), config);

    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    let remote_creds = fake_provider.get_local_credentials();
    let remote_creds_vec = remote_creds.values().flat_map(|v| v.clone()).collect::<Vec<_>>();
    fake_provider.inject_remote_credentials(remote_creds_vec).await;
    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
    fake_provider
}

#[fixture]
async fn test_env() -> TestEnv {
    TestEnv::new().await
}

#[rstest]
#[tokio::test]
#[allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
async fn test_v2_self_encode_decode_roundtrip(#[future] test_env: TestEnv) {
    let mut test_env_lock = test_env.await;

    // Register default provider.
    let default_provider = ProviderName::default();
    let _fake_provider =
        register_test_identity_provider(default_provider.clone(), &mut test_env_lock).await;

    // 1. Create V2 encoding request with single visibility scope.
    let mut sections = HashMap::new();
    let mut service_info_map = HashMap::new();

    // Populate service_info_map with service IDs
    let service_id_1 = unified_protocol_common::ServiceId::from_u128(1);
    let service_id_2 = unified_protocol_common::ServiceId::from_u128(2);
    let _ = service_info_map
        .insert(service_id_1, Some(crate::api_v2::ServiceSpecificInfo(vec![1, 2, 3])));
    let _ = service_info_map.insert(service_id_2, None);

    let _ = sections.insert(
        VisibilityScope::SelfScope,
        SectionEncoding::Normal { service_info_map: service_info_map.clone() },
    );

    let connectivity_config =
        ConnectivityConfig { l2cap_coc_psm: Some(1234), wifi_aware_supported: true };

    let codec = &test_env_lock.codec;

    // 3. Encode
    let result = CodecV2::encode(codec, sections, false, connectivity_config);
    assert!(result.is_ok());
    let service_data = result.expect("encoding should succeed");

    // 4. Decode
    let decode_result = CodecV2::decode(codec, service_data.data.as_slice());
    assert!(decode_result.is_ok(), "Decode failed with: {decode_result:?}");
    let decoding_result = decode_result.unwrap();

    // 5. Verify
    match decoding_result {
        DecodingResult::Decoded {
            visibility_scope,
            decoded_device_info,
            connectivity_config: decoded_conn_config,
            service_info: decoded_service_info,
            ..
        } => {
            assert_eq!(decoded_device_info.device_name.raw_device_name(), "test_device");
            assert_eq!(visibility_scope, VisibilityScope::SelfScope);

            // Deeper verification
            assert_eq!(decoded_conn_config, connectivity_config);
            assert_eq!(decoded_service_info.len(), 2);
            assert_eq!(
                decoded_service_info.get(&service_id_1).unwrap(),
                &Some(crate::api_v2::ServiceSpecificInfo(vec![1, 2, 3]))
            );
            assert_eq!(decoded_service_info.get(&service_id_2).unwrap(), &None);
        }
        _ => panic!("Expected Decoded result"),
    }
}

#[rstest]
#[tokio::test]
#[allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]
async fn test_v2_multi_provider_encode_decode_roundtrip(#[future] test_env: TestEnv) {
    let mut test_env_lock = test_env.await;

    // Register default provider and non-default ("new") provider.
    let default_provider = ProviderName::default();
    let _fake_provider_default =
        register_test_identity_provider(default_provider.clone(), &mut test_env_lock).await;
    let new_provider = ProviderName("new_provider".to_string());
    let _fake_provider_new =
        register_test_identity_provider(new_provider.clone(), &mut test_env_lock).await;

    // 1. Create V2 encoding request with multiple visibility scopes.
    let mut sections = HashMap::new();
    let mut service_info_map = HashMap::new();

    let service_id_1 = unified_protocol_common::ServiceId::from_u128(1);
    let _ = service_info_map
        .insert(service_id_1, Some(crate::api_v2::ServiceSpecificInfo(vec![1, 2, 3])));

    let _ = sections.insert(
        VisibilityScope::SelfScope,
        SectionEncoding::Normal { service_info_map: service_info_map.clone() },
    );
    let _ =
        sections.insert(VisibilityScope::Contacts, SectionEncoding::Normal { service_info_map });

    let connectivity_config =
        ConnectivityConfig { l2cap_coc_psm: Some(1234), wifi_aware_supported: true };

    let codec = &test_env_lock.codec;

    // 3. Encode
    let result = CodecV2::encode(codec, sections, false, connectivity_config);
    assert!(result.is_ok());
    let service_data = result.expect("encoding should succeed");

    // 4. Decode
    let decode_result = CodecV2::decode(codec, service_data.data.as_slice());
    assert!(decode_result.is_ok(), "Decode failed with: {decode_result:?}");
    let decoding_result = decode_result.unwrap();

    // 5. Verify
    match decoding_result {
        DecodingResult::Decoded {
            visibility_scope,
            decoded_device_info,
            connectivity_config: decoded_conn_config,
            service_info: decoded_service_info,
            ..
        } => {
            assert_eq!(decoded_device_info.device_name.raw_device_name(), "test_device");
            assert_eq!(visibility_scope, VisibilityScope::SelfScope);

            // Deeper verification
            assert_eq!(decoded_conn_config, connectivity_config);
            assert_eq!(decoded_service_info.len(), 1);
            let service_id_1 = unified_protocol_common::ServiceId::from_u128(1);
            assert_eq!(
                decoded_service_info.get(&service_id_1).unwrap(),
                &Some(crate::api_v2::ServiceSpecificInfo(vec![1, 2, 3]))
            );
        }
        _ => panic!("Expected Decoded result"),
    }
}
