// Copyright 2026 Google LLC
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

//! Fake implementation of the WifiMediumUtilities trait for testing.

use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use wifi_utilities::{WifiInfraInfo, WifiMediumUtilities, WifiOperationMode, WifiUtilityError};

#[derive(Clone, Debug)]
struct FakeWifiMediumUtilitiesState {
    wifi_enabled: bool,
    p2p_supported: bool,
    aware_supported: bool,
    available_frequencies: HashMap<WifiOperationMode, Result<Vec<u32>, WifiUtilityError>>,
    connected_ap_frequency: Result<Option<u32>, WifiUtilityError>,
    connected_ap_ssid: Result<Option<String>, WifiUtilityError>,
    scan_frequencies: Result<HashMap<u32, u32>, WifiUtilityError>,
}

impl Default for FakeWifiMediumUtilitiesState {
    fn default() -> Self {
        let mut available_frequencies = HashMap::new();
        let default_freqs = vec![2412, 2437, 2462, 5180, 5200, 5220, 5240];
        let _ = available_frequencies
            .insert(WifiOperationMode::WifiDirectGroupClient, Ok(default_freqs.clone()));
        let _ = available_frequencies
            .insert(WifiOperationMode::WifiDirectGroupOwner, Ok(default_freqs.clone()));
        let _ = available_frequencies.insert(WifiOperationMode::WifiAware, Ok(default_freqs));

        let scan_frequencies = HashMap::new();

        FakeWifiMediumUtilitiesState {
            wifi_enabled: true,
            p2p_supported: true,
            aware_supported: true,
            available_frequencies,
            connected_ap_frequency: Ok(Some(5240)),
            connected_ap_ssid: Ok(None),
            scan_frequencies: Ok(scan_frequencies),
        }
    }
}

/// A fake implementation of `WifiMediumUtilities` for testing purposes.
#[derive(Clone, Debug, Default)]
pub struct FakeWifiMediumUtilities {
    state: Arc<Mutex<FakeWifiMediumUtilitiesState>>,
}

impl FakeWifiMediumUtilities {
    pub fn new() -> Self {
        Default::default()
    }

    /// Sets whether Wi-Fi is enabled.
    pub fn set_wifi_enabled(&self, enabled: bool) {
        self.state.lock().unwrap().wifi_enabled = enabled;
    }

    /// Sets whether P2P is supported.
    pub fn set_p2p_supported(&self, supported: bool) {
        self.state.lock().unwrap().p2p_supported = supported;
    }

    /// Sets whether Aware is supported.
    pub fn set_aware_supported(&self, supported: bool) {
        self.state.lock().unwrap().aware_supported = supported;
    }

    /// Sets the available frequencies for a given operation mode.
    pub fn set_available_frequencies(
        &self,
        operation_mode: WifiOperationMode,
        frequencies: Result<Vec<u32>, WifiUtilityError>,
    ) {
        let _ =
            self.state.lock().unwrap().available_frequencies.insert(operation_mode, frequencies);
    }

    /// Sets the connected AP frequency.
    pub fn set_connected_ap_frequency(&self, frequency: Result<Option<u32>, WifiUtilityError>) {
        self.state.lock().unwrap().connected_ap_frequency = frequency;
    }

    /// Sets the scan frequencies.
    pub fn set_scan_frequencies(
        &self,
        scan_frequencies: Result<HashMap<u32, u32>, WifiUtilityError>,
    ) {
        self.state.lock().unwrap().scan_frequencies = scan_frequencies;
    }
}

#[async_trait]
impl WifiMediumUtilities for FakeWifiMediumUtilities {
    fn is_wifi_enabled(&self) -> bool {
        self.state.lock().unwrap().wifi_enabled
    }

    async fn is_p2p_supported(&self) -> bool {
        self.state.lock().unwrap().p2p_supported
    }

    async fn is_aware_supported(&self) -> bool {
        self.state.lock().unwrap().aware_supported
    }

    fn get_available_frequencies(
        &self,
        operation_mode: WifiOperationMode,
    ) -> Result<Vec<u32>, WifiUtilityError> {
        self.state
            .lock()
            .unwrap()
            .available_frequencies
            .get(&operation_mode)
            .cloned()
            .unwrap_or(Err(WifiUtilityError::NotAvailable))
    }

    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, WifiUtilityError> {
        self.state.lock().unwrap().connected_ap_frequency.clone()
    }

    fn get_connected_ap_ssid(&self) -> Result<Option<String>, WifiUtilityError> {
        self.state.lock().unwrap().connected_ap_ssid.clone()
    }

    fn get_wifi_infra_info_receiver(&self) -> tokio::sync::watch::Receiver<Option<WifiInfraInfo>> {
        let (_, rx) = tokio::sync::watch::channel(None);
        rx
    }

    fn get_scan_frequencies(&self) -> Result<HashMap<u32, u32>, WifiUtilityError> {
        self.state.lock().unwrap().scan_frequencies.clone()
    }
}
