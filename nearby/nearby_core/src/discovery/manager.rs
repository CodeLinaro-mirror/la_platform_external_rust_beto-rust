// Copyright 2025 Google LLC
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

//! This module implements the `DiscoveryManager`, which orchestrates device discovery.
//! It multiplexes multiple client requests into a single set of instructions for the
//! underlying discovery and advertising engines.

use crate::analytics::{get_logger, AnalyticsEvent};
use crate::discovery::{
    ConnectionPrerequisites, DeviceUniqueId, DiscoveredDeviceInfo, DiscoveryEngine,
    DiscoveryEnginePriority, DiscoveryError, DiscoveryManager,
};

use crate::discovery::fast_init_adv::{DiscoveryType, FastInitAdv};
use crate::ranging::{RangingHandle, RangingManager};
use crate::DiscoveryEvent::{Discovered, Lost, Update};
use crate::{
    AlreadySubscribed, BetoCoreError, DeviceCapability, DeviceInfo, DiscoveryEvent,
    DiscoveryHandle, DiscoveryPriority, DiscoveryProtocol, DiscoveryRequest, NearbyDevice,
    ProximityInfo, RangingAccuracyRequirement, VisibilityScope,
};
use async_trait::async_trait;
use log::{info, warn};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock, RwLockReadGuard};
use std::vec;
use tokio::sync::mpsc::{Receiver, Sender};
use tokio::sync::{watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;

/// `DiscoveryManagerImpl` is the main implementation of the `DiscoveryManager` trait.
/// It orchestrates device discovery by coordinating various components like
/// `DiscoveryEngine`, `RangingManager`, and `FastInitAdv`.
pub(crate) struct DiscoveryManagerImpl {
    /// The shared inner state of the manager.
    inner: Arc<ManagerInner>,
    /// Atomically generates unique IDs for discovery handles.
    next_handle_id: AtomicU64,
    /// A handle to the background task that listens for device discovery changes.
    device_discovery_observing_task: JoinHandle<()>,
}

impl Drop for DiscoveryManagerImpl {
    fn drop(&mut self) {
        self.device_discovery_observing_task.abort();
    }
}

#[async_trait]
impl DiscoveryManager for DiscoveryManagerImpl {
    /// Creates a new discovery handle for a given request. A specific discovery protocol can only be
    /// requested once.
    async fn new_handle(
        &self,
        request: DiscoveryRequest,
    ) -> crate::discovery::Result<Box<dyn DiscoveryHandle>> {
        info!("DiscoveryManager: new_handle called with request: {request:?}");
        info!(
            "[NEARBY_FLOW] DiscoveryManager: Starting new discovery handle for protocol: {:?}",
            request.protocol
        );
        // The global lock serializes all handle modifications (new, update, close).
        let _lock = self.inner.global_handle_lock.lock().await;
        let (requests, handle_id) = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let proxies = self.inner.handle_proxies.read().expect("Poisoned request lock");
            if Self::find_proxy_by_protocol(&proxies, &request.protocol).is_some() {
                return Err(DiscoveryError::ExistingProtocol { protocol: request.protocol });
            }
            let handle_id = self.next_handle_id.fetch_add(1, Ordering::SeqCst);
            let effective_requests =
                Self::calculate_effective_requests(&proxies, Some((handle_id, &request)), None);
            (effective_requests, handle_id)
        };
        // Update the underlying engines with the new aggregated request list.
        self.inner.update_engine_and_fast_init_adv(&requests).await?;

        let (event_sender, event_receiver) = tokio::sync::mpsc::channel(100);
        get_logger().log(AnalyticsEvent::DiscoveryStarted {
            protocol: request.protocol().clone(),
            visibility_scope: request.visibility_scope().clone(),
        });
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut proxies = self.inner.handle_proxies.write().expect("Poisoned proxy lock");
        let _ = proxies.insert(
            handle_id,
            Arc::new(HandleProxy {
                request: RwLock::new(request),
                reported_devices: Default::default(),
                event_sender,
            }),
        );
        Ok(Box::new(DiscoveryHandleImpl {
            handle_id,
            manager_inner: self.inner.clone(),
            event_receiver: Some(event_receiver),
        }))
    }

    /// Looks up the necessary information to establish a connection to a discovered device.
    ///
    /// This function performs the following steps:
    /// 1. Finds the `HandleProxy` that is currently reporting the given `NearbyDevice`.
    ///    This tells us the `DeviceUniqueId` and the `DiscoveryProtocol`.
    /// 2. Retrieves the full `DiscoveredDeviceInfo` for the device from the `DiscoveryEngine`.
    /// 3. Extracts the `identity_handle` from the `DiscoveredDeviceInfo` if the device was discovered
    ///    via the `Presence` protocol and the visibility scope matches.
    /// 4. Returns a `ConnectionPrerequisites` struct containing all the information needed
    ///    by the `ConnectionManager` to initiate a connection.
    fn lookup_connection_prerequisites(
        &self,
        device: &NearbyDevice,
    ) -> Option<ConnectionPrerequisites> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let handle_proxies = self.inner.handle_proxies.read().expect("Poisoned proxy lock");
        let (device_unique_id, protocol) = handle_proxies.values().find_map(|proxy| {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            proxy
                .reported_devices
                .read()
                .expect("Poisoned discovered device lock")
                .get(&device.device_id)
                .map(|(device_unique_id, _)| {
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::expect_used)]
                    let request = proxy.request.read().expect("Poisoned request lock");
                    (device_unique_id.clone(), request.protocol.clone())
                })
        })?;
        let device_info_list_receiver = self.inner.engine.discovered_device_info_list();
        let device_info_list = device_info_list_receiver.borrow();
        let device_info = device_info_list.get(&device_unique_id)?;
        let identity_handle = match &device.device_info {
            DeviceInfo::Presence { visibility_scope, .. } => {
                if let Some(properties) = &device_info.device_properties {
                    properties.identity_handle_map.get(visibility_scope).cloned()
                } else {
                    None
                }
            }
            DeviceInfo::Legacy { .. } => None,
        }
        .flatten();
        Some(ConnectionPrerequisites { device_unique_id, protocol, identity_handle })
    }
}

