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

use crate::analytics::{get_logger, AnalyticsEvent};
use crate::broadcast::fast_init_scan::{FastInitScan, FastInitScanState};
use crate::broadcast::{
    BroadcastEngine, BroadcastEngineRequest, BroadcastEngineRequestPerIdentity, BroadcastError,
    BroadcastManager,
};
use crate::connection::ConnectionManager;
use crate::discovery::fast_init_adv::DiscoveryType;
use crate::{
    AlreadySubscribed, BroadcastHandle, BroadcastProtocol, BroadcastRequest, ConnectionHandle,
    DeviceCapability, DiscoveryProtocol, NearbyActiveDiscovery, ProximityInfo,
};
use async_trait::async_trait;
use log::{info, warn};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use tokio::sync::mpsc::{Receiver, Sender};
use tokio::sync::{watch, Mutex as TokioMutex};
use tokio::task::JoinHandle;

/// `BroadcastManagerImpl` is the main implementation of the `BroadcastManager` trait.
///
/// It orchestrates device broadcasting by coordinating the `BroadcastEngine` for low-level
/// advertising, the `ConnectionManager` for handling incoming connections, and the
/// `FastInitScan` for detecting nearby active discoverers.
pub(crate) struct BroadcastManagerImpl {
    /// The shared inner state of the manager.
    inner: Arc<ManagerInner>,
    /// A handle to the background task that listens for Fast Init scan state changes.
    fast_init_scan_task: JoinHandle<()>,
    /// A handle to the background task that listens for virtual incoming connections.
    incoming_connection_task: JoinHandle<()>,
    /// Atomically generates unique IDs for broadcast handles.
    next_handle_id: AtomicU64,
}

impl Drop for BroadcastManagerImpl {
    fn drop(&mut self) {
        self.fast_init_scan_task.abort();
        self.incoming_connection_task.abort();
    }
}

/// Holds the internal state and logic for the `BroadcastManager`.
/// This struct is wrapped in an `Arc` to be shared safely across tasks.
struct ManagerInner {
    /// Manages connections to other devices.
    connection_manager: Arc<dyn ConnectionManager>,
    /// The underlying broadcast engine (e.g., BLE, Wi-Fi Aware).
    engine: Arc<dyn BroadcastEngine>,
    fast_init_scan: Arc<dyn FastInitScan>,
    /// Active handle proxies, keyed by their unique handle ID.
    ///
    /// NOTE: We use a `std::sync::RwLock` here instead of a tokio `RwLock`.
    /// This is safe in an async context because the lock is only held for a short
    /// duration during which no `.await` calls are made. This prevents blocking
    /// the async runtime thread.
    handle_proxies: RwLock<HashMap<u64, Arc<HandleProxy>>>,

    /// A `watch` channel sender to notify other components of changes to the set of registered
    /// discovery protocols.
    registered_discovery_protocol_sender: watch::Sender<HashSet<DiscoveryProtocol>>,
    /// A global lock to serialize handle operations (new, update, close) to ensure state consistency.
    global_handle_lock: TokioMutex<()>,
}

/// A proxy for a broadcast handle, holding its state and communication channels.
struct HandleProxy {
    /// The broadcast request associated with this handle.
    request: RwLock<BroadcastRequest>,
    /// Sender for incoming connection handles.
    event_sender: Sender<Box<dyn ConnectionHandle>>,
    /// A watcher that broadcasts the state of nearby active discovery to the client.
    nearby_active_discovery_watcher: watch::Sender<NearbyActiveDiscovery>,
}

/// The client-facing implementation of a broadcast handle.
struct BroadcastHandleImpl {
    handle_id: u64,
    manager_inner: Arc<ManagerInner>,
    event_receiver: Option<Receiver<Box<dyn ConnectionHandle>>>,
}

#[async_trait]
impl BroadcastHandle for BroadcastHandleImpl {
    /// Retrieves the incoming connection receiver.
    fn incoming_connections(
        &mut self,
    ) -> Result<Receiver<Box<dyn ConnectionHandle>>, AlreadySubscribed> {
        self.event_receiver.take().ok_or(AlreadySubscribed {})
    }

    fn nearby_active_discovery(&self) -> watch::Receiver<NearbyActiveDiscovery> {
        // SAFETY: This is safe because a handle cannot exist without a proxy.
        #[allow(clippy::expect_used)]
        self.proxy().expect("Can't find proxy").nearby_active_discovery_watcher.subscribe()
    }

