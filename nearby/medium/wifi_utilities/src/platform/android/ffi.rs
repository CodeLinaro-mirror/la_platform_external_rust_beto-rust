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

use async_trait::async_trait;
use std::collections::HashMap;
use thiserror::Error;

/// A foreign interface for Wi-Fi utility operations, providing
/// an abstraction over the platform-specific Wi-Fi APIs. This trait is implemented
/// on the Kotlin side and passed to the Rust core through `setup_dependencies`.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait WifiUtilitiesFfi: Send + Sync + 'static + std::fmt::Debug {
    /// Retrieves whether Wi-Fi is enabled.
    fn is_wifi_enabled(&self) -> bool;
    /// Retrieves whether P2P is supported.
    async fn is_p2p_supported(&self) -> bool;
    /// Retrieves whether Wi-Fi Aware is supported.
    async fn is_aware_supported(&self) -> bool;
    /// Retrieves the list of available frequencies for the specified Wi-Fi operation mode.
    fn get_available_frequencies(
        &self,
        operation_mode: WifiOperationModeFfi,
    ) -> Result<Vec<u32>, WifiUtilityErrorFfi>;
    /// Get the frequency of the currently connected Wi-Fi access point.
    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, WifiUtilityErrorFfi>;
    /// Retrieves the frequencies found in the most recent Wi-Fi scan,
    /// represented as a map of <frequency, number of APs operating on that frequency>.
    /// Returns `WifiUtilityError::NotAvailable` if feature is not available.
    fn get_scan_frequencies(&self) -> Result<HashMap<u32, u32>, WifiUtilityErrorFfi>;
}

/// Wi-Fi operation modes.
#[derive(uniffi::Enum, Clone, Default, PartialEq, Debug, Eq, Hash)]
pub enum WifiOperationModeFfi {
    /// Wi-Fi Direct group client operational mode.
    #[default]
    WifiDirectGroupClient,
    /// Wi-Fi Direct group owner operational mode.
    WifiDirectGroupOwner,
    /// Wi-Fi Aware operational mode.
    WifiAware,
}

/// Error type for Wi-Fi utility operations.
#[derive(uniffi::Error, Error, Debug, Eq, PartialEq, Clone)]
pub enum WifiUtilityErrorFfi {
    /// The operation or resource is not available.
    #[error("Operation or resource is not available.")]
    NotAvailable,

    /// Invalid argument was provided.
    #[error("Invalid argument was provided.")]
    InvalidArgument,
}
