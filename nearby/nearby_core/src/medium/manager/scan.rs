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

use crate::medium::adhoc_network::AdhocNetworkManager;
use crate::medium::manager::{
    BLE_RESULT_LOST_TIMEOUT_MILLIS, SCAN_EVENT_BUFFER_SIZE, TXT_KEY_BROADCAST_PACKET, TXT_KEY_PORT,
    UP_BLE_SERVICE_DATA_UUID, UP_MDNS_SERVICE_TYPE,
};
use crate::medium::{
    ContentTypeHint, MediumError, MediumScanPriority, Rssi, ScanEvent, ScanId, ScanMedium,
    ScanResult, ScannedConnectionInfo, WIFI_AWARE_SERVICE_NAME,
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ble::api::identifier::Identifier;
use ble::api::uuids::{BleUuidType, TypedBleUuid};
use ble::api::{BleApi, BleResult, ScanFilter, ScanHandle, ScanPriority, ScanRequest};
use log::{error, info, warn};
use mdns::api::{
    MdnsApi, MdnsDiscoveryEvent, MdnsDiscoveryHandle, MdnsDiscoveryRequest, MdnsResult,
    MdnsServiceInfoKey,
};
use std::cmp::max;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio::time::{sleep_until, Instant};
use tokio_util::sync::CancellationToken;

/// Manages scanning for all supported mediums.
pub(super) struct ScanState {
    /// Manages BLE scanning.
    ble_scan: AsyncMutex<BleScan>,
    /// Manages mDNS discovery. This is optional because the mDNS API may not be available on all
    /// platforms.
    mdns_discovery: Option<AsyncMutex<MdnsDiscovery>>,
    /// Manages Wi-Fi Aware subscribing.
    wifi_aware_scan: Option<AsyncMutex<WifiAwareScan>>,
    /// Supported discovery mediums.
    supported_mediums: Vec<ScanMedium>,
    /// A receiver for scan events from all scan mediums.
    scan_event_receiver: AsyncMutex<mpsc::Receiver<ScanEvent>>,
}

impl ScanState {
    pub(super) fn new(
        ble_api: Arc<dyn BleApi>,
        mdns_api: Option<Arc<dyn MdnsApi>>,
        adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
        is_wifi_aware_supported: bool,
    ) -> Self {
        let (scan_event_sender, scan_event_receiver) = mpsc::channel(SCAN_EVENT_BUFFER_SIZE);
        let mut supported_mediums = vec![ScanMedium::Ble];
        if mdns_api.is_some() {
            supported_mediums.push(ScanMedium::Mdns);
        }
        let wifi_aware_scan = if is_wifi_aware_supported {
            supported_mediums.push(ScanMedium::WifiAware);
            Some(AsyncMutex::new(WifiAwareScan::new(
                adhoc_network_manager,
                scan_event_sender.clone(),
            )))
        } else {
            None
        };
        Self {
            ble_scan: AsyncMutex::new(BleScan::new(ble_api.clone(), scan_event_sender.clone())),
            mdns_discovery: mdns_api
                .map(|api| AsyncMutex::new(MdnsDiscovery::new(api, scan_event_sender.clone()))),
            wifi_aware_scan,
            supported_mediums,
            scan_event_receiver: AsyncMutex::new(scan_event_receiver),
        }
    }

    pub(super) async fn scan_event(&self) -> Option<ScanEvent> {
        self.scan_event_receiver.lock().await.recv().await
    }

    pub(super) async fn update_scan(
        &self,
        priority: MediumScanPriority,
        mediums: HashSet<ScanMedium>,
        fixed_identity_hashes: Option<Vec<identity_codec::api::FixedIdentityHash>>,
    ) -> Result<(), MediumError> {
        let mut ble_success = true;
        if mediums.contains(&ScanMedium::Ble) {
            if self.ble_scan.lock().await.enable(priority, fixed_identity_hashes).await.is_err() {
                ble_success = false;
            }
        } else {
            self.ble_scan.lock().await.disable().await;
        }
        if let Some(mdns_discovery) = &self.mdns_discovery {
            if mediums.contains(&ScanMedium::Mdns) {
                if mdns_discovery.lock().await.enable().await.is_err() {
                    warn!("Failed to enable mDNS discovery");
                }
            } else {
                mdns_discovery.lock().await.disable().await;
            }
        } else if mediums.contains(&ScanMedium::Mdns) {
            warn!("mDNS discovery requested but mDNS API is not available.");
        }

        if let Some(wifi_aware_scan) = &self.wifi_aware_scan {
            if mediums.contains(&ScanMedium::WifiAware) {
                if wifi_aware_scan.lock().await.enable().await.is_err() {
                    warn!("Failed to enable Wi-Fi Aware subscription");
                }
            } else {
                wifi_aware_scan.lock().await.disable().await;
            }
        } else if mediums.contains(&ScanMedium::WifiAware) {
            warn!("Wi-Fi Aware subscription requested but Wi-Fi Aware API is not available.");
        }

        if ble_success {
            Ok(())
        } else {
            Err(MediumError::ScanStart)
        }
    }

    /// All discovery mediums supported by the device.
    pub(super) fn supported_discovery_mediums(&self) -> &[ScanMedium] {
        &self.supported_mediums
    }
}

/// Manages BLE scanning.
///
/// This struct is responsible for starting, stopping, and managing BLE scans. It keeps track of
/// active scan handles, discovered devices, and sends scan events to the `MediumManager`.
pub(super) struct BleScan {
    /// The BLE API interface.
    ble_api: Arc<dyn BleApi>,
    /// A list of active scanning handles.
    scan_handles: Vec<Box<dyn ScanHandle>>,
    /// The current scan priority.
    priority: MediumScanPriority,
    /// A map of active BLE scan results, keyed by `ScanId`.
    /// The `Instant` is the time the result was last seen.
    active_ble_results: Arc<Mutex<HashMap<ScanId, (BleResult, Instant)>>>,
    /// A sender for sending scan events to the `MediumManager`.
    scan_event_sender: mpsc::Sender<ScanEvent>,
    /// A list of handles to the tasks that monitor scan events.
    scan_event_tasks: Vec<JoinHandle<()>>,
    /// A handle to the task that monitors for lost devices.
    lost_timeout_task: Option<JoinHandle<()>>,
}

impl BleScan {
    /// Creates a new `BleScan` instance.
    pub(super) fn new(
        ble_api: Arc<dyn BleApi>,
        scan_event_sender: mpsc::Sender<ScanEvent>,
    ) -> Self {
        Self {
            ble_api,
            scan_handles: vec![],
            priority: Default::default(),
            active_ble_results: Arc::new(Mutex::new(Default::default())),
            scan_event_sender,
            scan_event_tasks: vec![],
            lost_timeout_task: None,
        }
    }

    /// Enables BLE scanning with the given priority and optional fixed identity hashes.
    pub(super) async fn enable(
        &mut self,
        priority: MediumScanPriority,
        fixed_identity_hashes: Option<Vec<identity_codec::api::FixedIdentityHash>>,
    ) -> Result<(), MediumError> {
        let scan_priority = match priority {
            MediumScanPriority::Passive => ScanPriority::LowPower,
            MediumScanPriority::Active => ScanPriority::LowLatency,
        };

        let has_hashes = fixed_identity_hashes.as_ref().is_some_and(|hashes| !hashes.is_empty());
        if priority != self.priority || self.scan_handles.is_empty() || has_hashes {
            self.stop_scan_and_abort_tasks().await;
            let (service_data, service_data_mask) = if let Some(hashes) = fixed_identity_hashes {
                if hashes.is_empty() {
                    (None, None)
                } else {
                    let mut data_list = Vec::new();
                    let hash_len = hashes.first().map(|h| h.0.len()).unwrap_or(0);
                    for hash in hashes.iter() {
                        let mut data = vec![up_adv::header::V0_WAKEUP_FIH_PREFIX];
                        data.extend_from_slice(&hash.0);
                        data_list.push(data);
                    }
                    let mask = vec![0xFF; 1 + hash_len];
                    (Some(data_list), Some(mask))
                }
            } else {
                (None, None)
            };

            for uuid in [UP_BLE_SERVICE_DATA_UUID] {
                let Ok(mut handle) = self
                    .ble_api
                    .start_scan(ScanRequest {
                        scan_filter: ScanFilter {
                            uuid: TypedBleUuid { uuid, uuid_type: BleUuidType::ServiceDataUuid },
                            allow_extended_adv: true,
                            service_data: service_data.clone(),
                            service_data_mask: service_data_mask.clone(),
                        },
                        scan_priority,
                    })
                    .await
                else {
                    warn!("Failed to start scan: {uuid}");
                    continue;
                };
                #[allow(clippy::expect_used)]
                let scan_result_receiver = handle.events().expect("First subscription");
                self.scan_event_tasks.push(Self::monitor_scan_events(
                    scan_result_receiver,
                    self.scan_event_sender.clone(),
                    self.active_ble_results.clone(),
                ));
                self.scan_handles.push(handle);
            }
            self.priority = priority;
        }

        if self.lost_timeout_task.is_none() {
            self.lost_timeout_task = Some(Self::start_lost_monitoring(
                self.active_ble_results.clone(),
                self.scan_event_sender.clone(),
            ));
        }

        if self.scan_handles.is_empty() {
            Err(MediumError::ScanStart)
        } else {
            Ok(())
        }
    }

    /// Disables BLE scanning.
    ///
    /// This function stops all active scans, sends `Lost` events for all currently tracked
    /// devices, and aborts all monitoring tasks.
    pub(super) async fn disable(&mut self) {
        let mut scan_ids = vec![];
        {
            #[allow(clippy::expect_used)]
            let mut active_ble_results =
                self.active_ble_results.lock().expect("Ble Result Mutex poisoned");

            for (scan_id, _) in active_ble_results.drain() {
                scan_ids.push(scan_id);
            }
        }
        for scan_id in scan_ids {
            if self.scan_event_sender.send(ScanEvent::Lost { id: scan_id }).await.is_err() {
                warn!("Failed to send Lost event");
            }
        }
        self.stop_scan_and_abort_tasks().await;
        if let Some(task) = self.lost_timeout_task.take() {
            task.abort();
        }
    }

    /// Stops all active scans and aborts the associated monitoring tasks.
    async fn stop_scan_and_abort_tasks(&mut self) {
        for handle in self.scan_handles.drain(..) {
            if handle.stop_scanning().await.is_err() {
                warn!("Failed to stop scanning.");
            }
        }
        for task in self.scan_event_tasks.drain(..) {
            task.abort();
        }
    }

    /// Monitors for scan events from the BLE API and forwards them to the `MediumManager`.
    fn monitor_scan_events(
        mut result_receiver: UnboundedReceiver<BleResult>,
        scan_event_sender: mpsc::Sender<ScanEvent>,
        active_ble_results: Arc<Mutex<HashMap<ScanId, (BleResult, Instant)>>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(result) = result_receiver.recv().await {
                let scan_id = Self::scan_id(&result.identifier);
                let Some(scan_event) = Self::scan_event(scan_id, &result) else { continue };
                let rssi = result.rssi;
                let changed = {
                    #[allow(clippy::expect_used)]
                    let mut active_ble_results =
                        active_ble_results.lock().expect("Ble Result Mutex poisoned");
                    let old_result = active_ble_results.remove(&scan_id);
                    let changed = match old_result {
                        Some((old_result, _)) => old_result.data != result.data,
                        None => true,
                    };
                    if changed {
                        info!("BLE Medium reports new scan_event: {scan_event:?} with {scan_id:?} from BLE address {:?} ", result.identifier);
                    }
                    let _ = active_ble_results.insert(scan_id, (result, Instant::now()));
                    changed
                };
                if changed && scan_event_sender.send(scan_event).await.is_err() {
                    warn!("Failed to send event to event channel.");
                    break;
                }
                if let Some(rssi) = rssi {
                    if scan_event_sender
                        .send(ScanEvent::Rssi { id: scan_id, rssi: Rssi::Ble(rssi) })
                        .await
                        .is_err()
                    {
                        warn!("Failed to send RSSI to event channel.");
                        break;
                    }
                }
            }
        })
    }

    /// Starts a task that monitors for lost devices.
    ///
    /// This task periodically checks the `active_ble_results` map and sends a `Lost` event
    /// for any device that has not been seen for `BLE_RESULT_LOST_TIMEOUT_MILLIS`.
    fn start_lost_monitoring(
        active_ble_results: Arc<Mutex<HashMap<ScanId, (BleResult, Instant)>>>,
        scan_event_sender: mpsc::Sender<ScanEvent>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let mut lost_scan_ids = vec![];
                let deadline = {
                    let now = Instant::now();
                    #[allow(clippy::expect_used)]
                    let mut active_ble_results =
                        active_ble_results.lock().expect("Ble Result Mutex poisoned");
                    for (scan_id, (_, instant)) in active_ble_results.iter() {
                        if *instant + Duration::from_millis(BLE_RESULT_LOST_TIMEOUT_MILLIS) < now {
                            lost_scan_ids.push(*scan_id);
                        }
                    }
                    for scan_id in lost_scan_ids.iter() {
                        let _ = active_ble_results.remove(scan_id);
                    }
                    let earliest_instant =
                        active_ble_results.values().map(|(_, instant)| *instant).min();
                    match earliest_instant {
                        None => now + Duration::from_millis(BLE_RESULT_LOST_TIMEOUT_MILLIS),
                        Some(earliest_instant) => max(
                            earliest_instant
                                + Duration::from_millis(BLE_RESULT_LOST_TIMEOUT_MILLIS),
                            now + Duration::from_millis(2000),
                        ),
                    }
                };
                for scan_id in lost_scan_ids {
                    if scan_event_sender.send(ScanEvent::Lost { id: scan_id }).await.is_err() {
                        warn!("Failed to send Lost event to event channel.");
                        break;
                    }
                }
                sleep_until(deadline).await;
            }
        })
    }

    /// Calculates a `ScanId` from a BLE identifier.
    fn scan_id(identifier: &Identifier) -> ScanId {
        let mut s = DefaultHasher::new();
        (*identifier).hash(&mut s);
        ScanId(s.finish())
    }

    /// Creates a `ScanEvent` from a `BleResult`.
    fn scan_event(scan_id: ScanId, ble_result: &BleResult) -> Option<ScanEvent> {
        let (uuid, data) = ble_result.data.iter().next()?;
        let content_type_hint = if *uuid == UP_BLE_SERVICE_DATA_UUID {
            ContentTypeHint::Up
        } else {
            return None;
        };
        Some(ScanEvent::Discovered {
            id: scan_id,
            result: ScanResult {
                advertising_content: Arc::new(data.clone()),
                content_type_hint,
                scanned_connection_info: Some(ScannedConnectionInfo::Ble {
                    identifier: ble_result.identifier,
                }),
                medium: ScanMedium::Ble,
                discovery_time: std::time::Instant::now(),
            },
        })
    }
}

