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

use crate::medium::adhoc_network::handles::{
    WifiAwareNetworkHandle, WifiDirectClientHandle, WifiDirectGroupHandle,
};
use crate::medium::adhoc_network::{
    AdhocNetworkHandle, AdhocNetworkManager, AdhocNetworkState, NetworkContext, NetworkRequest,
};
use crate::medium::manager::wifi::WifiMediumApi;
use crate::medium::{
    ConnectionMedium, IncomingConnectionListener, MediumError, Network, NetworkRole,
};

use async_trait::async_trait;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;
use unified_protocol_common::IOContext;
use wifi_direct::{WifiDirectGroupConfig, WifiDirectGroupJoinRequest, WifiDirectMedium};
use wifi_utilities::WifiMediumUtilities;

struct WifiAwarePublishSession {
    handle: Box<dyn wifi_aware::WifiAwarePublishHandle>,
    connection_rx: mpsc::Receiver<Box<dyn wifi_aware::WifiAwareConnection>>,
}

pub struct AdhocNetworkManagerImpl {
    io_context: IOContext,
    network_contexts: AsyncMutex<Vec<Weak<NetworkContext>>>,
    incoming_connection_sender: mpsc::Sender<Box<dyn IncomingConnectionListener>>,
    wifi_medium_api: Option<Arc<AsyncMutex<WifiMediumApi>>>,
    wifi_aware_api: Option<Arc<AsyncMutex<dyn wifi_aware::WifiAwareMedium>>>,
    active_wifi_aware_publishes: AtomicUsize,
    active_wifi_aware_subscribes: AtomicUsize,
    weak_self: Mutex<Option<Weak<Self>>>,
    adhoc_wifi_lock: Arc<AsyncMutex<()>>,
    wifi_aware_publish_session: Arc<AsyncMutex<Option<WifiAwarePublishSession>>>,
}

#[async_trait]
impl AdhocNetworkManager for AdhocNetworkManagerImpl {
    async fn state(&self) -> AdhocNetworkState {
        let is_publishing = self.active_wifi_aware_publishes.load(Ordering::SeqCst) > 0;
        let is_subscribing = self.active_wifi_aware_subscribes.load(Ordering::SeqCst) > 0;

        let mut contexts_lock = self.network_contexts.lock().await;
        contexts_lock.retain(|weak| weak.upgrade().is_some());

        let mut has_wifi_aware = false;

        for weak in contexts_lock.iter() {
            if let Some(ctx) = weak.upgrade() {
                match &ctx.request {
                    Some(NetworkRequest::WifiDirectHost { .. }) => {
                        return AdhocNetworkState::WifiDirectActive { is_group_owner: true };
                    }
                    Some(NetworkRequest::WifiDirectClient { .. }) => {
                        return AdhocNetworkState::WifiDirectActive { is_group_owner: false };
                    }
                    Some(NetworkRequest::WifiAwareDataPathInitiator { .. })
                    | Some(NetworkRequest::WifiAwareDataPathResponder { .. })
                    | None => {
                        has_wifi_aware = true;
                    }
                }
            }
        }

        if has_wifi_aware {
            AdhocNetworkState::WifiAwareActive { is_publishing, is_subscribing, is_connected: true }
        } else if is_publishing || is_subscribing {
            AdhocNetworkState::WifiAwareActive {
                is_publishing,
                is_subscribing,
                is_connected: false,
            }
        } else {
            AdhocNetworkState::None
        }
    }

