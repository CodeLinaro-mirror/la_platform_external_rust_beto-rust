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
    WifiAwareConnectionConfig, WifiAwareError, WifiAwareMedium, WifiAwareNetworkInfo,
    WifiAwarePeer, WifiAwarePublishConfig, WifiAwareSubscribeConfig,
};
use async_trait::async_trait;
use ffi::WifiAwareFfi;
use std::sync::atomic::{AtomicBool, Ordering};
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

#[derive(Debug)]
struct AndroidWifiAwareConnection {
    ffi: Arc<dyn WifiAwareFfi>,
    config: WifiAwareConnectionConfig,
    info: WifiAwareNetworkInfo,
    peer_handle_id: i64,
    disconnected: AtomicBool,
}

#[async_trait]
impl crate::WifiAwareConnection for AndroidWifiAwareConnection {
    fn connection_config(&self) -> &WifiAwareConnectionConfig {
        &self.config
    }
    fn network_info(&self) -> &WifiAwareNetworkInfo {
        &self.info
    }
    async fn disconnect(self: Box<Self>) -> Result<(), WifiAwareError> {
        self.disconnected.store(true, Ordering::SeqCst);
        self.ffi.stop_connection(self.peer_handle_id).await.map_err(WifiAwareError::from)
    }
}

impl Drop for AndroidWifiAwareConnection {
    fn drop(&mut self) {
        if !self.disconnected.load(Ordering::SeqCst) {
            let ffi = self.ffi.clone();
            let peer_handle_id = self.peer_handle_id;
            let _ = tokio::spawn(async move {
                if let Err(e) = ffi.stop_connection(peer_handle_id).await {
                    log::error!(
                        "AndroidWifiAwareConnection: Failed to stop connection on drop: {:?}",
                        e
                    );
                }
            });
        }
    }
}

#[derive(Debug)]
struct AndroidWifiAwarePublishHandle {
    ffi: Arc<dyn WifiAwareFfi>,
    service_name: String,
    rx: Option<tokio::sync::mpsc::UnboundedReceiver<i64>>,
    incoming_connections_task: Option<tokio::task::JoinHandle<()>>,
    connection_config: WifiAwareConnectionConfig,
}

struct PublishCallback {
    tx: tokio::sync::mpsc::UnboundedSender<i64>,
}
impl ffi::WifiAwareIncomingConnectionsCallback for PublishCallback {
    fn on_incoming_connection(&self, peer_handle_id: i64) {
        log::info!("PublishCallback::on_incoming_connection: {}", peer_handle_id);
        if let Err(e) = self.tx.send(peer_handle_id) {
            log::error!(
                "PublishCallback::on_incoming_connection failed to send to channel: {:?}",
                e
            );
        }
    }
    fn on_error(&self, error: ffi::WifiAwareErrorFfi) {
        log::error!("PublishCallback::on_error: {:?}", error);
    }
}

#[async_trait]
impl crate::WifiAwarePublishHandle for AndroidWifiAwarePublishHandle {
    fn incoming_connections(
        &mut self,
    ) -> Result<tokio::sync::mpsc::Receiver<Box<dyn crate::WifiAwareConnection>>, WifiAwareError>
    {
        let mut incoming_rx = self.rx.take().ok_or(WifiAwareError::NotAvailable)?;
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let ffi_clone = self.ffi.clone();
        let connection_config = self.connection_config.clone();

        let task = tokio::spawn(async move {
            while let Some(ph_id) = incoming_rx.recv().await {
                match ffi_clone.accept_connection(ph_id).await {
                    Ok(ffi_res) => {
                        if let Ok(info) = ffi_res.try_into() {
                            let conn: Box<dyn crate::WifiAwareConnection> =
                                Box::new(AndroidWifiAwareConnection {
                                    ffi: ffi_clone.clone(),
                                    config: connection_config.clone(),
                                    info,
                                    peer_handle_id: ph_id,
                                    disconnected: AtomicBool::new(false),
                                });
                            if tx.send(conn).await.is_err() {
                                log::error!("AndroidWifiAwarePublishHandle: failed to send connection to listener");
                                break;
                            }
                        } else {
                            log::error!(
                                "AndroidWifiAwarePublishHandle: failed to convert network info"
                            );
                        }
                    }
                    Err(e) => {
                        log::error!("AndroidWifiAwarePublishHandle: accept_connection failed for ph_id={}, err={:?}", ph_id, e);
                    }
                }
            }
        });
        self.incoming_connections_task = Some(task);

        Ok(rx)
    }

