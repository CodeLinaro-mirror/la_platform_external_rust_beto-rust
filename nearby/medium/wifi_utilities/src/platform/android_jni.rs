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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

use crate::{WifiMediumUtilities, WifiOperationMode, WifiUtilityError};
use async_trait::async_trait;
use std::collections::HashMap;

/// A dummy implementation of `WifiMediumUtilities` for JNI.
#[derive(Debug)]
pub struct JniWifiManager;

impl JniWifiManager {
    /// Gets a dummy instance of `JniWifiManager`.
    pub fn get() -> Result<Self, WifiUtilityError> {
        Ok(Self)
    }
}

#[async_trait]
impl WifiMediumUtilities for JniWifiManager {
    fn is_wifi_enabled(&self) -> bool {
        false
    }
    async fn is_p2p_supported(&self) -> bool {
        false
    }
    async fn is_aware_supported(&self) -> bool {
        false
    }
    fn get_available_frequencies(
        &self,
        _operation_mode: WifiOperationMode,
    ) -> Result<Vec<u32>, WifiUtilityError> {
        Ok(vec![])
    }
    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, WifiUtilityError> {
        Ok(None)
    }
    fn get_scan_frequencies(&self) -> Result<HashMap<u32, u32>, WifiUtilityError> {
        Err(WifiUtilityError::NotAvailable)
    }
}