    async fn request_network(
        &self,
        request: NetworkRequest,
        cancellation_token: CancellationToken,
    ) -> Result<AdhocNetworkHandle, MediumError> {
        let mut contexts_lock = self.network_contexts.lock().await;

        // Clean up dead contexts
        contexts_lock.retain(|weak| weak.upgrade().is_some());

        // Check concurrency rules
        let is_wfd_request = matches!(
            request,
            NetworkRequest::WifiDirectHost { .. } | NetworkRequest::WifiDirectClient { .. }
        );

        for weak in contexts_lock.iter() {
            if let Some(ctx) = weak.upgrade() {
                let active_is_wfd = matches!(
                    &ctx.request,
                    Some(NetworkRequest::WifiDirectHost { .. })
                        | Some(NetworkRequest::WifiDirectClient { .. })
                );

                if is_wfd_request {
                    // WFD request is not allowed if there is ANY active network
                    return Err(MediumError::InvalidState);
                } else {
                    // WifiAware request is not allowed if there is an active WFD network
                    if active_is_wfd {
                        return Err(MediumError::InvalidState);
                    }
                }
            }
        }

        let network_result = match &request {
            NetworkRequest::WifiDirectHost { .. } => {
                self.host_network(request.clone(), cancellation_token.clone()).await
            }
            NetworkRequest::WifiDirectClient { .. } => {
                self.join_network(request.clone(), cancellation_token.clone()).await
            }
            NetworkRequest::WifiAwareDataPathResponder { .. } => {
                self.host_network(request.clone(), cancellation_token.clone()).await
            }
            NetworkRequest::WifiAwareDataPathInitiator { .. } => {
                self.join_network(request.clone(), cancellation_token.clone()).await
            }
        };

        match network_result {
            Ok(network) => {
                let network = Arc::new(AsyncMutex::new(network));

                let network_context = Arc::new(NetworkContext {
                    network,
                    request: Some(request),
                    server: Default::default(),
                    incoming_connection_sender: self.incoming_connection_sender.clone(),
                    io_context: self.io_context.clone(),
                });
                contexts_lock.push(Arc::downgrade(&network_context));

                Ok(AdhocNetworkHandle { network_context })
            }
            Err(e) => Err(e),
        }
    }

    async fn request_existing_wfd_network(&self) -> Option<AdhocNetworkHandle> {
        let mut lock = self.network_contexts.lock().await;
        lock.retain(|weak| weak.upgrade().is_some());

        let mut wfd_go = None;
        let mut wfd_client = None;

        for weak in lock.iter() {
            if let Some(ctx) = weak.upgrade() {
                match &ctx.request {
                    Some(NetworkRequest::WifiDirectHost { .. }) => {
                        wfd_go = Some(AdhocNetworkHandle { network_context: ctx });
                        break;
                    }
                    Some(NetworkRequest::WifiDirectClient { .. }) => {
                        wfd_client = Some(AdhocNetworkHandle { network_context: ctx });
                    }
                    _ => {}
                }
            }
        }

        wfd_go.or(wfd_client)
    }