type DiscoveredServices = Arc<AsyncMutex<HashMap<MdnsServiceInfoKey, ScanId>>>;

type ActiveDiscoveries = Arc<
    AsyncMutex<
        HashMap<&'static str, (Box<dyn MdnsDiscoveryHandle>, JoinHandle<()>, DiscoveredServices)>,
    >,
>;

/// Manages mDNS discovery.
///
/// This struct is responsible for starting, stopping, and managing mDNS discoveries. It keeps track
/// of active discovery handles, discovered services, and sends scan events to the `MediumManager`.
pub(super) struct MdnsDiscovery {
    /// The mDNS API interface.
    mdns: Arc<dyn MdnsApi>,
    /// A sender for sending scan events to the `MediumManager`.
    scan_event_sender: mpsc::Sender<ScanEvent>,
    /// A map of active mDNS discoveries, keyed by service type.
    active_discoveries: ActiveDiscoveries,
}

impl MdnsDiscovery {
    /// Creates a new `MdnsDiscovery` instance.
    pub(super) fn new(mdns: Arc<dyn MdnsApi>, scan_event_sender: mpsc::Sender<ScanEvent>) -> Self {
        Self {
            mdns,
            scan_event_sender,
            active_discoveries: Arc::new(AsyncMutex::new(HashMap::new())),
        }
    }