    async fn close(self: Box<Self>) {
        // The global lock serializes all handle modifications.
        let _lock = self.manager_inner.global_handle_lock.lock().await;
        self.manager_inner.handle_close(self.handle_id).await;
    }
}

impl BroadcastHandleImpl {
    fn proxy(&self) -> Option<Arc<HandleProxy>> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let proxies =
            self.manager_inner.handle_proxies.read().expect("Poisoned handle_proxies lock");
        proxies.get(&self.handle_id).cloned()
    }
}

#[async_trait]
impl BroadcastManager for BroadcastManagerImpl {
    async fn new_handle(
        &self,
        request: BroadcastRequest,
    ) -> crate::broadcast::Result<Box<dyn BroadcastHandle>> {
        info!("BroadcastManager: new_handle called with request: {request:?}");
        info!(
            "[NEARBY_FLOW] BroadcastManager: Starting new broadcast handle for protocol: {:?}",
            request.protocol
        );
        // The global lock serializes all handle modifications.
        let _lock = self.inner.global_handle_lock.lock().await; // Acquire global lock
        #[cfg(feature = "apple")]
        self.enforce_apple_restrictions(&request)?;

        let requests = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let proxies = self.inner.handle_proxies.read().expect("Poisoned handle_proxies lock");

            #[cfg(not(feature = "apple"))]
            {
                let discovery_protocol: DiscoveryProtocol = (&request.protocol).into();
                if Self::find_proxy_by_protocol(&proxies, &discovery_protocol).is_some() {
                    return Err(BroadcastError::ExistingProtocol { protocol: discovery_protocol });
                }
            }

            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut requests: Vec<BroadcastRequest> = proxies
                .values()
                .map(|proxy| proxy.request.read().expect("Poisoned request lock").clone())
                .collect();
            requests.push(request.clone());
            requests
        };
        self.inner.update_engine_request(requests).await?;
        // Notify listeners of the new registered discovery protocol.
        self.inner.registered_discovery_protocol_sender.send_modify(|m| {
            let _ = m.insert((&request.protocol).into());
        });
        let (event_sender, event_receiver) = tokio::sync::mpsc::channel(100);
        let (nearby_active_discovery_watcher, _) = watch::channel(NearbyActiveDiscovery::Absent);
        get_logger().log(AnalyticsEvent::BroadcastStarted { protocol: request.protocol().clone() });
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut proxies = self.inner.handle_proxies.write().expect("Poisoned handle_proxies lock"); // Acquire write lock for proxies
        let handle_id = self.next_handle_id.fetch_add(1, Ordering::SeqCst);
        let _ = proxies.insert(
            handle_id,
            Arc::new(HandleProxy {
                request: RwLock::new(request),
                event_sender,
                nearby_active_discovery_watcher,
            }),
        );
        Ok(Box::new(BroadcastHandleImpl {
            handle_id,
            manager_inner: self.inner.clone(),
            event_receiver: Some(event_receiver),
        }))
    }

    fn registered_protocols(&self) -> watch::Receiver<HashSet<DiscoveryProtocol>> {
        self.inner.registered_discovery_protocol_sender.subscribe()
    }
}

impl BroadcastManagerImpl {
    /// On Apple platforms, enforces that only one broadcast handle can exist at any time,
    /// and that its visibility scope is public.
    #[cfg(feature = "apple")]
    fn enforce_apple_restrictions(
        &self,
        request: &BroadcastRequest,
    ) -> crate::broadcast::Result<()> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let proxies = self.inner.handle_proxies.read().expect("Poisoned handle_proxies lock");

        if proxies.values().next().is_some() {
            return Err(BroadcastError::OnlySingleHandleAllowed);
        }

        if let BroadcastProtocol::Presence { visibility_scope, .. } = &request.protocol {
            if *visibility_scope != crate::VisibilityScope::Public {
                return Err(BroadcastError::ApplePublicVisibilityRequired);
            }
        }