    #[allow(clippy::expect_used)]
    async fn start_wifi_aware_publishing(
        &self,
        config: wifi_aware::WifiAwarePublishConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn wifi_aware::WifiAwarePublishHandle>, MediumError> {
        if let Some(wifi_aware_api) = &self.wifi_aware_api {
            let mut api = wifi_aware_api.lock().await;
            let mut inner_handle =
                api.start_publishing(config, cancellation_token).await.map_err(|e| {
                    MediumError::InternalError(format!(
                        "Failed to start WifiAware publishing: {e:?}"
                    ))
                })?;
            let connection_rx = inner_handle.incoming_connections().map_err(|e| {
                MediumError::InternalError(format!("Failed to get incoming connections: {e:?}"))
            })?;

            let mut session_lock = self.wifi_aware_publish_session.lock().await;
            *session_lock = Some(WifiAwarePublishSession { handle: inner_handle, connection_rx });
            drop(session_lock);

            let _ = self.active_wifi_aware_publishes.fetch_add(1, Ordering::SeqCst);
            let weak_self = self.weak_self.lock().expect("weak_self mutex is poisoned").clone();
            Ok(Box::new(WifiAwarePublishHandleWrapper { manager: weak_self }))
        } else {
            Err(MediumError::UnsupportedMedium(ConnectionMedium::WifiAware))
        }
    }

    #[allow(clippy::expect_used, dead_code)]
    async fn start_wifi_aware_subscribing(
        &self,
        config: wifi_aware::WifiAwareSubscribeConfig,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn wifi_aware::WifiAwareSubscribeHandle>, MediumError> {
        if let Some(wifi_aware_api) = &self.wifi_aware_api {
            let mut api = wifi_aware_api.lock().await;
            let inner_handle =
                api.start_subscribing(config, cancellation_token).await.map_err(|e| {
                    MediumError::InternalError(format!(
                        "Failed to start WifiAware subscribing: {e:?}"
                    ))
                })?;
            let _ = self.active_wifi_aware_subscribes.fetch_add(1, Ordering::SeqCst);
            let weak_self = self.weak_self.lock().expect("weak_self mutex is poisoned").clone();
            Ok(Box::new(WifiAwareSubscribeHandleWrapper {
                inner: Some(inner_handle),
                manager: weak_self,
            }))
        } else {
            Err(MediumError::UnsupportedMedium(ConnectionMedium::WifiAware))
        }
    }

    fn adhoc_wifi_lock(&self) -> Arc<AsyncMutex<()>> {
        self.adhoc_wifi_lock.clone()
    }
}

impl AdhocNetworkManagerImpl {
    #[allow(clippy::expect_used)]
    pub fn set_weak_self(&self, weak: Weak<Self>) {
        *self.weak_self.lock().expect("weak_self mutex is poisoned") = Some(weak);
    }

    #[allow(dead_code)]
    pub async fn network(&self) -> Option<Arc<AsyncMutex<Box<dyn Network>>>> {
        let lock = self.network_contexts.lock().await;
        for weak in lock.iter() {
            if let Some(ctx) = weak.upgrade() {
                return Some(ctx.network.clone());
            }
        }
        None
    }

    pub(crate) fn decrement_publishes(&self) {
        let _ = self.active_wifi_aware_publishes.fetch_sub(1, Ordering::SeqCst);
    }

    pub(crate) fn decrement_subscribes(&self) {
        let _ = self.active_wifi_aware_subscribes.fetch_sub(1, Ordering::SeqCst);
    }

    pub fn new(
        io_context: IOContext,
        wifi_direct_api: Option<Arc<AsyncMutex<dyn WifiDirectMedium>>>,
        wifi_aware_api: Option<Arc<AsyncMutex<dyn wifi_aware::WifiAwareMedium>>>,
        wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>>,
        incoming_connection_sender: mpsc::Sender<Box<dyn IncomingConnectionListener>>,
    ) -> Self {
        let wifi_medium_api = wifi_direct_api
            .map(|api| Arc::new(AsyncMutex::new(WifiMediumApi::new(api, wifi_utilities_api))));
        Self {
            io_context,
            network_contexts: AsyncMutex::new(Vec::new()),
            incoming_connection_sender,
            wifi_medium_api,
            wifi_aware_api,
            active_wifi_aware_publishes: AtomicUsize::new(0),
            active_wifi_aware_subscribes: AtomicUsize::new(0),
            weak_self: Mutex::new(None),
            adhoc_wifi_lock: Arc::new(AsyncMutex::new(())),
            wifi_aware_publish_session: Arc::new(AsyncMutex::new(None)),
        }
    }

    async fn host_network(
        &self,
        request: NetworkRequest,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn Network>, MediumError> {
        let network: Box<dyn Network> = match request {
            NetworkRequest::WifiDirectHost { ssid, password, frequency } => {
                if let Some(wifi_medium_api_mutex) = &self.wifi_medium_api {
                    let config = WifiDirectGroupConfig {
                        ssid,
                        passphrase: password,
                        channel: frequency.map(|f| f as u16),
                    };

                    let api = wifi_medium_api_mutex.lock().await;
                    let mut wifi_direct = api.wifi_direct_api.lock().await;

                    let group = tokio::select! {
                        _ = cancellation_token.cancelled() => {
                            return Err(MediumError::OperationCancelled);
                        }

                        res = wifi_direct.create_group(config, cancellation_token.clone()) => {
                            res.map_err(|e| MediumError::InternalError(format!("Failed to create WifiDirect group: {e:?}")))?
                        }
                    };
                    let group_handle = WifiDirectGroupHandle {
                        group,
                        wifi_medium_api: wifi_medium_api_mutex.clone(),
                        io_context: self.io_context.clone(),
                    };

                    Box::new(group_handle)
                } else {
                    return Err(MediumError::UnsupportedMedium(ConnectionMedium::WifiDirect {
                        network_role: NetworkRole::Host,
                    }));
                }
            }
            NetworkRequest::WifiAwareDataPathResponder { .. } => {
                let connection = {
                    let mut session_lock = self.wifi_aware_publish_session.lock().await;
                    if let Some(session) = &mut *session_lock {
                        tokio::select! {
                            _ = cancellation_token.cancelled() => {
                                return Err(MediumError::OperationCancelled);
                            }
                            res = session.connection_rx.recv() => {
                                res.ok_or_else(|| MediumError::InternalError("Publish connection channel closed".to_string()))?
                            }
                        }
                    } else {
                        return Err(MediumError::InvalidState);
                    }
                };

                let handle = WifiAwareNetworkHandle {
                    connection: Some(connection),
                    publish_handle: None,
                    subscribe_handle: None,
                    role: NetworkRole::Host,
                    io_context: self.io_context.clone(),
                    cancellation_token,
                };
                Box::new(handle)
            }
            _ => return Err(MediumError::InvalidState),
        };

        Ok(network)
    }

    async fn join_network(
        &self,
        request: NetworkRequest,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn Network>, MediumError> {
        match request {
            NetworkRequest::WifiDirectClient { ssid, password, frequency } => {
                if let Some(wifi_medium_api_mutex) = &self.wifi_medium_api {
                    let tentative_group = WifiDirectGroupJoinRequest {
                        ssid,
                        passphrase: password,
                        frequency_mhz: frequency as u16,
                        target_device_name: None,
                    };

                    let api = wifi_medium_api_mutex.lock().await;
                    let mut wifi_direct = api.wifi_direct_api.lock().await;
                    let client_network_info = tokio::select! {
                        _ = cancellation_token.cancelled() => {
                            return Err(MediumError::OperationCancelled);
                        }
                        res = wifi_direct.connect_to_group(tentative_group.clone(), cancellation_token.clone()) => {
                            res.map_err(|e| MediumError::InternalError(format!("Failed to join WifiDirect group: {e:?}")))?
                        }
                    };

                    let client_handle = WifiDirectClientHandle {
                        wifi_medium_api: wifi_medium_api_mutex.clone(),
                        local_ip_addr: client_network_info.interface_ip_addr,
                        scope_id: client_network_info.scope_id,
                        group_token: client_network_info.group_token,
                        io_context: self.io_context.clone(),
                    };
                    Ok(Box::new(client_handle))
                } else {
                    Err(MediumError::UnsupportedMedium(ConnectionMedium::WifiDirect {
                        network_role: NetworkRole::Client,
                    }))
                }
            }
            NetworkRequest::WifiAwareDataPathInitiator {
                peer_handle,
                service_name: _,
                password,
                port,
            } => {
                if let Some(wifi_aware_api_mutex) = &self.wifi_aware_api {
                    let mut api = wifi_aware_api_mutex.lock().await;

                    let use_pairing = if let Ok(wifi_utils) = self.get_wifi_utils().await {
                        wifi_utils.is_aware_supported().await
                    } else {
                        false
                    };

                    let pairing_config = if use_pairing {
                        Some(wifi_aware::WifiAwarePairingConfig {
                            is_pairing_enabled: true,
                            is_pairing_match_filter_supported: false,
                            peer_device_alias: None,
                        })
                    } else {
                        None
                    };

                    let connection_config = wifi_aware::WifiAwareConnectionConfig {
                        password: password.clone(),
                        port,
                        pairing_config,
                    };

                    let connection = api
                        .connect_to_publisher(
                            &peer_handle,
                            connection_config,
                            cancellation_token.clone(),
                        )
                        .await
                        .map_err(|e| {
                            MediumError::InternalError(format!(
                                "Failed to connect to publisher: {e:?}"
                            ))
                        })?;

                    let handle = WifiAwareNetworkHandle {
                        connection: Some(connection),
                        publish_handle: None,
                        subscribe_handle: None,
                        role: NetworkRole::Client,
                        io_context: self.io_context.clone(),
                        cancellation_token,
                    };
                    Ok(Box::new(handle))
                } else {
                    Err(MediumError::UnsupportedMedium(ConnectionMedium::WifiAware))
                }
            }
            _ => Err(MediumError::InvalidState),
        }
    }

    async fn get_wifi_utils(&self) -> Result<Arc<dyn WifiMediumUtilities>, MediumError> {
        if let Some(api_mutex) = &self.wifi_medium_api {
            let api = api_mutex.lock().await;
            if let Some(utils) = &api.wifi_utilities_api {
                return Ok(utils.clone());
            }
        }
        log::error!("Unable to retrieve wifi_utils");
        Err(MediumError::InvalidState)
    }
}

struct WifiAwarePublishHandleWrapper {
    manager: Option<Weak<AdhocNetworkManagerImpl>>,
}

#[async_trait]
impl wifi_aware::WifiAwarePublishHandle for WifiAwarePublishHandleWrapper {
    fn incoming_connections(
        &mut self,
    ) -> Result<mpsc::Receiver<Box<dyn wifi_aware::WifiAwareConnection>>, wifi_aware::WifiAwareError>
    {
        Err(wifi_aware::WifiAwareError::NotAvailable)
    }

    async fn stop_publishing(mut self: Box<Self>) -> Result<(), wifi_aware::WifiAwareError> {
        if let Some(manager) = self.manager.take() {
            if let Some(mgr) = manager.upgrade() {
                let mut session_lock = mgr.wifi_aware_publish_session.lock().await;
                if let Some(session) = session_lock.take() {
                    session.handle.stop_publishing().await?;
                }
            }
        }
        Ok(())
    }
}

impl Drop for WifiAwarePublishHandleWrapper {
    fn drop(&mut self) {
        if let Some(manager) = self.manager.take() {
            if let Some(mgr) = manager.upgrade() {
                mgr.decrement_publishes();
                let mgr_clone = mgr.clone();
                #[allow(clippy::let_underscore_future)]
                let _ = tokio::spawn(async move {
                    let mut session_lock = mgr_clone.wifi_aware_publish_session.lock().await;
                    if let Some(session) = session_lock.take() {
                        if let Err(e) = session.handle.stop_publishing().await {
                            log::warn!("Failed to stop publishing in drop: {e:?}");
                        }
                    }
                });
            }
        }
    }
}

struct WifiAwareSubscribeHandleWrapper {
    inner: Option<Box<dyn wifi_aware::WifiAwareSubscribeHandle>>,
    manager: Option<Weak<AdhocNetworkManagerImpl>>,
}

#[async_trait]
impl wifi_aware::WifiAwareSubscribeHandle for WifiAwareSubscribeHandleWrapper {
    fn discovered_peers(
        &mut self,
    ) -> Result<mpsc::Receiver<wifi_aware::WifiAwarePeer>, wifi_aware::WifiAwareError> {
        if let Some(inner) = &mut self.inner {
            inner.discovered_peers()
        } else {
            Err(wifi_aware::WifiAwareError::NotAvailable)
        }
    }

    async fn stop_subscribing(mut self: Box<Self>) -> Result<(), wifi_aware::WifiAwareError> {
        if let Some(inner) = self.inner.take() {
            inner.stop_subscribing().await
        } else {
            Ok(())
        }
    }
}

impl Drop for WifiAwareSubscribeHandleWrapper {
    fn drop(&mut self) {
        if let Some(manager) = self.manager.take() {
            if let Some(mgr) = manager.upgrade() {
                mgr.decrement_subscribes();
            }
        }
    }
}
