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
//

//! Android-specific Wi-Fi Aware implementation.

/// FFI module for Wi-Fi Aware.
pub mod ffi;

use crate::{
    WifiAwareConfig, WifiAwareError, WifiAwareMedium, WifiAwareNetworkInfo, WifiAwarePeer,
};
use async_trait::async_trait;
use ffi::WifiAwareFfi;
use std::sync::{Arc, OnceLock};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

/// The Wi-Fi Aware medium instance.
pub static WIFI_AWARE: OnceLock<Arc<AsyncMutex<dyn WifiAwareMedium>>> = OnceLock::new();

/// Sets up the Wi-Fi Aware medium with the provided FFI implementation.
#[uniffi::export]
pub fn setup_wifi_aware(wifi_aware_ffi: Arc<dyn WifiAwareFfi>) {
    let _ = WIFI_AWARE.set(Arc::new(AsyncMutex::new(WifiAwareManager { ffi: wifi_aware_ffi })));
}

/// The Wi-Fi Aware manager implementation.
#[derive(Debug)]
struct WifiAwareManager {
    ffi: Arc<dyn WifiAwareFfi>,
}

#[async_trait]
impl WifiAwareMedium for WifiAwareManager {
    async fn start_publishing(
        &mut self,
        config: WifiAwareConfig,
        cancellation_token: CancellationToken,
    ) -> Result<(), WifiAwareError> {
        // TODO: Handle cancellation using tokio::select!
        let _ = cancellation_token;
        self.ffi.start_publishing(config.into()).await.map_err(Into::into)
    }

    async fn stop_publishing(&mut self) -> Result<(), WifiAwareError> {
        self.ffi.stop_publishing().await.map_err(Into::into)
    }

    async fn start_accepting_connections(
        &mut self,
        config: WifiAwareConfig,
        cancellation_token: CancellationToken,
    ) -> Result<tokio::sync::mpsc::Receiver<WifiAwareNetworkInfo>, WifiAwareError> {
        // TODO: Handle cancellation using tokio::select!
        let _ = cancellation_token;
        let ffi_res = self
            .ffi
            .start_accepting_connections(config.into())
            .await
            .map_err(WifiAwareError::from)?;
        let network_info: WifiAwareNetworkInfo = ffi_res.try_into()?;

        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let _ = tx.send(network_info).await;
        Ok(rx)
    }

    async fn establish_nan_data_path(
        &mut self,
        config: WifiAwareConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiAwareNetworkInfo, WifiAwareError> {
        // TODO: Handle cancellation using tokio::select!
        let _ = cancellation_token;
        let ffi_res =
            self.ffi.establish_nan_data_path(config.into()).await.map_err(WifiAwareError::from)?;
        ffi_res.try_into()
    }

    async fn stop_accepting_connections(&mut self) -> Result<(), WifiAwareError> {
        self.ffi.stop_accepting_connections().await.map_err(WifiAwareError::from)
    }

    async fn start_subscribing(
        &mut self,
        config: WifiAwareConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiAwarePeer, WifiAwareError> {
        // TODO: Handle cancellation using tokio::select!
        let _ = cancellation_token;
        self.ffi
            .start_subscribing(config.into())
            .await
            .map(Into::into)
            .map_err(WifiAwareError::from)
    }

    async fn stop_subscribing(&mut self) -> Result<(), WifiAwareError> {
        self.ffi.stop_subscribing().await.map_err(WifiAwareError::from)
    }

    async fn initiate_connection(
        &mut self,
        peer: WifiAwarePeer,
        config: WifiAwareConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiAwareNetworkInfo, WifiAwareError> {
        // TODO: Handle cancellation using tokio::select!
        let _ = cancellation_token;
        let ffi_res = self
            .ffi
            .initiate_connection(peer.into(), config.into())
            .await
            .map_err(WifiAwareError::from)?;
        ffi_res.try_into()
    }

    async fn stop_connection(&mut self) -> Result<(), WifiAwareError> {
        self.ffi.stop_connection().await.map_err(WifiAwareError::from)
    }

    async fn shutdown(&mut self) -> Result<(), WifiAwareError> {
        self.ffi.shutdown().await.map_err(WifiAwareError::from)
    }
}