        Ok(())
    }
    pub(crate) fn new(
        engine: Arc<dyn BroadcastEngine>,
        connection_manager: Arc<dyn ConnectionManager>,
        fast_init_scan: Arc<dyn FastInitScan>,
        registered_discovery_protocol_sender: watch::Sender<HashSet<DiscoveryProtocol>>,
    ) -> Self {
        let inner = Arc::new(ManagerInner {
            connection_manager,
            engine,
            fast_init_scan: fast_init_scan.clone(),
            handle_proxies: Default::default(),
            registered_discovery_protocol_sender,
            global_handle_lock: Default::default(),
        });
        Self {
            inner: inner.clone(),
            fast_init_scan_task: Self::subscribe_to_fast_init_scan(inner.clone(), fast_init_scan),
            incoming_connection_task: Self::subscribe_to_incoming_connections(inner),
            next_handle_id: Default::default(),
        }
    }

    /// Spawns a background task to listen for changes from the `FastInitScan` module
    /// and update the active discovery state for clients.
    fn subscribe_to_fast_init_scan(
        inner: Arc<ManagerInner>,
        fast_init_scan: Arc<dyn FastInitScan>,
    ) -> JoinHandle<()> {
        let mut state_rx = fast_init_scan.fast_init_scan_state();
        tokio::spawn(async move {
            loop {
                let fast_init_scan_state = state_rx.borrow_and_update().clone();
                Self::update_active_discovery_state(&inner, fast_init_scan_state).await;
                if state_rx.changed().await.is_err() {
                    break;
                }
            }
        })
    }

    /// Processes a new state from the `FastInitScan` module, informs the `BroadcastEngine`
    /// of detected services, and notifies relevant clients about nearby active discoverers.
    async fn update_active_discovery_state(
        inner: &ManagerInner,
        fast_init_scan_state: FastInitScanState,
    ) {
        let state = match fast_init_scan_state {
            FastInitScanState::Detected {
                discovery_type: DiscoveryType::Active,
                active_services,
            } => {
                // Only active mode requests engine switching mediums.
                inner.engine.fast_init_detected(active_services.keys().cloned().collect()).await;
                active_services
            }
            _ => {
                inner.engine.fast_init_not_detected().await;
                HashMap::new()
            }
        };
        // A read lock is enough as we are only notifying handle proxies.
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let proxies = inner.handle_proxies.read().expect("Poisoned handle_proxies lock");
        for proxy in proxies.values() {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let request = proxy.request.read().expect("Poisoned handle request");
            let BroadcastProtocol::Presence { service_id, device_capabilities, .. } =
                &request.protocol;
            {
                let nearby_discovery_state =
                    if let Some((required_capabilities, proximity)) = state.get(service_id) {
                        Self::match_device_capabilities(
                            device_capabilities,
                            proximity,
                            required_capabilities,
                        )
                    } else {
                        NearbyActiveDiscovery::Absent
                    };
                info!("Nearby Discovery state: {nearby_discovery_state:?}");
                let _ = proxy.nearby_active_discovery_watcher.send_if_modified(|state| {
                    if *state != nearby_discovery_state {
                        *state = nearby_discovery_state;
                        return true;
                    }
                    false
                });
            };
        }
    }

    fn match_device_capabilities(
        device_capabilities: &Option<HashSet<DeviceCapability>>,
        proximity: &Option<ProximityInfo>,
        required_capabilities: &HashSet<DeviceCapability>,
    ) -> NearbyActiveDiscovery {
        if let Some(device_capabilities) = device_capabilities {
            // If the broadcaster specifies capabilities, check for a match with the discoverer's
            // requirements.
            let matched_capabilities: HashSet<_> =
                required_capabilities.intersection(device_capabilities).copied().collect();
            if matched_capabilities.is_empty() && !required_capabilities.is_empty() {
                NearbyActiveDiscovery::Absent
            } else {
                NearbyActiveDiscovery::Present {
                    proximity: *proximity,
                    required_capabilities: matched_capabilities,
                }
            }
        } else {
            // If the broadcaster specifies no capabilities, it's considered a match. No
            // capabilities are returned, as none were advertised.
            NearbyActiveDiscovery::Present {
                proximity: *proximity,
                required_capabilities: HashSet::new(),
            }
        }
    }

    /// Spawns a background task to listen for "virtual" incoming connections that are
    /// initiated by other means (e.g., discovery) and routed through the `ConnectionManager`.
    fn subscribe_to_incoming_connections(inner: Arc<ManagerInner>) -> JoinHandle<()> {
        let connection_manager = inner.connection_manager.clone();
        tokio::spawn(async move {
            while let Some((protocol, connection)) =
                connection_manager.virtual_incoming_connection().await
            {
                Self::incoming_connection(inner.clone(), protocol, connection).await;
            }
        })
    }

    /// Routes a new incoming connection (from any source) to the appropriate client handle
    /// based on the connection's `DiscoveryProtocol`.
    async fn incoming_connection(
        inner: Arc<ManagerInner>,
        protocol: DiscoveryProtocol,
        handle: Box<dyn ConnectionHandle>, // The incoming connection handle
    ) {
        info!("[NEARBY_FLOW] BroadcastManager: Received incoming connection request for protocol: {protocol:?}");
        // The global lock prevents race conditions with handle creation/destruction.
        let _lock = inner.global_handle_lock.lock().await;
        let proxy = {
            // Find the matching handle proxy
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let proxies = inner.handle_proxies.read().expect("Poisoned handle_proxies lock");
            Self::find_proxy_by_protocol(&proxies, &protocol)
        };
        if let Some((handle_id, proxy)) = proxy {
            if proxy.event_sender.send(handle).await.is_err() {
                // Client dropped.
                warn!("Incoming connection requested to dropped client.");
                inner.handle_close(handle_id).await;
            };
        } else {
            warn!("Incoming connection without matching client.");
        }
    }

    /// Finds a handle proxy broadcasting with a protocol that matches the given discovery protocol.
    fn find_proxy_by_protocol(
        proxies: &HashMap<u64, Arc<HandleProxy>>,
        protocol: &DiscoveryProtocol,
    ) -> Option<(u64, Arc<HandleProxy>)> {
        proxies.iter().find_map(|(handle_id, proxy)| {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let request = proxy.request.read().expect("RwLock for request was poisoned");
            let requested_protocol: DiscoveryProtocol = (&request.protocol).into();
            if requested_protocol == *protocol {
                Some((*handle_id, proxy.clone()))
            } else {
                None
            }
        })
    }
}

