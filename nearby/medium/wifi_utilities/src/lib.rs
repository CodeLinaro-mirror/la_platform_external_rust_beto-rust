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

//! Utilities common to all Wi-Fi mediums.
/// Module to provide Wi-Fi implementation.
pub mod platform;
/// Virtual Wi-Fi utilities module for multi-device simulation.
#[cfg(feature = "test-utils")]
pub mod virtual_wifi;

use async_trait::async_trait;
use std::collections::HashMap;
use std::net::IpAddr;
use thiserror::Error;
use tokio::sync::watch;

/// Wi-Fi infrastructure connection information.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WifiInfraInfo {
    /// The SSID of the connected Wi-Fi access point.
    pub ssid: String,
    /// The frequency of the connected Wi-Fi access point in MHz.
    pub connected_ap_frequency: u32,
    /// The local IP address of the device on the Wi-Fi infrastructure.
    pub local_address: IpAddr,
}

#[cfg(all(target_os = "android", not(feature = "jni")))]
uniffi::setup_scaffolding!();

/// The public interface for Wi-Fi utility operations.
#[async_trait]
pub trait WifiMediumUtilities: Send + Sync + std::fmt::Debug {
    /// Retrieves whether Wi-Fi is enabled.
    fn is_wifi_enabled(&self) -> bool;
    /// Retrieves whether P2P is supported.
    async fn is_p2p_supported(&self) -> bool;
    /// Retrieves whether Wi-Fi Aware is supported. According to the specification, this refers to
    /// whether R4 is supported.
    async fn is_aware_supported(&self) -> bool;
    /// Retrieves the list of available frequencies for the specified Wi-Fi operation mode.
    fn get_available_frequencies(
        &self,
        operation_mode: WifiOperationMode,
    ) -> Result<Vec<u32>, WifiUtilityError>;
    /// Get the frequency of the currently connected Wi-Fi access point.
    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, WifiUtilityError>;
    /// Get the SSID of the currently connected Wi-Fi access point, if any.
    fn get_connected_ap_ssid(&self) -> Result<Option<String>, WifiUtilityError>;
    /// Returns a watch receiver of `Option<WifiInfraInfo>`.
    fn get_wifi_infra_info_receiver(&self) -> watch::Receiver<Option<WifiInfraInfo>>;
    /// Retrieves the frequencies found in the most recent Wi-Fi scan,
    /// represented as a map of <frequency, number of APs operating on that frequency>.
    /// Returns `WifiUtilityError::NotAvailable` if feature is not available.
    fn get_scan_frequencies(&self) -> Result<HashMap<u32, u32>, WifiUtilityError>;
}

/// A type alias for a boxed `WifiMediumUtilities` trait object.
pub type WifiUtilities = Box<dyn WifiMediumUtilities>;

/// Wi-Fi operation modes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum WifiOperationMode {
    /// Wi-Fi Direct group client operational mode.
    WifiDirectGroupClient,
    /// Wi-Fi Direct group owner operational mode.
    WifiDirectGroupOwner,
    /// Wi-Fi Aware operational mode.
    WifiAware,
}

/// Error type for Wi-Fi utility operations.
#[derive(Error, Clone, Debug, PartialEq, Eq, Hash)]
pub enum WifiUtilityError {
    /// The operation or resource is not available.
    #[error("Operation or resource is not available.")]
    NotAvailable,

    /// Invalid argument was provided.
    #[error("Invalid argument was provided.")]
    InvalidArgument,
}

/// Gets the Wi-Fi medium utilities.
pub fn get() -> Result<WifiUtilities, WifiUtilityError> {
    cfg_if::cfg_if! {
        if #[cfg(feature = "jni")] {
            Ok(Box::new(platform::android_jni::JniWifiManager::get()?))
        } else if #[cfg(target_os = "android")] {
            Ok(Box::new(platform::android::WifiManager::get()?))
        } else if #[cfg(target_os = "windows")] {
            Ok(Box::new(platform::windows::WindowsWifiUtilities))
        } else {
            Err(WifiUtilityError::NotAvailable)
        }
    }
}
