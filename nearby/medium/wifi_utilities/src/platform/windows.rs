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

use crate::{WifiInfraInfo, WifiMediumUtilities, WifiOperationMode, WifiUtilityError};
use async_trait::async_trait;
use std::collections::HashMap;
use tokio::sync::watch;

/// Stub implementation of `WifiMediumUtilities` for Windows.
#[derive(Debug)]
pub struct WindowsWifiUtilities;

#[async_trait]
impl WifiMediumUtilities for WindowsWifiUtilities {
    fn is_wifi_enabled(&self) -> bool {
        true
    }

    async fn is_p2p_supported(&self) -> bool {
        true
    }

    async fn is_aware_supported(&self) -> bool {
        false
    }

    fn get_available_frequencies(
        &self,
        operation_mode: WifiOperationMode,
    ) -> Result<Vec<u32>, WifiUtilityError> {
        match operation_mode {
            WifiOperationMode::WifiDirectGroupClient | WifiOperationMode::WifiDirectGroupOwner => {
                // Return standard 2.4GHz and 5GHz channels
                Ok(vec![
                    2412, 2417, 2422, 2427, 2432, 2437, 2442, 2447, 2452, 2457,
                    2462, // 2.4GHz
                    5180, 5200, 5220, 5240, // 5GHz
                ])
            }
            _ => Err(WifiUtilityError::InvalidArgument),
        }
    }

    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, WifiUtilityError> {
        Ok(None)
    }

    fn get_connected_ap_ssid(&self) -> Result<Option<String>, WifiUtilityError> {
        Ok(None)
    }

    fn get_wifi_infra_info_receiver(&self) -> watch::Receiver<Option<WifiInfraInfo>> {
        let (_tx, rx) = watch::channel(None);
        rx
    }

    fn get_scan_frequencies(&self) -> Result<HashMap<u32, u32>, WifiUtilityError> {
        Err(WifiUtilityError::NotAvailable)
    }
}
