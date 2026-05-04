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
//
//

#![cfg(any(test, feature = "test-util"))]

use crate::api::DeviceToDeviceInteractionClient;
use crate::fakes::virtual_env::VirtualEnvironment;
use crate::fakes::virtual_mediums::{
    VirtualBleApi, VirtualNetworkApi, VirtualWifiAwareMedium, VirtualWifiDirectMedium,
};
use crate::service_v2::dependencies::{
    create_service_v2, MediumDependencies, ServiceDependenciesV2,
};
use crate::service_v2::BetoCoreServiceV2;
use crate::system_state::MockSystemStateProvider;
use identity_codec::api::MockCodec;
use identity_codec::api_v2::MockCodecV2;
use identity_manager::api::MockIdentityManager;
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::sync::Mutex as AsyncMutex;
use unified_protocol_common::{ProviderName, VisibilityScope};

pub struct DeviceSimulatorV2 {
    pub name: String,
    pub service: Arc<BetoCoreServiceV2>,
    pub client: Arc<dyn DeviceToDeviceInteractionClient>,
    pub ble_api: VirtualBleApi,
    pub wifi_direct: VirtualWifiDirectMedium,
    pub wifi_aware: VirtualWifiAwareMedium,
    pub network_api: Arc<VirtualNetworkApi>,
    pub _screen_state_tx: watch::Sender<crate::system_state::ScreenState>,
}

