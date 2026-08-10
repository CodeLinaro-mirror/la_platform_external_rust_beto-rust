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

#![allow(missing_docs)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crypto_provider_default::CryptoProviderImpl;
use identity_codec::{
    api::{Codec, ConnectivityConfig, CredentialScope, DecodingResult, SectionEncoding},
    get_codec,
};
use identity_manager::{
    api::IdentityManager,
    get_identity_manager_for_test,
    types::{IdentityProviderConfig, Settings},
};
use identity_provider::fake_provider::FakeIdentityProvider;
use rstest::*;
use serial_test::serial;
use std::{collections::HashMap, sync::Arc};
use unified_protocol_common::{ProviderName, ServiceId, VisibilityScope};

struct TestEnv {
    codec: Arc<dyn Codec>,
    fake_provider: Arc<FakeIdentityProvider>,
}

impl TestEnv {
    async fn new(device_name: &str) -> Self {
        let identity_manager =
            Arc::new(get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

        identity_manager
            .set_settings(Settings {
                device_name: device_name.to_string(),
                device_profile_uri: None,
                max_background_visibility: VisibilityScope::Everyone,
                is_saved_devices_enabled: false,
                is_background_visibility_enabled: true,
            })
            .await
            .unwrap();

        // Register FakeIdentityProvider
        let fake_provider = Arc::new(FakeIdentityProvider::new());
        let config = IdentityProviderConfig {
            provider_name: ProviderName::default(),
            visibility_scopes: vec![VisibilityScope::SelfScope, VisibilityScope::Contacts],
        };
        identity_manager.register_identity_provider(Box::new((*fake_provider).clone()), config);

        tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

        let codec = Arc::new(get_codec::<CryptoProviderImpl>(identity_manager.clone()));

        Self { codec, fake_provider }
    }
}

#[rstest]
#[case::everyone(VisibilityScope::Everyone)]
#[case::contacts(VisibilityScope::Contacts)]
#[case::self_scope(VisibilityScope::SelfScope)]
#[tokio::test]
#[serial]
async fn test_encrypted_v2_encode_decode_all_scopes(#[case] scope: VisibilityScope) {
    let scanner = TestEnv::new("scanner_device").await;
    let broadcaster = TestEnv::new("broadcaster_device").await;

    // Sync broadcaster's local credentials for the specific scope into scanner as remote credentials
    let broadcaster_local_creds = broadcaster.fake_provider.get_local_credentials();
    let creds_to_inject = broadcaster_local_creds.get(&scope).cloned().unwrap_or_default();

    scanner.fake_provider.inject_remote_credentials(creds_to_inject).await;
    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    let mut sections = HashMap::new();
    let service_id = ServiceId::from_u128(12345);
    let mut service_info_map = HashMap::new();
    let _ = service_info_map.insert(service_id, None);

    let _ = sections
        .insert(CredentialScope::Identity(scope), SectionEncoding::Normal { service_info_map });

    let connectivity_config =
        ConnectivityConfig { l2cap_coc_psm: Some(1234), wifi_aware_supported: true };

    // Broadcaster Encodes
    let encode_result = broadcaster.codec.encode(sections, false, connectivity_config);
    assert!(encode_result.is_ok(), "Encoding failed for scope {scope:?}");
    let adv_data = encode_result.unwrap();

    // Scanner Decodes
    let decode_result = scanner.codec.decode(&adv_data.data);
    assert!(decode_result.is_ok(), "Decoding failed for scope {scope:?}");
    let decoding_result = decode_result.unwrap();

    // Verify
    assert!(
        matches!(decoding_result, DecodingResult::Decoded { .. }),
        "Expected Decoded result, got {decoding_result:?}"
    );
    if let DecodingResult::Decoded {
        visibility_scope,
        decoded_device_info,
        connectivity_config: decoded_conn,
        service_info: decoded_service_info,
        ..
    } = decoding_result
    {
        assert_eq!(visibility_scope, scope);
        assert_eq!(decoded_device_info.device_name.raw_device_name(), "broadcaster_device");
        assert_eq!(decoded_conn.l2cap_coc_psm, Some(1234));
        assert!(decoded_conn.wifi_aware_supported);
        assert!(decoded_service_info.contains_key(&service_id));
    }
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_encrypted_v2_self_scope_decrypts_contacts_adv() {
    let scanner = TestEnv::new("scanner_device").await;
    let broadcaster = TestEnv::new("broadcaster_device").await;

    // Sync broadcaster's SelfScope local credentials into scanner as remote credentials
    let broadcaster_local_creds = broadcaster.fake_provider.get_local_credentials();
    let self_creds =
        broadcaster_local_creds.get(&VisibilityScope::SelfScope).cloned().unwrap_or_default();

    scanner.fake_provider.inject_remote_credentials(self_creds).await;
    tokio::time::sleep(tokio::time::Duration::from_millis(200)).await;

    let mut sections = HashMap::new();
    let service_id = ServiceId::from_u128(555666);
    let mut service_info_map = HashMap::new();
    let _ = service_info_map.insert(service_id, None);

    // Broadcaster encodes a Contacts advertisement
    let _ = sections.insert(
        CredentialScope::Identity(VisibilityScope::Contacts),
        SectionEncoding::Normal { service_info_map },
    );

    let connectivity_config =
        ConnectivityConfig { l2cap_coc_psm: Some(999), wifi_aware_supported: true };

    let encode_result = broadcaster.codec.encode(sections, false, connectivity_config);
    assert!(encode_result.is_ok(), "Encoding failed");
    let adv_data = encode_result.unwrap();

    // Scanner Decodes
    let decode_result = scanner.codec.decode(&adv_data.data);
    assert!(decode_result.is_ok(), "Decoding failed");
    let decoding_result = decode_result.unwrap();

    // Verify it is decoded as SelfScope!
    assert!(
        matches!(decoding_result, DecodingResult::Decoded { .. }),
        "Expected Decoded result, got {decoding_result:?}"
    );
    if let DecodingResult::Decoded {
        visibility_scope,
        decoded_device_info,
        connectivity_config: decoded_conn,
        service_info: decoded_service_info,
        ..
    } = decoding_result
    {
        assert_eq!(visibility_scope, VisibilityScope::SelfScope);
        assert_eq!(decoded_device_info.device_name.raw_device_name(), "broadcaster_device");
        assert_eq!(decoded_conn.l2cap_coc_psm, Some(999));
        assert!(decoded_conn.wifi_aware_supported);
        assert!(decoded_service_info.contains_key(&service_id));
    }
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_encrypted_v2_wakeup_everyone_mode_without_credentials() {
    // Create broadcaster without any registered identity providers (no credentials)
    let broadcaster_im = Arc::new(get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
    broadcaster_im
        .set_settings(Settings {
            device_name: "broadcaster_no_creds".to_string(),
            device_profile_uri: None,
            max_background_visibility: VisibilityScope::Everyone,
            is_saved_devices_enabled: false,
            is_background_visibility_enabled: true,
        })
        .await
        .unwrap();
    let broadcaster_codec = Arc::new(get_codec::<CryptoProviderImpl>(broadcaster_im));

    let service_id = ServiceId::from_u128(111222);

    // Everyone mode wakeup should succeed even without credentials
    let encode_result = broadcaster_codec.encode_wakeup(VisibilityScope::Everyone, service_id);
    assert!(
        encode_result.is_ok(),
        "Everyone mode wakeup failed without credentials: {encode_result:?}"
    );
    let adv_list = encode_result.unwrap();
    assert_eq!(adv_list.len(), 1);
    let adv_data = adv_list.first().unwrap();

    // Create scanner also without any credentials
    let scanner_im = Arc::new(get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
    scanner_im
        .set_settings(Settings {
            device_name: "scanner_no_creds".to_string(),
            device_profile_uri: None,
            max_background_visibility: VisibilityScope::Everyone,
            is_saved_devices_enabled: false,
            is_background_visibility_enabled: true,
        })
        .await
        .unwrap();
    let scanner_codec = Arc::new(get_codec::<CryptoProviderImpl>(scanner_im));

    let decode_result = scanner_codec.decode(&adv_data.data);
    assert!(decode_result.is_ok(), "Wakeup decoding failed");
    let decoding_result = decode_result.unwrap();

    assert!(
        matches!(decoding_result, DecodingResult::Wakeup { .. }),
        "Expected Wakeup result, got {decoding_result:?}"
    );
    if let DecodingResult::Wakeup { service_id: decoded_service_id, visibility_scope } =
        decoding_result
    {
        assert_eq!(visibility_scope, VisibilityScope::Everyone);
        assert_eq!(decoded_service_id.as_u128(), service_id.as_u128());
    }
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_encrypted_v2_wakeup_self_scope_without_credentials_fails() {
    let broadcaster_im = Arc::new(get_identity_manager_for_test::<CryptoProviderImpl>().unwrap());
    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
    broadcaster_im
        .set_settings(Settings {
            device_name: "broadcaster_no_creds".to_string(),
            device_profile_uri: None,
            max_background_visibility: VisibilityScope::Everyone,
            is_saved_devices_enabled: false,
            is_background_visibility_enabled: true,
        })
        .await
        .unwrap();
    let broadcaster_codec = Arc::new(get_codec::<CryptoProviderImpl>(broadcaster_im));

    let service_id = ServiceId::from_u128(333444);

    // SelfScope mode wakeup requires credentials, so it must fail
    let encode_result = broadcaster_codec.encode_wakeup(VisibilityScope::SelfScope, service_id);
    assert!(
        encode_result.is_err(),
        "SelfScope mode wakeup unexpectedly succeeded without credentials"
    );
}

#[rstest]
#[tokio::test]
#[serial]
async fn test_decode_captured_adv() {
    let env = TestEnv::new("test_device").await;
    let bytes: [u8; 64] = [
        8, 198, 99, 99, 99, 64, 141, 68, 77, 255, 89, 203, 63, 228, 209, 24, 7, 1, 0, 212, 2, 181,
        6, 121, 204, 57, 162, 73, 103, 66, 98, 106, 237, 106, 108, 28, 168, 131, 173, 150, 189, 90,
        141, 81, 224, 161, 85, 177, 62, 56, 41, 27, 135, 19, 102, 181, 70, 69, 42, 1, 12, 105, 71,
        225,
    ];
    let result = env.codec.decode(&bytes);
    assert!(result.is_ok());
}
