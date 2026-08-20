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
/// FFI export needs to be public.
pub mod ffi;

use crate::platform::android::ffi::{WifiDirectFfi, WifiDirectGroupConfigFfi};
use crate::{
    WifiDirectClientNetworkInfo, WifiDirectError, WifiDirectGroupConfig,
    WifiDirectGroupCreateResult, WifiDirectGroupJoinRequest, WifiDirectGroupToken,
    WifiDirectMedium,
};
use async_trait::async_trait;
use log::info;
use std::sync::{Arc, OnceLock};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

pub(crate) static WIFI_DIRECT: OnceLock<Arc<AsyncMutex<WifiDirectManager>>> = OnceLock::new();

/// Sets up the Wi-Fi Direct FFI.
///
/// This function is called by the FFI layer to provide the Android implementation of
/// the `WifiDirectFfi' trait. It should be called before any other Wi-Fi Direct
/// operations are performed.
#[uniffi::export]
pub fn setup_wifi_direct(wifi_direct_ffi: Arc<dyn WifiDirectFfi>) {
    info!("Initializing Wifi-Direct Android dependencies");
    _ = WIFI_DIRECT.set(Arc::new(AsyncMutex::new(WifiDirectManager::new(wifi_direct_ffi))));
}

/// Manages Wi-Fi Direct operations for a specific platform.
#[derive(Debug)]
pub struct WifiDirectManager {
    ffi: Arc<dyn WifiDirectFfi>,
}

impl WifiDirectManager {
    /// Creates a new `WifiDirectManager`.
    pub fn new(ffi: Arc<dyn WifiDirectFfi>) -> Self {
        Self { ffi }
    }
}

#[async_trait]
impl WifiDirectMedium for WifiDirectManager {
    async fn create_group(
        &mut self,
        config: WifiDirectGroupConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectGroupCreateResult, WifiDirectError> {
        let config_ffi = WifiDirectGroupConfigFfi {
            ssid: config.ssid,
            passphrase: config.passphrase,
            channel: config.channel,
        };

        tokio::select! {
            _ = cancellation_token.cancelled() => {
                // The operation was cancelled.
                info!("create_group was cancelled");
                Err(WifiDirectError::OperationCancelled)
            }
            result = self.ffi.create_group(config_ffi) => {
                match result {
                    Ok(group_ffi) => {
                        let group = group_ffi.try_into()
                            .map_err(|_| WifiDirectError::OperationFailed)?;
                        Ok(group)
                    },
                    Err(err_code) => Err(err_code.into()),
                }
            }
        }
    }

    async fn connect_to_group(
        &mut self,
        group: WifiDirectGroupJoinRequest,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectClientNetworkInfo, WifiDirectError> {
        tokio::select! {
            _ = cancellation_token.cancelled() => {
                // The operation was cancelled.
                info!("connect_to_group was cancelled");
                Err(WifiDirectError::OperationCancelled)
            }
            result = self.ffi.connect_to_group(group.into()) => {
                match result {
                    Ok(network_info_ffi) => {
                        let network_info = network_info_ffi.try_into()
                            .map_err(|_| WifiDirectError::OperationFailed)?;
                        Ok(network_info)
                    },
                    Err(err_code) => Err(err_code.into()),
                }
            }
        }
    }

    async fn remove_group(
        &mut self,
        group_token: WifiDirectGroupToken,
    ) -> Result<(), WifiDirectError> {
        match self.ffi.remove_group((&group_token).into()).await {
            Ok(()) => Ok(()),
            Err(err_code) => Err(err_code.into()),
        }
    }
}

impl From<&WifiDirectGroupToken> for u32 {
    fn from(group_token: &WifiDirectGroupToken) -> u32 {
        group_token.0
    }
}

impl TryFrom<ffi::WifiDirectGroupCreateResultFfi> for WifiDirectGroupCreateResult {
    type Error = WifiDirectError;

    fn try_from(group: ffi::WifiDirectGroupCreateResultFfi) -> Result<Self, Self::Error> {
        Ok(WifiDirectGroupCreateResult {
            ssid: group.ssid,
            passphrase: group.passphrase,
            frequency_mhz: group.frequency_mhz,
            owner_ip_addr: group
                .owner_ip_addr
                .parse()
                .map_err(|_| WifiDirectError::InvalidArgument)?,
            scope_id: group.scope_id,
            group_token: WifiDirectGroupToken(group.group_token),
            local_device_name: group.local_device_name,
        })
    }
}

impl From<WifiDirectGroupJoinRequest> for ffi::WifiDirectGroupJoinRequestFfi {
    fn from(group: WifiDirectGroupJoinRequest) -> ffi::WifiDirectGroupJoinRequestFfi {
        ffi::WifiDirectGroupJoinRequestFfi {
            ssid: group.ssid,
            passphrase: group.passphrase,
            frequency_mhz: group.frequency_mhz,
            target_device_name: group.target_device_name,
        }
    }
}

impl TryFrom<ffi::WifiDirectClientNetworkInfoFfi> for WifiDirectClientNetworkInfo {
    type Error = WifiDirectError;

    fn try_from(network_info: ffi::WifiDirectClientNetworkInfoFfi) -> Result<Self, Self::Error> {
        Ok(WifiDirectClientNetworkInfo {
            interface_name: network_info.interface_name,
            interface_ip_addr: network_info
                .interface_ip_addr
                .parse()
                .map_err(|_| WifiDirectError::InvalidArgument)?,
            scope_id: network_info.scope_id,
            group_token: WifiDirectGroupToken(network_info.group_token),
        })
    }
}

/// Convert from FFI Error to Crate Error
impl From<ffi::WifiDirectErrorFfi> for WifiDirectError {
    fn from(error: ffi::WifiDirectErrorFfi) -> Self {
        match error {
            ffi::WifiDirectErrorFfi::InvalidArgument => WifiDirectError::InvalidArgument,
            ffi::WifiDirectErrorFfi::NotAvailable => WifiDirectError::NotAvailable,
            ffi::WifiDirectErrorFfi::OperationCancelled => WifiDirectError::OperationCancelled,
            ffi::WifiDirectErrorFfi::OperationFailed => WifiDirectError::OperationFailed,
        }
    }
}