impl DeviceSimulatorV2 {
    pub async fn new(name: &str, env: Arc<VirtualEnvironment>, local_ip: IpAddr) -> Self {
        #[cfg(not(target_vendor = "apple"))]
        let my_id = {
            let mut addr = [0u8; 6];
            let name_bytes = name.as_bytes();
            for (i, &b) in name_bytes.iter().enumerate() {
                addr[i % 6] ^= b;
            }
            ble::api::identifier::Identifier::new(ble::api::identifier::BleAddress::new(
                addr,
                ble::api::identifier::BleAddressType::Random,
            ))
        };
        #[cfg(target_vendor = "apple")]
        let my_id = ble::api::identifier::Identifier::new(uuid::Uuid::new_v4());

        let ble_api = VirtualBleApi::new(env.clone(), my_id);
        let wifi_direct = VirtualWifiDirectMedium::new(env.clone(), local_ip);
        let wifi_aware = VirtualWifiAwareMedium::new(env.clone(), local_ip);

        let network_api = Arc::new(VirtualNetworkApi::new(env.clone(), local_ip));

        let mut identity_manager = MockIdentityManager::new();

        let name_clone = name.to_string();
        identity_manager.expect_local_device_name().returning(move || name_clone.clone());
        identity_manager.expect_local_device_type().returning(|| crate::api::FormFactor::Phone);
        identity_manager
            .expect_local_device_id()
            .returning(|| identity_manager::types::StableDeviceId::new([0; 16]));
        identity_manager
            .expect_local_broadcast_session_id()
            .returning(|| identity_manager::types::BroadcastSessionId::new([0; 5]));

        let call_count_discovery = Arc::new(std::sync::atomic::AtomicU32::new(0));
        identity_manager.expect_discovery_credentials_changed().returning(move || {
            let count = call_count_discovery.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if count == 0 {
                Ok(())
            } else {
                Err(identity_manager::errors::IdentityManagerError::InvalidDeviceIdLength(0))
            }
        });

        let call_count_broadcast = Arc::new(std::sync::atomic::AtomicU32::new(0));
        identity_manager.expect_broadcast_credentials_changed().returning(move || {
            let count = call_count_broadcast.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if count == 0 {
                Ok(VisibilityScope::Everyone)
            } else {
                Err(identity_manager::errors::IdentityManagerError::InvalidDeviceIdLength(0))
            }
        });

        let _identity_manager_arc = Arc::new(identity_manager);

        // --- Setup Mock Codec V2 ---
        let mut codec_v2 = MockCodecV2::new();

        // Mock Encoding: Include device name and Identifier bytes in dummy bytes
        let my_name = name.to_string();
        let my_id_for_encode = my_id;
        codec_v2.expect_encode().returning(move |_sections, _short, _config| {
            let mut data = vec![0x20, 0x00, 0x00, 0x00, 0x00]; // Padding to make it longer
            data.extend_from_slice(my_name.as_bytes());
            data.push(b'|');
            data.extend_from_slice(&my_id_for_encode.as_bytes());

            Ok(identity_codec::types::AdvertisementServiceData { data })
        });

        codec_v2.expect_encode_wakeup().returning(|_scope, _sid| {
            // Header [0xFE, 0xF1] allows VirtualBleApi to identify this as a wakeup
            let mut data = vec![0xFE, 0xF1, 0x29, 0x00, 0x01];
            data.resize(24, 0); // Pad to 24 bytes
            Ok(vec![identity_codec::types::AdvertisementServiceData { data }])
        });

        // Mock Decoding: Extract name and look up port using embedded identifier
        let env_for_decode = env.clone();
        codec_v2.expect_decode().returning(move |data| {
            use identity_codec::api_v2::ConnectivityConfig;
            use identity_codec::api_v2::DecodedDeviceInfo;
            use identity_codec::api_v2::DecodingResult;
            use identity_codec::types::DeviceUniqueId;
            use identity_manager::types::StableDeviceId;
            use std::collections::{HashMap, HashSet};
            use unified_protocol_common::DeviceName;
            use uuid::Uuid;

            // Handle Wakeup Packet
            if data.starts_with(&[0x29, 0x00, 0x01]) {
                return Ok(DecodingResult::Wakeup {
                    service_id: crate::api::ServiceId::from(Uuid::from_u128(100)),
                    visibility_scope: crate::api::VisibilityScope::Everyone,
                });
            }

            let (remote_name, port) = if data.starts_with(&[0x20, 0x00, 0x00, 0x00, 0x00]) {
                let parts: Vec<&[u8]> = data[5..].split(|&b| b == b'|').collect();
                if parts.len() >= 2 {
                    let name = String::from_utf8_lossy(parts[0]).to_string();
                    let id_bytes = parts[1];

                    let mut port = 1234;
                    if id_bytes.len() == 6 {
                        let mut addr_bytes = [0u8; 6];
                        addr_bytes.copy_from_slice(id_bytes);

                        #[cfg(target_vendor = "apple")]
                        let id = {
                            let mut uuid_bytes = [0u8; 16];
                            uuid_bytes[..6].copy_from_slice(&addr_bytes);
                            ble::api::identifier::Identifier::new(uuid::Uuid::from_bytes(
                                uuid_bytes,
                            ))
                        };

                        #[cfg(not(target_vendor = "apple"))]
                        let id = ble::api::identifier::Identifier::new(
                            ble::api::identifier::BleAddress::new(
                                addr_bytes,
                                ble::api::identifier::BleAddressType::Random,
                            ),
                        );

                        port = env_for_decode.get_ble_l2cap_port_sync(&id).unwrap_or(1234);
                    }
                    (name, port)
                } else {
                    (String::from_utf8_lossy(&data[5..]).to_string(), 1234)
                }
            } else if data.len() > 5 {
                ("Unknown".to_string(), 1234)
            } else {
                ("ShortData".to_string(), 0)
            };

            let mut service_info = HashMap::new();
            // Match all ServiceIds used in the integration tests
            let _ = service_info.insert(crate::api::ServiceId::from(Uuid::from_u128(1)), None);
            let _ = service_info.insert(crate::api::ServiceId::from(Uuid::from_u128(2)), None);
            let _ = service_info.insert(crate::api::ServiceId::from(Uuid::from_u128(100)), None);

            // Derive unique device ID from remote name
            let mut id_bytes = [0u8; 16];
            let name_bytes = remote_name.as_bytes();
            for (i, &b) in name_bytes.iter().enumerate().take(16) {
                id_bytes[i] = b;
            }

            Ok(DecodingResult::Decoded {
                device_unique_id: DeviceUniqueId::Stable(StableDeviceId::new(id_bytes)),
                visibility_scope: crate::api::VisibilityScope::Everyone,
                decoded_device_info: DecodedDeviceInfo {
                    device_name: DeviceName::new(remote_name, false),
                    device_image_url: None,
                    form_factor: crate::api::FormFactor::Phone,
                },
                connectivity_config: ConnectivityConfig {
                    l2cap_coc_psm: Some(port),
                    wifi_aware_supported: false,
                },
                service_info,
                identity_handle: Some(identity_manager::types::IdentityHandle::new(
                    123,
                    ProviderName("com.google".to_string()),
                    VisibilityScope::Contacts,
                )),
                lost_visibilities: HashSet::new(),
                has_undecrypted_sections: false,
            })
        });

        codec_v2.expect_set_active_service_ids().returning(|_| ());
        codec_v2.expect_discovery_credentials_changed().returning(|| {
            Box::pin(async {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                Ok(())
            })
        });
        codec_v2.expect_broadcast_credentials_changed().returning(|| {
            Box::pin(async {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                Ok(VisibilityScope::Everyone)
            })
        });
        codec_v2
            .expect_local_broadcast_session_id()
            .returning(|| identity_manager::types::BroadcastSessionId::new([0; 5]));
        codec_v2.expect_is_decoded_device_valid().returning(|_| true);

        let codec_v2 = Arc::new(codec_v2);

        let (screen_state_tx, screen_state_rx) =
            watch::channel(crate::system_state::ScreenState::Unlocked);
        let mut system_state = MockSystemStateProvider::new();
        system_state.expect_observe_screen_state().return_const(screen_state_rx);
        let system_state_provider = Arc::new(system_state);

        let medium_dependencies = MediumDependencies::new(
            Arc::new(ble_api.clone()),
            None,
            Some(Arc::new(AsyncMutex::new(wifi_direct.clone()))),
            None,
            Some(Arc::new(crate::fakes::virtual_mediums::VirtualWifiMediumUtilities)),
            Some(network_api.clone()),
        );

        let mut mock_codec_v1 = MockCodec::new();
        let my_name_for_session_id = name.to_string();
        mock_codec_v1.expect_local_broadcast_session_id().returning(move || {
            let mut id = [0; 5];
            let bytes = my_name_for_session_id.as_bytes();
            // Use the last 5 bytes to distinguish ResponderA and ResponderB
            let len = bytes.len();
            for i in 0..5 {
                if len > i {
                    id[4 - i] = bytes[len - 1 - i];
                }
            }
            identity_manager::types::BroadcastSessionId::new(id)
        });

        let service = create_service_v2(ServiceDependenciesV2::new_for_testing(
            system_state_provider,
            medium_dependencies,
            codec_v2,
            Arc::new(mock_codec_v1),
        ));

        // Allow background tasks to initialize
        tokio::task::yield_now().await;

        let service = Arc::new(service);
        let client = service.clone();

        Self {
            name: name.to_string(),
            service,
            client,
            ble_api,
            wifi_direct,
            wifi_aware,
            network_api,
            _screen_state_tx: screen_state_tx,
        }
    }
}