    async fn stop_publishing(self: Box<Self>) -> Result<(), WifiAwareError> {
        self.ffi.stop_publishing(self.service_name.clone()).await.map_err(Into::into)
    }
}

impl Drop for AndroidWifiAwarePublishHandle {
    fn drop(&mut self) {
        if let Some(task) = self.incoming_connections_task.take() {
            task.abort();
        }
    }
}

#[derive(Debug)]
struct AndroidWifiAwareSubscribeHandle {
    ffi: Arc<dyn WifiAwareFfi>,
    service_name: String,
    rx: Option<tokio::sync::mpsc::UnboundedReceiver<WifiAwarePeer>>,
    discovered_peers_task: Option<tokio::task::JoinHandle<()>>,
}

struct SubscribeCallback {
    tx: tokio::sync::mpsc::UnboundedSender<WifiAwarePeer>,
}
impl ffi::WifiAwareDiscoveredPeersCallback for SubscribeCallback {
    fn on_peer_discovered(&self, peer: ffi::WifiAwarePeerFfi) {
        let _ = self.tx.send(peer.into());
    }
    fn on_error(&self, _error: ffi::WifiAwareErrorFfi) {}
}

#[async_trait]
impl crate::WifiAwareSubscribeHandle for AndroidWifiAwareSubscribeHandle {
    fn discovered_peers(
        &mut self,
    ) -> Result<tokio::sync::mpsc::Receiver<WifiAwarePeer>, WifiAwareError> {
        let mut incoming_rx = self.rx.take().ok_or(WifiAwareError::NotAvailable)?;
        let (tx, rx) = tokio::sync::mpsc::channel(1);

        let task = tokio::spawn(async move {
            while let Some(peer) = incoming_rx.recv().await {
                if tx.send(peer).await.is_err() {
                    break;
                }
            }
        });
        self.discovered_peers_task = Some(task);

        Ok(rx)
    }

    async fn stop_subscribing(self: Box<Self>) -> Result<(), WifiAwareError> {
        self.ffi.stop_subscribing(self.service_name.clone()).await.map_err(WifiAwareError::from)
    }
}

impl Drop for AndroidWifiAwareSubscribeHandle {
    fn drop(&mut self) {
        if let Some(task) = self.discovered_peers_task.take() {
            task.abort();
        }
    }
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
        config: WifiAwarePublishConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn crate::WifiAwarePublishHandle>, WifiAwareError> {
        let _ = cancellation_token;
        let service_name = config.service_name.clone();
        let connection_config = WifiAwareConnectionConfig {
            password: config.password.clone(),
            port: config.port.unwrap_or(0),
            pairing_config: config.pairing_config.clone(),
        };
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let callback = Arc::new(PublishCallback { tx });
        self.ffi.start_publishing(config.into(), callback).await?;
        Ok(Box::new(AndroidWifiAwarePublishHandle {
            ffi: self.ffi.clone(),
            service_name,
            rx: Some(rx),
            incoming_connections_task: None,
            connection_config,
        }))
    }

    async fn start_subscribing(
        &mut self,
        config: WifiAwareSubscribeConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn crate::WifiAwareSubscribeHandle>, WifiAwareError> {
        let _ = cancellation_token;
        let service_name = config.service_name.clone();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let callback = Arc::new(SubscribeCallback { tx });
        self.ffi.start_subscribing(config.into(), callback).await?;
        Ok(Box::new(AndroidWifiAwareSubscribeHandle {
            ffi: self.ffi.clone(),
            service_name,
            rx: Some(rx),
            discovered_peers_task: None,
        }))
    }

    async fn connect_to_publisher(
        &mut self,
        peer: &WifiAwarePeer,
        config: WifiAwareConnectionConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn crate::WifiAwareConnection>, WifiAwareError> {
        let _ = cancellation_token;
        let ffi_res = self
            .ffi
            .initiate_connection(peer.clone().into(), config.clone().into())
            .await
            .map_err(WifiAwareError::from)?;
        let info: WifiAwareNetworkInfo = ffi_res.try_into()?;
        Ok(Box::new(AndroidWifiAwareConnection {
            ffi: self.ffi.clone(),
            config,
            info,
            peer_handle_id: peer.peer_handle_id,
            disconnected: AtomicBool::new(false),
        }))
    }

    async fn shutdown(&mut self) -> Result<(), WifiAwareError> {
        self.ffi.shutdown().await.map_err(WifiAwareError::from)
    }
}
