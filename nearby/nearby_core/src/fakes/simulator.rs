#![cfg(any(test, feature = "test-util"))]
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

use crate::fakes::medium::FakeMediumManager;
use crate::fakes::protocol::{MockCommunicationProtocolImpl, MockCommunicationProtocolImplCreator};
use crate::service::BetoCoreService;
use crate::BetoCoreClient;
use identity_manager::api::MockIdentityManager;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::watch;

/// A simulator that bundles a BetoCore service instance with its associated mocks.
pub struct DeviceSimulator {
    pub name: String,
    pub service: BetoCoreService,
    pub client: Arc<dyn BetoCoreClient>,
    pub fake_medium: Arc<FakeMediumManager>,
    pub mock_protocol: Arc<MockCommunicationProtocolImpl>,
    pub connection_info_sender: watch::Sender<
        HashMap<crate::discovery::DeviceUniqueId, Vec<crate::medium::ConnectionInfo>>,
    >,
}

impl DeviceSimulator {
    pub fn new(name: &str) -> Self {
        let fake_medium = Arc::new(FakeMediumManager::new());
        let mock_protocol = Arc::new(MockCommunicationProtocolImpl::new());
        crate::fakes::protocol::set_global_mock_state(mock_protocol.shared.clone());

        // Setup minimal mock identity manager
        let mut identity_manager = MockIdentityManager::new();
        let name_clone = name.to_string();
        identity_manager.expect_local_device_name().returning(move || name_clone.clone());
        identity_manager.expect_local_device_type().returning(|| crate::DeviceType::Phone);
        identity_manager
            .expect_local_device_id()
            .returning(|| identity_manager::types::StableDeviceId::new([0; 16]));
        identity_manager
            .expect_local_broadcast_session_id()
            .returning(|| identity_manager::types::BroadcastSessionId::new([0; 5]));
        identity_manager.expect_discovery_credentials_changed().returning(|| Ok(()));
        #[cfg(feature = "encrypted_identity")]
        identity_manager
            .expect_get_private_group_discovery_credential_book()
            .returning(|| Err(identity_manager::errors::CredentialsError::InvalidVisibilityScope));

        let identity_manager = Arc::new(identity_manager);

        let (service, connection_info_sender) =
            BetoCoreService::create_service_for_connection_testing::<
                MockCommunicationProtocolImplCreator,
            >(fake_medium.clone(), identity_manager.clone());

        let client = service.new_client();

        Self {
            name: name.to_string(),
            service,
            client,
            fake_medium,
            mock_protocol,
            connection_info_sender,
        }
    }

    pub fn set_wifi_direct_enabled(&self, enabled: bool) {
        use crate::medium::NetworkType;
        if enabled {
            self.fake_medium.set_available_wifi_mediums(vec![NetworkType::WifiDirect]);
            self.fake_medium.set_available_wifi_frequencies(vec![2412, 5180, 5200]);
        } else {
            self.fake_medium.set_available_wifi_mediums(vec![]);
        }
    }
}