    /// Enables mDNS discovery.
    ///
    /// This function starts mDNS discovery for UP service types.
    async fn enable(&mut self) -> Result<(), MediumError> {
        let mut guard = self.active_discoveries.lock().await;
        let service_types = [UP_MDNS_SERVICE_TYPE];
        // Start new discoveries
        for service_type in service_types {
            if !guard.contains_key(service_type) {
                let discovery_request = MdnsDiscoveryRequest {
                    service_type: service_type.to_string(),
                    addresses: None,
                };

                match self.mdns.start_discovery(discovery_request).await {
                    Ok(mut handle) => match handle.events() {
                        Ok(event_receiver) => {
                            let sender = self.scan_event_sender.clone();
                            let discovered_services = Arc::new(AsyncMutex::new(HashMap::new()));
                            let discovered_services_clone = discovered_services.clone();
                            let task = tokio::spawn(async move {
                                Self::monitor_discovery_events(
                                    service_type.to_string(),
                                    event_receiver,
                                    sender,
                                    discovered_services_clone,
                                )
                                .await;
                            });
                            let _ = guard.insert(service_type, (handle, task, discovered_services));
                        }
                        Err(e) => {
                            error!(
                                "Failed to get mDNS discovery events receiver for {service_type}: {e:?}"
                            );
                        }
                    },
                    Err(e) => {
                        error!("Failed to start mDNS discovery for {service_type}: {e:?}");
                    }
                }
            }
        }
        if !guard.is_empty() {
            Ok(())
        } else {
            Err(MediumError::MdnsDiscoveryFailed)
        }
    }