/// Holds the internal, shared state for the `DiscoveryManager`.
struct ManagerInner {
    /// The underlying discovery engine (e.g., BLE, Wi-Fi Aware).
    engine: Arc<dyn DiscoveryEngine>,
    /// Manages fast initiation advertisements.
    fast_init_adv: Arc<dyn FastInitAdv>,
    /// Active discovery handles, keyed by their unique ID.
    handle_proxies: RwLock<HashMap<u64, Arc<HandleProxy>>>,
    /// A global lock to serialize handle operations to ensure state consistency.
    global_handle_lock: AsyncMutex<()>,
    /// Manages ranging (distance measurement) to nearby devices.
    ranging_control: Arc<dyn RangingManager>,
    /// Active ranging handles, keyed by the device's unique ID.
    ranging_handles: RwLock<HashMap<DeviceUniqueId, Box<dyn RangingHandle>>>,
}

impl ManagerInner {
    /// Updates the discovery engine's priority based on the highest priority of active requests.
    async fn update_engine_request(
        &self,
        requests: &[DiscoveryRequest],
    ) -> crate::discovery::Result<()> {
        info!("DiscoveryManager: update_engine_request called with requests: {requests:?}");
        let max_priority = requests
            .iter()
            .map(|request| match request.priority {
                DiscoveryPriority::Passive => DiscoveryEnginePriority::Passive,
                DiscoveryPriority::Ambient => DiscoveryEnginePriority::Ambient,
                DiscoveryPriority::Active => DiscoveryEnginePriority::Active,
            })
            .max()
            .unwrap_or(DiscoveryEnginePriority::Off);
        self.engine.set_priority(max_priority).await
    }

