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
/// FFI export needs to be public.
pub mod ffi;

use crate::platform::android::ffi::WifiUtilitiesFfi;
use crate::{WifiMediumUtilities, WifiOperationMode, WifiUtilityError};
use async_trait::async_trait;
use log::info;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

pub(crate) static WIFI_UTILITIES: OnceLock<Arc<dyn WifiUtilitiesFfi>> = OnceLock::new();

/// Sets up the Wi-Fi Utilities FFI.
///
/// This function is called by the FFI layer to provide the Android implementation of
/// the `WifiUtilitiesFfi' trait. It should be called before any other Wi-Fi
/// operations are performed.
#[uniffi::export]
pub fn setup_wifi(wifi_utilities_ffi: Arc<dyn WifiUtilitiesFfi>) {
    info!("Initializing Wifi Android dependencies");
    _ = WIFI_UTILITIES.set(wifi_utilities_ffi);
}

/// Provides Wi-Fi utility methods for a specific platform.
#[derive(Debug)]
pub struct WifiManager {
    ffi: Arc<dyn WifiUtilitiesFfi>,
}

impl WifiManager {
    /// Gets the platform-specific `WifiManager` implementation.
    pub fn get() -> Result<Self, WifiUtilityError> {
        if let Some(ffi) = WIFI_UTILITIES.get() {
            Ok(Self { ffi: ffi.clone() })
        } else {
            Err(WifiUtilityError::NotAvailable)
        }
    }
}

#[async_trait]
impl WifiMediumUtilities for WifiManager {
    fn is_wifi_enabled(&self) -> bool {
        self.ffi.is_wifi_enabled()
    }

    async fn is_p2p_supported(&self) -> bool {
        self.ffi.is_p2p_supported().await
    }

    async fn is_aware_supported(&self) -> bool {
        self.ffi.is_aware_supported().await
    }

    fn get_available_frequencies(
        &self,
        operation_mode: WifiOperationMode,
    ) -> Result<Vec<u32>, WifiUtilityError> {
        self.ffi.get_available_frequencies(operation_mode.into()).map_err(Into::into)
    }

    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, WifiUtilityError> {
        self.ffi.get_connected_ap_frequency().map_err(Into::into)
    }

    fn get_scan_frequencies(&self) -> Result<HashMap<u32, u32>, WifiUtilityError> {
        self.ffi.get_scan_frequencies().map_err(Into::into)
    }
}

/// Convert from Crate Operation Mode to FFI Operation Mode
impl From<WifiOperationMode> for ffi::WifiOperationModeFfi {
    fn from(error: WifiOperationMode) -> Self {
        match error {
            WifiOperationMode::WifiDirectGroupClient => {
                ffi::WifiOperationModeFfi::WifiDirectGroupClient
            }
            WifiOperationMode::WifiDirectGroupOwner => {
                ffi::WifiOperationModeFfi::WifiDirectGroupOwner
            }
            WifiOperationMode::WifiAware => ffi::WifiOperationModeFfi::WifiAware,
        }
    }
}

/// Convert from FFI Error to Crate Error
impl From<ffi::WifiUtilityErrorFfi> for WifiUtilityError {
    fn from(error: ffi::WifiUtilityErrorFfi) -> Self {
        match error {
            ffi::WifiUtilityErrorFfi::NotAvailable => WifiUtilityError::NotAvailable,
            ffi::WifiUtilityErrorFfi::InvalidArgument => WifiUtilityError::InvalidArgument,
        }
    }
}