    /// Disables mDNS discovery.
    ///
    /// This function stops all active mDNS discoveries and aborts all monitoring tasks.
    pub(super) async fn disable(&mut self) {
        let mut guard = self.active_discoveries.lock().await;
        for (service_type, (handle, task, discovered_services)) in guard.drain() {
            if let Err(e) = handle.stop_discovery().await {
                log::error!("Failed to stop mDNS discovery for {service_type}: {e:?}");
            }
            task.abort();
            let _ = task.await;

            let scan_ids: Vec<ScanId> = {
                let mut services_guard = discovered_services.lock().await;
                services_guard.drain().map(|(_, id)| id).collect()
            };
            for scan_id in scan_ids {
                if self.scan_event_sender.send(ScanEvent::Lost { id: scan_id }).await.is_err() {
                    log::error!("Failed to send Mdns Lost event during cleanup in disable");
                }
            }
        }
    }

    /// Monitors for mDNS discovery events and forwards them to the `MediumManager`.
    async fn monitor_discovery_events(
        service_type: String,
        mut event_receiver: UnboundedReceiver<MdnsDiscoveryEvent>,
        sender: mpsc::Sender<ScanEvent>,
        discovered_services: DiscoveredServices,
    ) {
        while let Some(event) = event_receiver.recv().await {
            info!("mDNS Discovery for {service_type}: received event: {event:?}");
            match event {
                MdnsDiscoveryEvent::Discovered { key, result } => {
                    let scan_id = {
                        let mut guard = discovered_services.lock().await;
                        *guard.entry(key.clone()).or_insert_with(|| Self::generate_scan_id(&key))
                    };
                    if let Some(scan_result) = Self::parse_service_info(&key.service_type, &result)
                    {
                        if sender
                            .send(ScanEvent::Discovered { id: scan_id, result: scan_result })
                            .await
                            .is_err()
                        {
                            error!("Failed to send Mdns Discovered event");
                            break;
                        }
                    }
                }
                MdnsDiscoveryEvent::Lost { key } => {
                    let scan_id_opt = {
                        let mut guard = discovered_services.lock().await;
                        guard.remove(&key)
                    };
                    if let Some(scan_id) = scan_id_opt {
                        if sender.send(ScanEvent::Lost { id: scan_id }).await.is_err() {
                            error!("Failed to send Mdns Lost event");
                            break;
                        }
                    }
                }
            }
        }

        info!("mDNS monitoring loop stopped");
    }