    /// Updates both the discovery engine and fast init advertising based on current requests.
    async fn update_engine_and_fast_init_adv(
        &self,
        requests: &[DiscoveryRequest],
    ) -> crate::discovery::Result<()> {
        self.update_engine_request(requests).await?;
        self.set_fast_init_adv(requests).await;
        Ok(())
    }
    /// Sets the fast initiation advertising services based on active and ambient requests.
    async fn set_fast_init_adv(&self, requests: &[DiscoveryRequest]) {
        info!("DiscoveryManager: set_fast_init_adv called with requests: {requests:?}");
        let mut service_ids = HashSet::new();
        let mut required_capabilities = HashSet::new();
        let mut discovery_type = DiscoveryType::Ambient;
        for request in requests.iter() {
            let DiscoveryProtocol::Presence { service_id } = &request.protocol;
            {
                if request.priority != DiscoveryPriority::Passive {
                    let _ = service_ids.insert(*service_id);
                }
                if request.priority == DiscoveryPriority::Active {
                    discovery_type = DiscoveryType::Active;
                }
                required_capabilities.extend(request.required_capabilities.clone());
            }
        }
        if service_ids.is_empty() {
            self.fast_init_adv.disable_fast_init_adv().await;
        } else {
            self.fast_init_adv
                .set_fast_init_adv(service_ids, discovery_type, required_capabilities)
                .await;
        }
    }
}

/// A proxy for a discovery handle, holding its state and communication channels.
struct HandleProxy {
    /// The discovery request associated with this handle.
    request: RwLock<DiscoveryRequest>,
    /// Devices that have been reported to this handle, keyed by their `NearbyDevice` ID.
    reported_devices: RwLock<HashMap<u64, (DeviceUniqueId, DeviceInfo)>>,
    /// Sender for discovery events.
    event_sender: Sender<DiscoveryEvent>,
}

/// The client-facing implementation of a discovery handle.
struct DiscoveryHandleImpl {
    /// The unique ID for this handle.
    handle_id: u64,
    /// A reference to the shared manager state.
    manager_inner: Arc<ManagerInner>,
    /// Receiver for discovery events, wrapped for concurrent access.
    event_receiver: Option<Receiver<DiscoveryEvent>>,
}

#[async_trait]
impl DiscoveryHandle for DiscoveryHandleImpl {
    fn events(&mut self) -> Result<Receiver<DiscoveryEvent>, AlreadySubscribed> {
        self.event_receiver.take().ok_or(AlreadySubscribed {})
    }

    /// Updates the discovery request for this handle.
    async fn update(&self, request: DiscoveryRequest) -> Result<(), BetoCoreError> {
        let _lock = self.manager_inner.global_handle_lock.lock().await;
        let (requests, proxy) = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let proxies = self.manager_inner.handle_proxies.read().expect("Poisoned proxy lock");
            let proxy = proxies.get(&self.handle_id).ok_or(BetoCoreError::InvalidHandle)?.clone();
            let requests = DiscoveryManagerImpl::calculate_effective_requests(
                &proxies,
                Some((self.handle_id, &request)),
                None,
            );
            (requests, proxy)
        };
        self.manager_inner
            .update_engine_and_fast_init_adv(&requests)
            .await
            .map_err(|e| BetoCoreError::DiscoveryFailure(format!("Failed to update {e}")))?;
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut guard = proxy.request.write().expect("Poisoned request lock");
        *guard = request;
        Ok(())
    }

    /// Closes the discovery handle, stopping its participation in discovery.
    async fn close(self: Box<Self>) {
        self.manager_inner.handle_close(self.handle_id).await;
    }
}

