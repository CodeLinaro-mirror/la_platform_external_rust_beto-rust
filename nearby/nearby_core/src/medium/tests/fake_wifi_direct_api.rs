// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

//! Fake implementation of the WifiDirectMedium trait for testing.

use async_trait::async_trait;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

// Adjusted imports to use the wifi_direct crate
use ::wifi_direct::{
    WifiDirectClientNetworkInfo, WifiDirectError, WifiDirectGroupConfig,
    WifiDirectGroupCreateResult, WifiDirectGroupJoinRequest, WifiDirectGroupToken,
    WifiDirectMedium,
};

#[derive(Clone, Debug)]
struct FakeWifiDirectMediumState {
    create_group_result: Result<WifiDirectGroupCreateResult, WifiDirectError>,
    connect_to_group_result: Result<WifiDirectClientNetworkInfo, WifiDirectError>,
    remove_group_result: Result<(), WifiDirectError>,
    last_create_group_config: Option<WifiDirectGroupConfig>,
    last_connect_group: Option<WifiDirectGroupJoinRequest>,
    wait_for_cancellation: bool,
    last_cancellation_token: Option<CancellationToken>,
    remove_group_called: bool,
}

impl Default for FakeWifiDirectMediumState {
    fn default() -> Self {
        FakeWifiDirectMediumState {
            create_group_result: Ok(dummy_group()),
            connect_to_group_result: Ok(dummy_client_network_info()),
            remove_group_result: Ok(()),
            last_create_group_config: None,
            last_connect_group: None,
            wait_for_cancellation: false,
            last_cancellation_token: None,
            remove_group_called: false,
        }
    }
}

/// A fake implementation of `WifiDirectMedium` for testing purposes.
#[derive(Clone, Debug, Default)]
pub struct FakeWifiDirectMedium {
    state: Arc<Mutex<FakeWifiDirectMediumState>>,
}

impl FakeWifiDirectMedium {
    pub fn new() -> Self {
        Default::default()
    }

    /// Sets the result to be returned by `create_group`.
    pub fn set_create_group_result(
        &self,
        result: Result<WifiDirectGroupCreateResult, WifiDirectError>,
    ) {
        self.state.lock().unwrap().create_group_result = result;
    }

    /// Sets the result to be returned by `connect_to_group`.
    pub fn set_connect_to_group_result(
        &self,
        result: Result<WifiDirectClientNetworkInfo, WifiDirectError>,
    ) {
        self.state.lock().unwrap().connect_to_group_result = result;
    }

    /// Sets the result to be returned by `remove_group`.
    pub fn set_remove_group_result(&self, result: Result<(), WifiDirectError>) {
        self.state.lock().unwrap().remove_group_result = result;
    }

    /// Gets the last config passed to `create_group`.
    pub fn get_last_create_group_config(&self) -> Option<WifiDirectGroupConfig> {
        self.state.lock().unwrap().last_create_group_config.take()
    }

    /// Gets the last group passed to `connect_to_group`.
    pub fn get_last_connect_group(&self) -> Option<WifiDirectGroupJoinRequest> {
        self.state.lock().unwrap().last_connect_group.take()
    }

    /// Sets whether create_group and connect_to_group should wait for cancellation.
    pub fn set_wait_for_cancellation(&self, wait: bool) {
        self.state.lock().unwrap().wait_for_cancellation = wait;
    }

    /// Gets the last cancellation token passed.
    pub fn get_last_cancellation_token(&self) -> Option<CancellationToken> {
        self.state.lock().unwrap().last_cancellation_token.clone()
    }

    /// Returns whether remove_group was called.
    pub fn is_remove_group_called(&self) -> bool {
        self.state.lock().unwrap().remove_group_called
    }
}

#[async_trait]
impl WifiDirectMedium for FakeWifiDirectMedium {
    async fn create_group(
        &mut self,
        config: WifiDirectGroupConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectGroupCreateResult, WifiDirectError> {
        let (wait, res) = {
            let mut state = self.state.lock().unwrap();
            state.last_create_group_config = Some(config);
            state.last_cancellation_token = Some(cancellation_token.clone());
            (state.wait_for_cancellation, state.create_group_result.clone())
        };
        if wait {
            cancellation_token.cancelled().await;
        }
        res
    }

    async fn connect_to_group(
        &mut self,
        group: WifiDirectGroupJoinRequest,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectClientNetworkInfo, WifiDirectError> {
        let (wait, res) = {
            let mut state = self.state.lock().unwrap();
            state.last_connect_group = Some(group);
            state.last_cancellation_token = Some(cancellation_token.clone());
            (state.wait_for_cancellation, state.connect_to_group_result.clone())
        };
        if wait {
            cancellation_token.cancelled().await;
        }
        res
    }

    async fn remove_group(
        &mut self,
        _group_token: WifiDirectGroupToken,
    ) -> Result<(), WifiDirectError> {
        let mut state = self.state.lock().unwrap();
        state.remove_group_called = true;
        state.remove_group_result.clone()
    }
}

// Helper for creating dummy WifiDirectGroupConfig
pub fn dummy_config() -> WifiDirectGroupConfig {
    WifiDirectGroupConfig {
        ssid: "DIRECT-xx-TestSSID".to_string(),
        passphrase: "TestPassphrase".to_string(),
        channel: None,
    }
}

// Helper for creating dummy WifiDirectGroup
pub fn dummy_group() -> WifiDirectGroupCreateResult {
    WifiDirectGroupCreateResult {
        ssid: "DIRECT-xx-TestSSID".to_string(),
        passphrase: "TestPassphrase".to_string(),
        frequency_mhz: 2412,
        owner_ip_addr: IpAddr::V4(Ipv4Addr::new(192, 168, 49, 1)),
        group_token: WifiDirectGroupToken(12345),
        scope_id: 0,
        local_device_name: None,
    }
}

// Helper for creating dummy WifiDirectClientNetworkInfo
pub fn dummy_client_network_info() -> WifiDirectClientNetworkInfo {
    WifiDirectClientNetworkInfo {
        interface_name: "p2p-wlan0-0".to_string(),
        interface_ip_addr: IpAddr::V4(Ipv4Addr::new(192, 168, 49, 2)),
        group_token: WifiDirectGroupToken(12345),
        scope_id: 0,
    }
}
