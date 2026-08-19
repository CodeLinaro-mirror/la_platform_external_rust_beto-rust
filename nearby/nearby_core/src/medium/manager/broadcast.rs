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
    TXT_KEY_BROADCAST_PACKET, TXT_KEY_PORT, UP_BLE_SERVICE_DATA_UUID, UP_MDNS_SERVICE_TYPE,
};
use crate::medium::{
    BroadcastMedium, BroadcastMediumRequest, BroadcastPriority, ConnectionServerInfo,
    ContentTypeHint, MediumError, WIFI_AWARE_SERVICE_NAME,
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ble::api::{AdvertiseHandle, AdvertisePriority, AdvertiseRequest, BleApi, EncodingType};
use log::{error, warn};
use mdns::api::{MdnsApi, MdnsRegistrationHandle, MdnsRegistrationRequest, MdnsServiceInfoKey};
use std::collections::HashMap;
use std::mem;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

/// Manages the state and operations for broadcasting across different mediums.
///
/// This struct centralizes the management of BLE and mDNS broadcasting, providing a unified
/// interface for starting, stopping, and updating advertisements. It abstracts the underlying
/// medium-specific details, allowing the `MediumManager` to handle broadcasts in a generic way.
pub(super) struct BroadcastState {
    /// Manages BLE (Bluetooth Low Energy) broadcasting.
    ///
    /// This field holds an `AsyncMutex` wrapping `BleBroadcast`, which is responsible for
    /// handling the specifics of BLE advertising, such as starting and stopping advertisements
    /// and managing advertising handles.
    ble_broadcast: AsyncMutex<BleBroadcast>,
    /// Manages mDNS (multicast DNS) broadcasting.
    ///
    /// This is an `Option` because mDNS may not always be available or enabled. When present,
    /// `MdnsBroadcast` handles the logic for mDNS advertising.
    mdns_broadcast: Option<AsyncMutex<MdnsBroadcast>>,
    /// Manages Wi-Fi Aware publishing (broadcasting).
    wifi_aware_broadcast: Option<AsyncMutex<WifiAwareBroadcast>>,
    supported_mediums: Vec<BroadcastMedium>,
}

impl BroadcastState {
    /// Creates a new `BroadcastState` instance.
    ///
    /// This constructor initializes the broadcasting managers for all supported mediums.
    /// It takes `Arc's to the BLE and mDNS APIs, allowing them to be shared safely across
    /// different parts of the system.
    ///
    /// # Arguments
    ///
    /// * `ble` - An `Arc` to the `BleApi` for BLE operations.
    /// * `mdns_api` - An `Option<Arc<dyn MdnsApi>>` for mDNS operations. If `None`, mDNS
    ///   broadcasting will be disabled.
    pub(super) fn new(
        ble: Arc<dyn BleApi>,
        mdns_api: Option<Arc<dyn MdnsApi>>,
        adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
        is_wifi_aware_supported: bool,
    ) -> Self {
        let mut supported_mediums = vec![BroadcastMedium::BleLegacy, BroadcastMedium::BleExtended];
        if mdns_api.is_some() {
            supported_mediums.push(BroadcastMedium::Mdns);
        }
        let wifi_aware_broadcast = if is_wifi_aware_supported {
            supported_mediums.push(BroadcastMedium::WifiAware);
            Some(AsyncMutex::new(WifiAwareBroadcast::new(adhoc_network_manager)))
        } else {
            None
        };

        Self {
            ble_broadcast: AsyncMutex::new(BleBroadcast::new(ble)),
            mdns_broadcast: mdns_api.map(|api| AsyncMutex::new(MdnsBroadcast::new(api))),
            wifi_aware_broadcast,
            supported_mediums,
        }
    }

    /// Updates the ongoing broadcasts across various mediums.
    ///
    /// This function serves as the primary entry point for managing broadcasts. It first validates
    /// that all requested broadcast mediums are supported and then delegates the update operation
    /// to the appropriate broadcast manager (e.g., `BleBroadcast`).
    ///
    /// # Arguments
    ///
    /// * `priority` - The `BroadcastPriority` for the requested broadcasts.
    /// * `requests` - A `Vec` of `BroadcastMediumRequest`s detailing the broadcasts to be updated.
    pub(super) async fn update_broadcast(
        &self,
        priority: BroadcastPriority,
        requests: Vec<BroadcastMediumRequest>,
    ) -> Result<(), MediumError> {
        // Ensure all requested mediums are supported before proceeding.
        let supported_broadcast_mediums = self.supported_broadcast_mediums();
        if requests.iter().any(|r| !supported_broadcast_mediums.contains(&r.medium)) {
            return Err(MediumError::UnsupportedBroadcastMedium);
        }

        let mut ble_requests =
            Self::get_broadcast_request_by_medium(&requests, BroadcastMedium::BleLegacy);
        ble_requests
            .extend(Self::get_broadcast_request_by_medium(&requests, BroadcastMedium::BleExtended));

        // Delegate the update operation to the BLE broadcast manager.
        self.ble_broadcast.lock().await.update(priority, ble_requests).await?;
        if let Some(mdns_broadcast) = self.mdns_broadcast.as_ref() {
            let mut mdns_broadcast = mdns_broadcast.lock().await;
            if let Err(e) = mdns_broadcast
                .update(Self::get_broadcast_request_by_medium(&requests, BroadcastMedium::Mdns))
                .await
            {
                warn!("Mdns broadcast update failed. {e}");
            }
        }
        if let Some(wifi_aware_broadcast) = self.wifi_aware_broadcast.as_ref() {
            let mut wifi_aware_broadcast = wifi_aware_broadcast.lock().await;
            if let Err(e) = wifi_aware_broadcast
                .update(Self::get_broadcast_request_by_medium(
                    &requests,
                    BroadcastMedium::WifiAware,
                ))
                .await
            {
                warn!("Wifi Aware broadcast update failed. {e:?}");
            }
        }
        Ok(())
    }

    /// Returns a slice of `BroadcastMedium` values that are currently supported for broadcasting.
    ///
    /// The list of supported mediums is determined at runtime based on the availability of the
    /// necessary APIs (e.g., mDNS). This allows the system to adapt to different environments
    /// and configurations.
    pub(super) fn supported_broadcast_mediums(&self) -> &[BroadcastMedium] {
        &self.supported_mediums
    }

    /// Filters a list of `BroadcastMediumRequest`s, returning only those that match the
    /// specified `BroadcastMedium`.
    fn get_broadcast_request_by_medium(
        requests: &[BroadcastMediumRequest],
        medium: BroadcastMedium,
    ) -> Vec<BroadcastMediumRequest> {
        requests.iter().filter(|r| r.medium == medium).cloned().collect()
    }
}

/// Manages BLE (Bluetooth Low Energy) broadcasting.
///
/// This struct is responsible for handling the specifics of BLE advertising. It maintains a list
/// of active advertising handles and manages their lifecycle based on incoming broadcast requests.
/// It is designed to be used within the `BroadcastState` struct, which coordinates broadcasting
/// across multiple mediums.
struct BleBroadcast {
    /// The BLE API interface, shared across different parts of the system.
    ble: Arc<dyn BleApi>,
    /// A list of active advertising handles and their corresponding broadcast requests.
    ///
    /// Each handle represents an ongoing BLE advertisement. Storing them allows for tracking
    /// and management (e.g., stopping advertisements when they are no longer needed).
    active_handles: Vec<(Box<dyn AdvertiseHandle>, BroadcastMediumRequest)>,
    /// The current broadcast priority, which determines the advertising parameters.
    active_priority: BroadcastPriority,
}

impl BleBroadcast {
    /// Creates a new `BleBroadcast` instance.
    pub(super) fn new(ble: Arc<dyn BleApi>) -> Self {
        Self { ble, active_handles: vec![], active_priority: BroadcastPriority::Low }
    }

    /// Updates the BLE advertising state based on the given priority and requests.
    ///
    /// This is the core logic for managing BLE broadcasts. It performs a diff between the
    /// current advertisements and the new requests, stopping any that are no longer needed
    /// and starting new ones. This approach optimizes performance by avoiding unnecessary
    /// restarts of advertisements that have not changed.
    ///
    /// # Arguments
    ///
    /// * `broadcast_priority` - The new `BroadcastPriority` for advertising.
    /// * `requests` - A `Vec` of `BroadcastMediumRequest`s for BLE.
    pub(super) async fn update(
        &mut self,
        broadcast_priority: BroadcastPriority,
        mut requests: Vec<BroadcastMediumRequest>,
    ) -> Result<(), MediumError> {
        let mut unchanged = vec![];
        // Iterate through active handles to identify which advertisements to stop or keep.
        for (handle, request) in self.active_handles.drain(..) {
            // If an active advertisement is still in the new requests and the priority is the
            // same, keep it running.
            if broadcast_priority == self.active_priority && requests.contains(&request) {
                requests.retain(|old_request| *old_request != request);
                unchanged.push((handle, request));
            } else if let Err(e) = handle.stop_advertising().await {
                // Otherwise, stop the advertisement.
                warn!("Failed to stop advertising: {e}");
            }
        }
        self.active_handles.extend(unchanged);
        self.active_priority = broadcast_priority;

        let mut success = false;
        let mut has_ble_request = false;
        // Start new advertisements for any remaining requests.
        for request in requests {
            let Some(advertise_request) =
                Self::calc_advertise_request(broadcast_priority, &request)
            else {
                continue;
            };
            has_ble_request = true;
            match self.ble.start_advertise(advertise_request).await {
                Ok(handle) => {
                    success = true;
                    self.active_handles.push((handle, request));
                }
                Err(e) => {
                    warn!("Failed to start advertise: {e:?}");
                }
            }
        }

        if has_ble_request && !success {
            Err(MediumError::BroadcastStart)
        } else {
            Ok(())
        }
    }

    /// Calculates the `AdvertiseRequest` based on the broadcast priority and medium request.
    ///
    /// This helper function translates the abstract `BroadcastMediumRequest` into a concrete
    /// `AdvertiseRequest` that can be understood by the `BleApi`.
    ///
    /// Returns `None` if the medium is not BLE.
    fn calc_advertise_request(
        broadcast_priority: BroadcastPriority,
        request: &BroadcastMediumRequest,
    ) -> Option<AdvertiseRequest> {
        if request.medium != BroadcastMedium::BleLegacy
            && request.medium != BroadcastMedium::BleExtended
        {
            return None;
        }

        // Map the broadcast priority to the corresponding advertise priority.
        let advertise_priority = match broadcast_priority {
            BroadcastPriority::High => AdvertisePriority::LowLatency,
            BroadcastPriority::Low => AdvertisePriority::LowPower,
        };

        // Determine the service UUID based on the content type hint.
        let service_uuid = match request.content_type_hint {
            ContentTypeHint::Up => UP_BLE_SERVICE_DATA_UUID,
            ContentTypeHint::Legacy => return None,
            ContentTypeHint::DctIos => {
                todo!()
            }
        };

        Some(AdvertiseRequest {
            priority: advertise_priority,
            is_extended_adv: request.medium == BroadcastMedium::BleExtended,
            data: HashMap::from([(service_uuid, request.content.clone())]),
            encoding_type: EncodingType::Base64,
            is_connectable: request.server_info.is_some(),
        })
    }
}

/// Manages mDNS (multicast DNS) broadcasting.
///
/// This struct handles the registration and lifecycle of mDNS services. It is designed to be
/// used within the `BroadcastState` to provide a consistent architecture for handling different
/// broadcast mediums.
pub(super) struct MdnsBroadcast {
    mdns: Arc<dyn MdnsApi>,
    active_registrations:
        HashMap<MdnsServiceInfoKey, (BroadcastMediumRequest, Box<dyn MdnsRegistrationHandle>)>,
}

impl MdnsBroadcast {
    /// Creates a new `MdnsBroadcast` instance.
    pub(super) fn new(mdns: Arc<dyn MdnsApi>) -> Self {
        Self { mdns, active_registrations: HashMap::new() }
    }

    /// Updates the mDNS registration state based on the given requests.
    ///
    /// This is the core logic for managing mDNS broadcasts. It performs a diff between the
    /// current registrations and the new requests, stopping any that are no longer needed
    /// and starting new ones. This approach optimizes performance by avoiding unnecessary
    /// restarts of registrations that have not changed.
    ///
    /// # Arguments
    ///
    /// * `requests` - A `Vec` of `BroadcastMediumRequest`s for mDNS.
    pub(super) async fn update(
        &mut self,
        mut requests: Vec<BroadcastMediumRequest>,
    ) -> Result<(), MediumError> {
        let mut active_registrations = mem::take(&mut self.active_registrations);
        for (key, (request, handle)) in active_registrations.drain() {
            // If an active registration is still in the new requests, keep it running.
            if requests.contains(&request) {
                // Remove the request from the list of new requests to start.
                requests.retain(|r| *r != request);
                // Put the active registration back.
                let _ = self.active_registrations.insert(key, (request, handle));
            } else {
                // Otherwise, stop the registration.
                if let Err(e) = handle.stop_registration().await {
                    warn!("Failed to stop mDNS registration: {e}");
                }
            }
        }

        // Start new registrations for any remaining requests.
        for req in requests {
            let (protocol_name, service_type, port) = match &req.server_info {
                Some(crate::medium::ConnectionServerInfo::Udp { server_port }) => (
                    "unified", // Assuming UDP is for Unified
                    UP_MDNS_SERVICE_TYPE,
                    *server_port,
                ),
                _ => {
                    error!(
                        "mDNS broadcast request is missing supported TCP/UDP server info: {req:?}"
                    );
                    return Err(MediumError::MdnsRegistrationFailed);
                }
            };

            // TODO: Get a unique device identifier for the service name
            let service_name = format!("{}-{}", protocol_name, uuid::Uuid::new_v4());
            let service_key =
                MdnsServiceInfoKey { service_name, service_type: service_type.to_string() };
            let attributes = HashMap::from([
                (TXT_KEY_BROADCAST_PACKET.to_string(), URL_SAFE_NO_PAD.encode(&req.content)),
                (TXT_KEY_PORT.to_string(), port.to_string()),
            ]);
            let reg_request = MdnsRegistrationRequest {
                service_name: service_key.service_name.clone(),
                service_type: service_key.service_type.clone(),
                port,
                attributes,
                addresses: None,
            };

            match self.mdns.start_registration(reg_request).await {
                Ok(reg_handle) => {
                    let _ =
                        self.active_registrations.insert(service_key.clone(), (req, reg_handle));
                }
                Err(e) => {
                    log::error!("Failed to start mDNS registration for {service_key:?}: {e:?}");
                }
            }
        }
        Ok(())
    }
}

struct WifiAwareBroadcast {
    adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
    active_publishes: Vec<(Box<dyn wifi_aware::WifiAwarePublishHandle>, BroadcastMediumRequest)>,
}

impl WifiAwareBroadcast {
    fn new(adhoc_network_manager: Arc<dyn AdhocNetworkManager>) -> Self {
        Self { adhoc_network_manager, active_publishes: vec![] }
    }

    async fn update(
        &mut self,
        mut requests: Vec<BroadcastMediumRequest>,
    ) -> Result<(), MediumError> {
        let lock = self.adhoc_network_manager.adhoc_wifi_lock();
        let _lock_guard = lock.lock().await;
        let mut unchanged = vec![];
        for (handle, request) in self.active_publishes.drain(..) {
            if requests.contains(&request) {
                requests.retain(|r| *r != request);
                unchanged.push((handle, request));
            } else if let Err(e) = handle.stop_publishing().await {
                error!("Failed to stop Wi-Fi Aware publishing: {e:?}");
            }
        }
        self.active_publishes.extend(unchanged);

        for request in requests {
            let udp_port = match &request.server_info {
                Some(ConnectionServerInfo::Udp { server_port }) => *server_port,
                _ => {
                    error!("WifiAwareBroadcast requires UDP server info");
                    return Err(MediumError::BroadcastStart);
                }
            };

            let encoded_ssi = crate::medium::utils::encode_wifi_aware_ssi(&request.content);
            let publish_config = wifi_aware::WifiAwarePublishConfig {
                service_name: WIFI_AWARE_SERVICE_NAME.to_string(),
                service_info: encoded_ssi,
                port: Some(udp_port),
                password: Some(crate::medium::WIFI_AWARE_PAIRING_PASSPHRASE.to_string()),
                pairing_config: Some(wifi_aware::WifiAwarePairingConfig {
                    is_pairing_enabled: true,
                    is_pairing_match_filter_supported: false,
                    peer_device_alias: None,
                }),
            };

            let cancellation_token = CancellationToken::new();
            match self
                .adhoc_network_manager
                .start_wifi_aware_publishing(publish_config, cancellation_token)
                .await
            {
                Ok(handle) => {
                    self.active_publishes.push((handle, request));
                }
                Err(e) => {
                    error!("Failed to start Wi-Fi Aware publishing: {e:?}");
                    return Err(MediumError::BroadcastStart);
                }
            }
        }
        Ok(())
    }
}
