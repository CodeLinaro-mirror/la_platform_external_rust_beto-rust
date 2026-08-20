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
    WifiAwareConnection, WifiAwareConnectionConfig, WifiAwareError, WifiAwareMedium, WifiAwarePeer,
    WifiAwarePublishConfig, WifiAwarePublishHandle, WifiAwareSubscribeConfig,
    WifiAwareSubscribeHandle,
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
        _config: WifiAwarePublishConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<Box<dyn WifiAwarePublishHandle>, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn start_subscribing(
        &mut self,
        _config: WifiAwareSubscribeConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<Box<dyn WifiAwareSubscribeHandle>, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn connect_to_publisher(
        &mut self,
        _peer: &WifiAwarePeer,
        _config: WifiAwareConnectionConfig,
        _cancellation_token: CancellationToken,
    ) -> Result<Box<dyn WifiAwareConnection>, WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }

    async fn shutdown(&mut self) -> Result<(), WifiAwareError> {
        Err(WifiAwareError::NotAvailable)
    }
}