    /// Generates a `ScanId` from an `MdnsServiceInfoKey`.
    fn generate_scan_id(key: &MdnsServiceInfoKey) -> ScanId {
        let mut s = DefaultHasher::new();
        key.hash(&mut s);
        ScanId(s.finish())
    }

    /// Parses the service info from an `MdnsResult` and returns a `ScanResult`.
    fn parse_service_info(service_type: &str, result: &MdnsResult) -> Option<ScanResult> {
        let advertising_content = Arc::new(
            result
                .attributes
                .get(TXT_KEY_BROADCAST_PACKET)
                .and_then(|b64| URL_SAFE_NO_PAD.decode(b64).ok())?,
        );
        let ip_addr = result.host_address.iter().find_map(|s| s.parse::<IpAddr>().ok())?;

        let port_str =
            result.attributes.get(TXT_KEY_PORT).and_then(|v| String::from_utf8(v.clone()).ok())?;
        let port: u16 = port_str.parse().ok()?;

        let (scanned_connection_info, content_type_hint) = match service_type {
            UP_MDNS_SERVICE_TYPE => {
                (ScannedConnectionInfo::MdnsUdp { ip_addr, port }, ContentTypeHint::Up)
            }
            _ => unreachable!("Unsupported MDNS service type"),
        };
        Some(ScanResult {
            advertising_content,
            content_type_hint,
            scanned_connection_info: Some(scanned_connection_info),
            medium: ScanMedium::Mdns,
            discovery_time: std::time::Instant::now(),
        })
    }
}

