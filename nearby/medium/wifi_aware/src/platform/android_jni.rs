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

//! Android-specific Wi-Fi Aware FFI JNI Stub implementation.

use crate::{
    WifiAwareConfig, WifiAwareError, WifiAwareMedium, WifiAwareNetworkInfo, WifiAwarePeer,
};
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

/// A dummy implementation of `WifiAwareMedium` for JNI FFI.
#[derive(Debug)]
pub struct JniWifiAware;

#[async_trait]
impl WifiAwareMedium for JniWifiAware {
    async fn start_publishing(
        &mut self,
        _config: WifiAwareConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<(), WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn stop_publishing(&mut self) -> Result<(), WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn start_accepting_connections(
        &mut self,
        _config: WifiAwareConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<tokio::sync::mpsc::Receiver<WifiAwareNetworkInfo>, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn establish_nan_data_path(
        &mut self,
        _config: WifiAwareConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<WifiAwareNetworkInfo, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn stop_accepting_connections(&mut self) -> Result<(), WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn start_subscribing(
        &mut self,
        _config: WifiAwareConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<WifiAwarePeer, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn stop_subscribing(&mut self) -> Result<(), WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn initiate_connection(
        &mut self,
        _peer: WifiAwarePeer,
        _config: WifiAwareConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<WifiAwareNetworkInfo, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn stop_connection(&mut self) -> Result<(), WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn shutdown(&mut self) -> Result<(), WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }
}