impl ManagerInner {
    /// Translates a list of public `BroadcastRequest`s into a single internal
    /// `BroadcastEngineRequest` and sends it to the engine.
    async fn update_engine_request(
        &self,
        requests: Vec<BroadcastRequest>,
    ) -> Result<(), BroadcastError> {
        info!("BroadcastManager: update_engine_request called with requests: {requests:?}");
        let mut engine_request = BroadcastEngineRequest {
            services: Default::default(),
            device_capabilities: Default::default(),
        };
        requests.iter().for_each(|request| match &request.protocol {
            BroadcastProtocol::Presence {
                service_id,
                data_elements,
                visibility_scope,
                device_capabilities,
            } => {
                let entry =
                    engine_request.services.entry(visibility_scope.clone()).or_insert_with(|| {
                        BroadcastEngineRequestPerIdentity {
                            services: HashSet::new(),
                            data_elements: Default::default(),
                        }
                    });
                let _ = entry.services.insert(*service_id);
                entry.data_elements.extend(data_elements.clone());
                if let Some(device_capabilities) = device_capabilities {
                    engine_request.device_capabilities.extend(device_capabilities);
                }
            }
        });
        info!("Updating broadcast engine requests {requests:?}");
        let should_enable_fast_init_scan = requests
            .iter()
            .any(|request| matches!(request.protocol(), BroadcastProtocol::Presence { .. }));
        if should_enable_fast_init_scan {
            info!("BroadcastManager starts fast init scan");
            self.fast_init_scan.enable_fast_init_scan().await;
        } else {
            self.fast_init_scan.disable_fast_init_scan().await;
        }

        self.engine.set_request(engine_request).await
    }

    /// Handles the closing of a broadcast handle by removing its proxy and updating the
    /// `BroadcastEngine` with the remaining active requests.
    async fn handle_close(&self, handle_id: u64) {
        info!("BroadcastManager: handle_close called with handle_id: {handle_id}");
        let requests: Vec<BroadcastRequest> = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut proxies = self.handle_proxies.write().expect("Poisoned handle_proxies lock");
            let proxy = proxies.remove(&handle_id);
            if let Some(proxy) = proxy {
                // Notify listeners that the discovery protocol is being removed.
                self.registered_discovery_protocol_sender.send_modify(|m| {
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::expect_used)]
                    let request = proxy.request.read().expect("Proxy lock is poisoned");
                    let removed_discovery_protocol: DiscoveryProtocol = (&request.protocol).into();
                    let _ = m.remove(&removed_discovery_protocol);
                    get_logger().log(AnalyticsEvent::BroadcastStopped {
                        protocol: request.protocol().clone(),
                    });
                });
            } else {
                return;
            }
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            proxies
                .values()
                .map(|proxy| proxy.request.read().expect("RwLock for request was poisoned").clone())
                .collect()
        };
        // It's possible for this to fail, but we should still proceed. Log the error.
        if let Err(e) = self.update_engine_request(requests).await {
            warn!("Failed to update broadcast engine after closing handle: {e}");
        }
    }
}