impl ManagerInner {
    async fn handle_close(&self, handle_id: u64) {
        let _lock = self.global_handle_lock.lock().await;
        let requests: Vec<DiscoveryRequest> = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut proxies = self.handle_proxies.write().expect("Poisoned handle lock");
            let proxy = proxies.remove(&handle_id); // Remove the handle first
            if let Some(proxy) = proxy {
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                let protocol = proxy
                    .request
                    .read()
                    .expect("RwLock for request was poisoned")
                    .protocol()
                    .clone();
                get_logger().log(AnalyticsEvent::DiscoveryStopped { protocol });
            } else {
                warn!("The discovery handle was closed, but no matching handle proxy: handle_id={handle_id}");
            }
            DiscoveryManagerImpl::calculate_effective_requests(&proxies, None, Some(handle_id))
        };
        // If the update fails, we log the error but don't propagate it, as the handle
        // is already considered closed from the client's perspective.
        if let Err(e) = self.update_engine_and_fast_init_adv(&requests).await {
            warn!("Failed to update discovery engine and adv after closing handle: {e:?}");
        }
    }
}

impl DiscoveryManagerImpl {
    /// Creates a new `DiscoveryManagerImpl`.
    #[allow(unused)]
    pub(crate) fn new(
        engine: Arc<dyn DiscoveryEngine>,
        ranging_control: Arc<dyn RangingManager>,
        fast_init_adv: Arc<dyn FastInitAdv>,
    ) -> Self {
        let inner = Arc::new(ManagerInner {
            engine,
            ranging_control,
            fast_init_adv,
            handle_proxies: Default::default(),
            global_handle_lock: Default::default(),
            ranging_handles: Default::default(),
        });
        // Spawn a background task to listen for discovery events from the engine.
        let device_discovery_observing_task = Self::subscribe_to_discovery_events(inner.clone());

        Self { inner, next_handle_id: Default::default(), device_discovery_observing_task }
    }

    /// Spawns a background task that subscribes to and processes device discovery events
    /// from the `DiscoveryEngine`.
    fn subscribe_to_discovery_events(inner: Arc<ManagerInner>) -> JoinHandle<()> {
        info!("DiscoveryManager: subscribe_to_discovery_events loop started");
        let mut discovery_info_receiver = inner.engine.discovered_device_info_list();
        tokio::spawn(async move {
            loop {
                {
                    // The global lock ensures that no handle changes can occur while we are
                    // processing the device list.
                    let _lock = inner.global_handle_lock.lock().await;
                    let info_list = discovery_info_receiver.borrow_and_update();
                    {
                        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                        #[allow(clippy::expect_used)]
                        let proxies = inner.handle_proxies.read().expect("Poisoned handle lock");
                        // Set up or tear down ranging sessions based on the current device list
                        // and client requirements.
                        Self::setup_ranging(inner.clone(), &info_list, &proxies);
                        // Update which devices are reported to which clients.
                        Self::update_device_reporting(&inner, &info_list, &proxies);
                    }
                }
                // Wait for the discovery list to change.
                if discovery_info_receiver.changed().await.is_err() {
                    // The channel has been closed, so the task can exit.
                    return;
                };
            }
        })
    }

    /// Sets up or updates ranging for discovered devices based on client requests.
    fn setup_ranging(
        inner: Arc<ManagerInner>,
        info_list: &HashMap<DeviceUniqueId, DiscoveredDeviceInfo>,
        proxies: &RwLockReadGuard<HashMap<u64, Arc<HandleProxy>>>,
    ) {
        let ranging_accuracies = Self::ranging_accuracy_requirements(proxies, info_list);
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut ranging_handles =
            inner.ranging_handles.write().expect("Poisoned ranging_handles lock");

        // Remove ranging handles for devices that no longer require ranging.
        ranging_handles.retain(|id, handle| match ranging_accuracies.get(id) {
            Some(accuracy) => {
                // Update accuracy for existing ranging handles.
                handle.update_accuracy(*accuracy);
                true
            }
            None => false,
        });

        // Create new ranging handles for devices that need ranging but don't have a handle yet.
        for (device_unique_id, &accuracy) in ranging_accuracies.iter() {
            if !ranging_handles.contains_key(device_unique_id) {
                let handle = inner.ranging_control.new_handle(
                    device_unique_id.clone(),
                    accuracy,
                    inner.engine.rssi_for_device(device_unique_id),
                );
                // Subscribe to proximity updates from the new ranging handle.
                Self::subscribe_to_proximity_change(inner.clone(), handle.proximity());
                let _ = ranging_handles.insert(device_unique_id.clone(), handle);
            }
        }
    }

