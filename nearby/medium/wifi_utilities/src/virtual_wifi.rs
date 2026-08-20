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
// limitations under the License.

use crate::{WifiInfraInfo, WifiMediumUtilities, WifiOperationMode, WifiUtilityError};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

#[derive(Debug)]
struct VirtualWifiUtilitiesState {
    wifi_enabled: bool,
    p2p_supported: bool,
    aware_supported: bool,
    available_frequencies: HashMap<WifiOperationMode, Vec<u32>>,
    scan_frequencies: HashMap<u32, u32>,
}

/// Virtual implementation of `WifiMediumUtilities` for testing.
#[derive(Clone, Debug)]
pub struct VirtualWifiUtilitiesApi {
    state: Arc<Mutex<VirtualWifiUtilitiesState>>,
    wifi_infra_info_tx: Arc<watch::Sender<Option<WifiInfraInfo>>>,
    wifi_infra_info_rx: watch::Receiver<Option<WifiInfraInfo>>,
}

impl Default for VirtualWifiUtilitiesApi {
    fn default() -> Self {
        let (tx, rx) = watch::channel(None);
        let mut available_frequencies = HashMap::new();
        let default_freqs = vec![2412, 2437, 2462, 5180, 5200, 5220, 5240];
        let _ = available_frequencies
            .insert(WifiOperationMode::WifiDirectGroupClient, default_freqs.clone());
        let _ = available_frequencies
            .insert(WifiOperationMode::WifiDirectGroupOwner, default_freqs.clone());
        let _ = available_frequencies.insert(WifiOperationMode::WifiAware, default_freqs);

        Self {
            state: Arc::new(Mutex::new(VirtualWifiUtilitiesState {
                wifi_enabled: true,
                p2p_supported: true,
                aware_supported: true,
                available_frequencies,
                scan_frequencies: HashMap::new(),
            })),
            wifi_infra_info_tx: Arc::new(tx),
            wifi_infra_info_rx: rx,
        }
    }
}

impl VirtualWifiUtilitiesApi {
    /// Creates a new `VirtualWifiUtilitiesApi` instance.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets whether Wi-Fi is enabled.
    #[allow(clippy::expect_used)]
    pub fn set_wifi_enabled(&self, enabled: bool) {
        self.state.lock().expect("lock should not be poisoned").wifi_enabled = enabled;
    }

    /// Sets whether P2P is supported.
    #[allow(clippy::expect_used)]
    pub fn set_p2p_supported(&self, supported: bool) {
        self.state.lock().expect("lock should not be poisoned").p2p_supported = supported;
    }

    /// Sets whether Aware is supported.
    #[allow(clippy::expect_used)]
    pub fn set_aware_supported(&self, supported: bool) {
        self.state.lock().expect("lock should not be poisoned").aware_supported = supported;
    }

    /// Sets the scan frequencies.
    #[allow(clippy::expect_used)]
    pub fn set_scan_frequencies(&self, scan_frequencies: HashMap<u32, u32>) {
        self.state.lock().expect("lock should not be poisoned").scan_frequencies = scan_frequencies;
    }

    /// Sets the available frequencies for a given operation mode.
    #[allow(clippy::expect_used)]
    pub fn set_available_frequencies(&self, mode: WifiOperationMode, freqs: Vec<u32>) {
        let _ = self
            .state
            .lock()
            .expect("lock should not be poisoned")
            .available_frequencies
            .insert(mode, freqs);
    }

    /// Sets the current Wi-Fi connection information.
    pub fn set_wifi_infra_info(&self, info: Option<WifiInfraInfo>) {
        let _ = self.wifi_infra_info_tx.send(info);
    }
}

#[async_trait]
impl WifiMediumUtilities for VirtualWifiUtilitiesApi {
    #[allow(clippy::expect_used)]
    fn is_wifi_enabled(&self) -> bool {
        self.state.lock().expect("lock should not be poisoned").wifi_enabled
    }
    #[allow(clippy::expect_used)]
    async fn is_p2p_supported(&self) -> bool {
        self.state.lock().expect("lock should not be poisoned").p2p_supported
    }
    #[allow(clippy::expect_used)]
    async fn is_aware_supported(&self) -> bool {
        self.state.lock().expect("lock should not be poisoned").aware_supported
    }
    #[allow(clippy::expect_used)]
    fn get_available_frequencies(
        &self,
        operation_mode: WifiOperationMode,
    ) -> Result<Vec<u32>, WifiUtilityError> {
        self.state
            .lock()
            .expect("lock should not be poisoned")
            .available_frequencies
            .get(&operation_mode)
            .cloned()
            .ok_or(WifiUtilityError::NotAvailable)
    }
    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, WifiUtilityError> {
        Ok(self.wifi_infra_info_rx.borrow().as_ref().map(|info| info.connected_ap_frequency))
    }
    fn get_connected_ap_ssid(&self) -> Result<Option<String>, WifiUtilityError> {
        Ok(self.wifi_infra_info_rx.borrow().as_ref().map(|info| info.ssid.clone()))
    }
    fn get_wifi_infra_info_receiver(&self) -> watch::Receiver<Option<WifiInfraInfo>> {
        self.wifi_infra_info_rx.clone()
    }
    #[allow(clippy::expect_used)]
    fn get_scan_frequencies(&self) -> Result<HashMap<u32, u32>, WifiUtilityError> {
        Ok(self.state.lock().expect("lock should not be poisoned").scan_frequencies.clone())
    }
}