impl Drop for MdnsDiscovery {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.active_discoveries.try_lock() {
            for (_, (_, task, _)) in guard.drain() {
                task.abort();
            }
        }
    }
}

pub(super) struct WifiAwareScan {
    adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
    scan_event_sender: mpsc::Sender<ScanEvent>,
    active_subscription: Option<WifiAwareActiveSubscription>,
}

struct WifiAwareActiveSubscription {
    cancellation_token: CancellationToken,
    _task_handle: JoinHandle<()>,
}

impl WifiAwareScan {
    fn new(
        adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
        scan_event_sender: mpsc::Sender<ScanEvent>,
    ) -> Self {
        Self { adhoc_network_manager, scan_event_sender, active_subscription: None }
    }

    async fn enable(&mut self) -> Result<(), MediumError> {
        let lock = self.adhoc_network_manager.adhoc_wifi_lock();
        let _lock_guard = lock.lock().await;
        if self.active_subscription.is_some() {
            return Ok(());
        }

        info!("Enabling Wi-Fi Aware subscription");
        let cancellation_token = CancellationToken::new();

        let subscribe_config = wifi_aware::WifiAwareSubscribeConfig {
            service_name: WIFI_AWARE_SERVICE_NAME.to_string(),
            service_info: None,
        };
        let mut subscribe_handle = self
            .adhoc_network_manager
            .start_wifi_aware_subscribing(subscribe_config, cancellation_token.clone())
            .await?;

        let mut peer_receiver = subscribe_handle.discovered_peers().map_err(|e| {
            MediumError::InternalError(format!("Failed to get discovered peers: {e:?}"))
        })?;
        let scan_event_sender = self.scan_event_sender.clone();
        let cancellation_token_clone = cancellation_token.clone();

        let task_handle = tokio::spawn(async move {
            let mut scan_id_counter = 0;
            loop {
                tokio::select! {
                    _ = cancellation_token_clone.cancelled() => {
                        break;
                    }
                    peer_opt = peer_receiver.recv() => {
                        if let Some(peer) = peer_opt {
                            scan_id_counter += 1;
                            let scan_id = ScanId(scan_id_counter);
                            let scanned_connection_info = ScannedConnectionInfo::WifiAware {
                                peer_handle: peer.clone(),
                                port: peer.port,
                            };
                            let decoded_ssi = match crate::medium::utils::decode_wifi_aware_ssi(&peer.service_info) {
                                Ok(data) => data,
                                Err(e) => {
                                    warn!("Failed to decode Wifi Aware SSI: {e}");
                                    continue;
                                }
                            };
                            let scan_result = ScanResult {
                                advertising_content: Arc::new(decoded_ssi),
                                content_type_hint: ContentTypeHint::Up,
                                scanned_connection_info: Some(scanned_connection_info),
                                medium: ScanMedium::WifiAware,
                                discovery_time: std::time::Instant::now(),
                            };
                            if scan_event_sender
                                .send(ScanEvent::Discovered {
                                    id: scan_id,
                                    result: scan_result,
                                })
                                .await
                                .is_err()
                            {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                }
            }
            if let Err(e) = subscribe_handle.stop_subscribing().await {
                warn!("Error stopping Wi-Fi Aware subscription: {e:?}");
            }
        });

        self.active_subscription =
            Some(WifiAwareActiveSubscription { cancellation_token, _task_handle: task_handle });

        Ok(())
    }

    async fn disable(&mut self) {
        let lock = self.adhoc_network_manager.adhoc_wifi_lock();
        let _lock_guard = lock.lock().await;
        if let Some(subscription) = self.active_subscription.take() {
            info!("Disabling Wi-Fi Aware subscription");
            subscription.cancellation_token.cancel();
            let _ = subscription._task_handle.await;
        }
    }
}

impl Drop for WifiAwareScan {
    fn drop(&mut self) {
        if let Some(subscription) = self.active_subscription.take() {
            subscription.cancellation_token.cancel();
        }
    }
}