    /// Spawns a background task to listen for proximity changes from a `RangingHandle` and
    /// triggers a re-evaluation of device reporting.
    fn subscribe_to_proximity_change(
        inner: Arc<ManagerInner>,
        mut proximity_receiver: watch::Receiver<Option<ProximityInfo>>,
    ) {
        let mut discovery_info_receiver = inner.engine.discovered_device_info_list();
        // Tokio task does not need to be polled to do work.
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            loop {
                {
                    let _lock = inner.global_handle_lock.lock().await;
                    let guard = discovery_info_receiver.borrow_and_update();
                    let info_list = guard.deref();
                    {
                        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                        #[allow(clippy::expect_used)]
                        let proxies = inner.handle_proxies.read().expect("Poisoned lock");
                        // Re-run the device reporting logic with the updated proximity data.
                        Self::update_device_reporting(&inner, info_list, &proxies);
                    }
                }
                // Wait for the proximity info to change.
                if proximity_receiver.changed().await.is_err() {
                    return; // Channel closed.
                }
            }
        });
    }

    /// Updates which devices are reported to which handles based on current discovery and
    /// ranging data.
    fn update_device_reporting(
        inner: &ManagerInner,
        info_list: &HashMap<DeviceUniqueId, DiscoveredDeviceInfo>,
        proxies: &HashMap<u64, Arc<HandleProxy>>,
    ) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let ranging_handles = inner.ranging_handles.read().expect("Poisoned lock");
        let ranging_data_list: HashMap<_, _> = info_list
            .keys()
            .map(|physical_device_id| {
                (
                    physical_device_id.clone(),
                    Self::ranging_data(physical_device_id.clone(), &ranging_handles),
                )
            })
            .collect();

        for proxy in proxies.values() {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut reported_devices = proxy.reported_devices.write().expect("Poisoned lock");
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let request = proxy.request.read().expect("Poisoned lock");
            // Process all currently visible devices to see if they should be reported.
            for (physical_device_id, info) in info_list.iter() {
                Self::process_device_for_proxy(
                    proxy,
                    physical_device_id,
                    info,
                    &request,
                    ranging_data_list.get(physical_device_id).cloned().flatten(),
                    &mut reported_devices,
                );
            }

            // Identify and report devices that were previously reported but are no longer visible.
            Self::report_lost_devices(proxy, info_list, &mut reported_devices, &request);
        }
    }

    /// Processes a single discovered device for a single proxy, reporting it if it matches
    /// the proxy's criteria.
    fn process_device_for_proxy(
        proxy: &Arc<HandleProxy>,
        physical_device_id: &DeviceUniqueId,
        info: &DiscoveredDeviceInfo,
        request: &DiscoveryRequest,
        ranging_data: Option<ProximityInfo>,
        reported_devices: &mut HashMap<u64, (DeviceUniqueId, DeviceInfo)>,
    ) {
        let device_info_list = Self::should_report(info, request, ranging_data);
        if !device_info_list.is_empty() {
            for device_info in device_info_list {
                info!("DiscoveryManager: process_device_for_proxy: Reporting device {:?} for proxy with request {:?}", device_info, request.protocol);
                Self::check_discovery_update(
                    proxy,
                    physical_device_id.clone(),
                    device_info,
                    request,
                    reported_devices,
                );
            }
        } else {
            // If the device no longer matches the reporting criteria, check if it was
            // previously reported and, if so, report it as `Lost`.
            let device_id = Self::device_id(physical_device_id, &request.protocol);
            if let Some((_, reported_device)) = reported_devices.remove(&device_id) {
                info!("DiscoveryManager: process_device_for_proxy: Reporting LOST for device {:?} on proxy {:?}", reported_device, request.protocol);
                Self::report_unmatched_device_lost(proxy, device_id, reported_device);
            }
        }
    }

    /// Removes devices from the `reported_devices` map that are no longer in the `info_list`
    /// and reports them as lost.
    fn report_lost_devices(
        proxy: &Arc<HandleProxy>,
        info_list: &HashMap<DeviceUniqueId, DiscoveredDeviceInfo>,
        reported_devices: &mut HashMap<u64, (DeviceUniqueId, DeviceInfo)>,
        request: &DiscoveryRequest,
    ) {
        reported_devices.retain(|&device_id, device_info| {
            let is_still_visible = info_list.iter().any(|(physical_id, _)| {
                device_id == Self::device_id(physical_id, &request.protocol)
            });

            if !is_still_visible {
                Self::report_unmatched_device_lost(proxy, device_id, device_info.1.clone());
            }
            is_still_visible
        });
    }

    /// Reports a device as lost to a specific handle.
    fn report_unmatched_device_lost(
        proxy: &Arc<HandleProxy>,
        device_id: u64,
        reported_device: DeviceInfo,
    ) {
        info!("[NEARBY_FLOW] DiscoveryManager: Device Lost: {reported_device:?} (ID: {device_id})");
        if proxy
            .event_sender
            .try_send(Lost {
                device: NearbyDevice { device_id, device_info: reported_device.clone() },
            })
            .is_err()
        {
            warn!(
                "Failed to send device Lost {device_id} {reported_device:?}: channel may be full or closed."
            );
        }
    }

    /// Checks if a discovered device should be reported as new or updated to a handle.
    fn check_discovery_update(
        proxy: &Arc<HandleProxy>,
        physical_device_id: DeviceUniqueId,
        device_info: DeviceInfo,
        request: &DiscoveryRequest,
        reported_devices: &mut HashMap<u64, (DeviceUniqueId, DeviceInfo)>,
    ) {
        let device_id = Self::device_id(&physical_device_id, &request.protocol);

        let old_reported_device =
            reported_devices.insert(device_id, (physical_device_id, device_info.clone()));
        match old_reported_device {
            None => {
                info!(
                    "[NEARBY_FLOW] DiscoveryManager: Device Discovered: {:?} via {:?}",
                    device_info, request.protocol
                );
                get_logger().log(AnalyticsEvent::OnDeviceDiscovered {
                    protocol: request.protocol.clone(),
                    device_id,
                    device_info: device_info.clone(),
                });
                // This is the first time we're reporting this device to this client.
                if proxy
                    .event_sender
                    .try_send(Discovered {
                        device: NearbyDevice { device_id, device_info: device_info.clone() },
                    })
                    .is_err()
                {
                    warn!(
                        "Failed to send device discovered {device_id} {device_info:?}: channel may be full or closed."

                    );
                }
            }
            Some((_, old_reported_device)) => {
                if old_reported_device != device_info {
                    // The device's information has changed since the last report.
                    if proxy
                        .event_sender
                        .try_send(Update {
                            device: NearbyDevice { device_id, device_info: device_info.clone() },
                        })
                        .is_err()
                    {
                        warn!(
                            "Failed to send device update {device_id} {device_info:?}: channel may be full or closed."
                        );
                    }
                }
            }
        }
    }

    /// Determines if a device should be reported based on protocol and proximity filters.
    fn should_report(
        info: &DiscoveredDeviceInfo,
        request: &DiscoveryRequest,
        ranging_data: Option<ProximityInfo>,
    ) -> Vec<DeviceInfo> {
        let device_info = Self::matched_device_info(
            info,
            &request.protocol,
            &request.visibility_scope,
            &request.required_capabilities,
        );
        if !device_info.is_empty() {
            // The device matches the protocol and visibility. Now, check the zone filter.
            if let Some(zone_request) = request.zone_request {
                if let Some(ranging_data) = ranging_data {
                    // Report if the device is closer than or equal to the requested proximity.
                    if ranging_data.proximity <= zone_request.proximity {
                        return device_info;
                    }
                }
                // If ranging data is not available yet, we don't report.
            } else {
                // No zone request, so protocol/visibility match is sufficient.
                return device_info;
            }
        }
        // Device does not match the criteria.
        vec![]
    }

    /// Retrieves ranging data for a specific device.
    fn ranging_data(
        physical_device_id: DeviceUniqueId,
        ranging_handles: &HashMap<DeviceUniqueId, Box<dyn RangingHandle>>,
    ) -> Option<ProximityInfo> {
        ranging_handles
            .get(&physical_device_id)
            .and_then(|handle| *handle.proximity().borrow_and_update())
    }

    /// Generates a unique ID for a device based on its physical ID and the discovery protocol.
    /// This ensures the same physical device discovered via different protocols appears as
    /// two distinct devices to the client.
    fn device_id(physical_device_id: &DeviceUniqueId, protocol: &DiscoveryProtocol) -> u64 {
        let mut hasher = DefaultHasher::new();
        physical_device_id.hash(&mut hasher);
        protocol.hash(&mut hasher);
        hasher.finish()
    }

    /// Finds a handle proxy that matches a given discovery protocol.
    fn find_proxy_by_protocol(
        proxies: &HashMap<u64, Arc<HandleProxy>>,
        protocol: &DiscoveryProtocol,
    ) -> Option<Arc<HandleProxy>> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        proxies
            .values()
            .find(|proxy| {
                proxy.request.read().expect("Poisoned request lock").protocol == *protocol
            })
            .cloned()
    }

    /// Aggregates ranging accuracy requirements from all active handles for each discovered device.
    fn ranging_accuracy_requirements(
        handle_proxies: &HashMap<u64, Arc<HandleProxy>>,
        info_list: &HashMap<DeviceUniqueId, DiscoveredDeviceInfo>,
    ) -> HashMap<DeviceUniqueId, RangingAccuracyRequirement> {
        info_list
            .iter()
            .filter_map(|(physical_device_id, device_info)| {
                // For each device, find the *highest* accuracy required by any matching client.
                Self::accuracy_request(handle_proxies, device_info)
                    .iter()
                    .max()
                    .map(|accuracy| (physical_device_id.clone(), *accuracy))
            })
            .collect()
    }

    /// Determines the required ranging accuracy for a device based on all matching discovery requests.
    fn accuracy_request(
        handle_proxies: &HashMap<u64, Arc<HandleProxy>>,
        device_info: &DiscoveredDeviceInfo,
    ) -> HashSet<RangingAccuracyRequirement> {
        handle_proxies
            .values()
            .filter_map(|proxy| {
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                let request = proxy.request.read().expect("Poisoned request lock");
                // Check if the device matches the client\'s protocol and visibility.
                if !Self::matched_device_info(
                    device_info,
                    &request.protocol,
                    &request.visibility_scope,
                    &request.required_capabilities,
                )
                .is_empty()
                {
                    // If it matches and has a zone request, return the required accuracy.
                    if let Some(zone_request) = request.zone_request() {
                        return Some(zone_request.ranging_accuracy_requirement);
                    }
                }
                None
            })
            .collect()
    }

    /// Checks if the visibility scope of a request matches a discovered device's scope.
    fn visibility_match(
        request_visibility_scope: &VisibilityScope,
        discovered_visibility_scope: &VisibilityScope,
    ) -> bool {
        // The client must have at least the same visibility level as the device.
        if request_visibility_scope.level() < discovered_visibility_scope.level() {
            return false;
        }
        let requested_provider = request_visibility_scope.provider();
        if requested_provider.is_none() {
            // If the client requests no specific provider, it matches any provider.
            return true;
        }
        // Otherwise, the provider must match exactly.
        requested_provider == discovered_visibility_scope.provider()
    }

    /// Finds matching `DeviceInfo` from a `DiscoveredDeviceInfo` based on protocol and visibility.
    fn matched_device_info(
        discovered_device_info: &DiscoveredDeviceInfo,
        protocol: &DiscoveryProtocol,
        visibility_scope: &VisibilityScope,
        required_capabilities: &HashSet<DeviceCapability>,
    ) -> Vec<DeviceInfo> {
        let mut device_info_list = Vec::new();
        match protocol {
            DiscoveryProtocol::Presence { service_id } => {
                if let Some(properties) = &discovered_device_info.device_properties {
                    // Find a visibility scope in the advertisement that matches the request.
                    let matched_visibility = properties
                        .identity_handle_map
                        .keys()
                        .find(|&discovered_visibility| {
                            Self::visibility_match(visibility_scope, discovered_visibility)
                        })
                        .cloned();
                    if let Some(visibility_scope) = matched_visibility {
                        // If visibility matches, check if the requested service id is present.
                        if let Some((data_elements, capabilities)) =
                            properties.service_id_de_capability_mapping.get(service_id)
                        {
                            if Self::is_capabilities_match(required_capabilities, capabilities) {
                                let device_info = DeviceInfo::Presence {
                                    name: properties.device_name.clone(),
                                    is_name_truncated: properties.is_device_name_truncated,
                                    image_url: properties.device_image_url.clone(),
                                    device_type: properties.form_factor,
                                    data_elements: data_elements.iter().cloned().collect(),
                                    visibility_scope,
                                };
                                device_info_list.push(device_info);
                            }
                        }
                    }
                }
            }
        }
        device_info_list
    }

    fn is_capabilities_match(
        required_capabilities: &HashSet<DeviceCapability>,
        capabilities: &Option<HashSet<DeviceCapability>>,
    ) -> bool {
        if required_capabilities.is_empty() {
            return true;
        }
        match capabilities {
            // Requirements exist, but the device offers none. No match.
            None => true,
            // Check for at least one common capability.
            Some(device_capabilities) => !required_capabilities.is_disjoint(device_capabilities),
        }
    }

    /// Calculates the effective set of discovery requests after a change (new, update, close).
    /// This is the core logic for multiplexing client requests.
    fn calculate_effective_requests(
        current_proxies: &HashMap<u64, Arc<HandleProxy>>,
        new_or_updated_request: Option<(u64, &DiscoveryRequest)>,
        closed_handle_id: Option<u64>,
    ) -> Vec<DiscoveryRequest> {
        let mut requests: Vec<DiscoveryRequest> = Vec::new();

        // Collect all current and new/updated requests into a single list.
        for (&handle_id, proxy) in current_proxies.iter() {
            if closed_handle_id.is_some_and(|id| id == handle_id) {
                continue; // This handle is being closed, so we exclude its request.
            }

            let request = if new_or_updated_request.is_some_and(|(id, _)| id == handle_id) {
                // This is an update to an existing request.
                // SAFETY: We just checked the request is some.
                #[allow(clippy::unwrap_used)]
                new_or_updated_request.unwrap().1.clone()
            } else {
                // This is an existing, unchanged request.
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                proxy.request.read().expect("Acquire read lock").clone()
            };

            requests.push(request);
        }

        // Add the request if it's for a brand-new handle (not an update).
        if let Some((new_id, new_req)) = new_or_updated_request {
            if !current_proxies.contains_key(&new_id) {
                requests.push(new_req.clone());
            }
        }
        requests
    }
}
