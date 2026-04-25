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

use crate::broadcast::engine::broadcast_session_id_rotation::BroadcastSessionIdRotation;
use crate::broadcast::engine::instant_on_lost::InstantOnLostManager;
use crate::broadcast::engine::scheme_encoder::{EncodingScheme, SchemeEncoder};
use crate::broadcast::engine::server_config::ConnectionServerConfig;
use crate::broadcast::engine::EngineAction;
use crate::broadcast::{server_id, BroadcastEngineRequest, BroadcastError};

use crate::connection::CommunicationProtocol;
use crate::discovery::fast_init_adv::DiscoveryType;
use crate::medium::{
    BroadcastMedium, BroadcastMediumRequest, BroadcastPriority, ConnectionServerId,
    ConnectionServerInfo, ConnectionServerType, MediumManager,
};
use crate::system_state::ScreenState;

use crate::{DeviceCapability, ServiceId, ServiceIdExt};
use common::data_elements::CoreDataElement;
use identity_codec::{
    api::Codec,
    errors::EncodingWithVisibilityError,
    types::{ContentTypeHint, EncodingRequest},
};
use log::{info, warn};
use unified_protocol_common::VisibilityScope;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const SCREEN_OFF_BROADCAST_MEDIUMS: [BroadcastMedium; 1] = [BroadcastMedium::BleLegacy];
const BACKGROUND_BROADCAST_MEDIUMS: [BroadcastMedium; 3] =
    [BroadcastMedium::BleLegacy, BroadcastMedium::BleExtended, BroadcastMedium::Mdns];

/// `StateManager` is the core of the broadcast engine, responsible for managing all state and
/// making decisions about how and what to advertise.
///
/// It receives inputs from various sources:
/// - Client requests (`update_request`)
/// - System events (`screen_state_changed`, `local_identity_changed`)
/// - Discovery events (`fast_init_detected`, `fast_init_not_detected`)
/// - Medium events (`server_info_changed`)
///
/// Based on these inputs, it maintains a consistent internal state (`EngineState`) and computes
/// the appropriate actions to take, such as updating connection servers or changing the
/// advertisement content. The central logic is in the `refresh` method, which is called whenever
/// the state changes.
pub(super) struct StateManager {
    /// The current broadcast request from the client.
    request: BroadcastEngineRequest,
    /// The aggregated state of the engine, combining system and client inputs.
    state: EngineState,
    /// Manages the state for "Instant On-Lost" advertisements.
    instant_on_lost_manager: InstantOnLostManager,
    /// Manages the periodic rotation of the broadcast session ID for public advertisements.
    broadcast_session_id_rotation: BroadcastSessionIdRotation,
    /// A codec for handling identity-related operations, such as credential generation.
    identity_codec: Arc<dyn Codec>,

    medium_manager: Arc<dyn MediumManager>,
}

/// Represents the complete state of the broadcast engine at any given time.
#[derive(Debug, Eq, PartialEq)]
struct EngineState {
    screen_state: ScreenState,
    fast_init_detected_services: HashSet<ServiceId>,
    fast_init_adv_state: Option<FastInitAdvState>,
    /// Manages the configuration of connection servers.
    connection_server_config: ConnectionServerConfig,
    /// The set of `BroadcastMediumRequest`s that were last sent to the `MediumManager`.
    active_broadcast_requests: Vec<BroadcastMediumRequest>,
}

impl StateManager {
    pub(super) fn new(
        medium_manager: Arc<dyn MediumManager>,
        identity_codec: Arc<dyn Codec>,
    ) -> Self {
        Self {
            request: BroadcastEngineRequest::default(),
            state: EngineState {
                screen_state: Default::default(),
                fast_init_detected_services: Default::default(),
                fast_init_adv_state: None,
                connection_server_config: ConnectionServerConfig::new(
                    medium_manager.supported_connection_server_types().iter().copied().collect(),
                ),
                active_broadcast_requests: vec![],
            },
            instant_on_lost_manager: Default::default(),
            broadcast_session_id_rotation: BroadcastSessionIdRotation::new(),
            identity_codec,

            medium_manager,
        }
    }

    pub(super) fn update_request(
        &mut self,
        request: BroadcastEngineRequest,
    ) -> Result<Option<EngineAction>, BroadcastError> {
        self.request = request;
        // self.check_session_id(false); // Removed session id check

        self.refresh(true)
    }

    pub(super) fn fast_init_detected(
        &mut self,
        service_ids: HashSet<ServiceId>,
    ) -> Result<Option<EngineAction>, BroadcastError> {
        if self.state.fast_init_detected_services == service_ids {
            return Ok(None);
        }
        self.state.fast_init_detected_services = service_ids;
        self.refresh(true)
    }

    pub(super) fn fast_init_not_detected(
        &mut self,
    ) -> Result<Option<EngineAction>, BroadcastError> {
        if self.state.fast_init_detected_services.is_empty() {
            return Ok(None);
        }
        self.state.fast_init_detected_services.clear();
        self.refresh(true)
    }

    pub(super) fn enable_fast_init_adv(
        &mut self,
        service_ids: HashSet<ServiceId>,
        discovery_type: DiscoveryType,
        required_capabilities: HashSet<DeviceCapability>,
    ) -> Result<Option<EngineAction>, BroadcastError> {
        let fast_init_adv_state =
            Some(FastInitAdvState { service_ids, discovery_type, required_capabilities });
        if self.state.fast_init_adv_state == fast_init_adv_state {
            return Ok(None);
        }
        self.state.fast_init_adv_state = fast_init_adv_state;
        self.refresh(true)
    }

    pub(super) fn disable_fast_init_adv(&mut self) -> Result<Option<EngineAction>, BroadcastError> {
        if self.state.fast_init_adv_state.is_none() {
            return Ok(None);
        }
        self.state.fast_init_adv_state = None;
        self.refresh(true)
    }

    pub(super) fn local_identity_changed(
        &mut self,
    ) -> Result<Option<EngineAction>, BroadcastError> {
        self.refresh(false)
    }

    pub(super) fn screen_state_changed(
        &mut self,
        screen_state: ScreenState,
    ) -> Result<Option<EngineAction>, BroadcastError> {
        if self.state.screen_state == screen_state {
            return Ok(None);
        }
        self.state.screen_state = screen_state;
        self.refresh(true)
    }

    /// Stops an "instant on-lost" advertisement.
    ///
    /// This is called from a timer that was started when a broadcast configuration was lost.
    /// It triggers a `refresh` to stop broadcasting the on-lost advertisement.
    pub(super) fn stop_instant_on_lost_adv(
        &mut self,
        seq_num: u64,
    ) -> Result<Option<EngineAction>, BroadcastError> {
        if !self.instant_on_lost_manager.stop_instant_on_lost_adv(seq_num) {
            // The sequence number was not found, meaning the on-lost ad was already stopped
            // or superseded. No action needed.
            return Ok(None);
        }
        self.refresh(false)
    }

    pub(super) fn server_info_changed(
        &mut self,
        server_info: HashMap<ConnectionServerId, ConnectionServerInfo>,
    ) -> Result<Option<EngineAction>, BroadcastError> {
        if self.state.connection_server_config.update_server_info(server_info) {
            self.refresh(false)
        } else {
            Ok(None)
        }
    }

    /// Rotates the broadcast session ID and triggers a `refresh`` of the broadcast
    /// for re-advertising with the new session ID.
    /// This is called periodically to ensure the session ID is not predictable.
    pub(super) fn rotate_session_id(&mut self) -> Result<Option<EngineAction>, BroadcastError> {
        // Session ID rotation logic removed for now or needs update
        Ok(None)
    }

    /// The core logic function.
    ///
    /// This method is called whenever any input state changes. It re-evaluates the complete
    /// state of the engine and computes the next `EngineAction` to be performed, if any.
    /// All state transition logic should be centralized here to ensure consistency.
    ///
    /// # Arguments
    /// * `check_connection_server`: If `true`, the method will first check if the connection
    ///   server setup needs to be changed. This is an optimization to avoid re-checking
    ///   servers when the state change (e.g., `server_info_changed`) doesn't require it.
    fn refresh(
        &mut self,
        check_connection_server: bool,
    ) -> Result<Option<EngineAction>, BroadcastError> {
        let broadcast_state = self.calculate_broadcast_state();
        if check_connection_server {
            if let Some(server_config) = self
                .state
                .connection_server_config
                .calculate_server_action(broadcast_state, &self.request)
            {
                // The desired set of connection servers has changed. Request an update.
                // The engine will call `server_info_changed` back, triggering another refresh.
                return Ok(Some(EngineAction::UpdateConnectionServer { server_config }));
            }
        }
        let encoding_scheme = self.calculate_encoding_scheme(broadcast_state);
        info!("Broadcast state: {broadcast_state:?} encoding_scheme: {encoding_scheme:?}");
        let supported_mediums = self.medium_manager.supported_broadcast_mediums();
        let mediums: &[_] = match broadcast_state {
            BroadcastState::ScreenLockedOrOff => &SCREEN_OFF_BROADCAST_MEDIUMS,
            BroadcastState::Background => &BACKGROUND_BROADCAST_MEDIUMS,
            BroadcastState::Foreground => supported_mediums,
        };
        let mediums: Vec<_> = mediums
            .iter()
            .filter_map(|m| if supported_mediums.contains(m) { Some(*m) } else { None })
            .collect();

        info!("Broadcast state: {broadcast_state:?},  Broadcast over {mediums:?}",);

        // Determine the final set of advertisements, including any "instant on-lost" ads.
        let (instant_on_lost_seq_num, mut requests_by_medium) =
            self.instant_on_lost_manager.encoding_requests_with_instant_on_lost(
                &encoding_scheme,
                &HashSet::from_iter(mediums.iter().copied()),
            );

        if let Some(state) = &self.state.fast_init_adv_state {
            Self::insert_fast_init_encoding_requests(&mut requests_by_medium, state);
        }

        // For public advertisements, the payload can be static. To help scanners deduplicate,
        // we rotate a hint value in the advertisement periodically.
        if self.broadcast_session_id_rotation.should_rotate(&encoding_scheme) {
            info!("Rotates broadcast session ID.");
            // all the time, how should we gate the public advertisement.
            self.identity_codec.rotate_broadcast_session_id();
        }

        let broadcast_priority = if self.state.fast_init_adv_state.is_some() {
            BroadcastPriority::High
        } else {
            match broadcast_state {
                BroadcastState::ScreenLockedOrOff => BroadcastPriority::Low,
                BroadcastState::Background => BroadcastPriority::Low,
                BroadcastState::Foreground => BroadcastPriority::High,
            }
        };

        // Call identity codec to get the advertising bytes for each medium and create the medium broadcast requests.
        let broadcast_medium_requests =
            self.create_medium_broadcast_requests(requests_by_medium)?;

        info!("broadcast_medium_requests {broadcast_medium_requests:?} with {broadcast_priority:?} priority");
        Ok(Some(EngineAction::UpdateBroadcast {
            priority: broadcast_priority,
            requests: broadcast_medium_requests,
            instant_on_lost_seq_num,
        }))
    }

    /// Takes the logical encoding requests for each medium, calls the `identity_codec` to convert
    /// them into raw byte payloads, and wraps them in `BroadcastMediumRequest`s.
    fn create_medium_broadcast_requests(
        &self,
        mut requests_by_medium: HashMap<BroadcastMedium, Vec<EncodingRequest>>,
    ) -> Result<Vec<BroadcastMediumRequest>, BroadcastError> {
        let mut broadcast_medium_requests = vec![];
        for (&medium, encoding_requests) in requests_by_medium.iter_mut() {
            if medium == BroadcastMedium::BleExtended || medium == BroadcastMedium::BleLegacy {
                if let Some(psm) = self
                    .state
                    .connection_server_config
                    .lookup_psm_from_server_info(CommunicationProtocol::Unified)
                {
                    Self::add_psm_de(encoding_requests, psm);
                }
            }

            let adv_bytes: Result<Vec<_>, _> = encoding_requests
                .iter()
                .map(|request| self.identity_codec.encode_with_visibility(request))
                .collect();

            let adv_bytes = match adv_bytes {
                Ok(bytes) => bytes,
                Err(EncodingWithVisibilityError::CredentialsError(e)) => {
                    warn!("Can't create credential-based adv: {e}");
                    continue;
                }
                Err(e) => {
                    warn!("Failed to broadcast: {e}");
                    return Err(e.into());
                }
            };

            let server_type = match medium {
                BroadcastMedium::BleLegacy | BroadcastMedium::BleExtended => {
                    Some(ConnectionServerType::L2cap)
                }
                BroadcastMedium::Mdns => Some(ConnectionServerType::Udp),
                _ => None,
            };

            let server_info = server_type.and_then(|server_type| {
                self.state
                    .connection_server_config
                    .lookup_server_info(server_id(CommunicationProtocol::Unified, server_type))
            });
            broadcast_medium_requests.extend(adv_bytes.into_iter().map(|content| {
                BroadcastMediumRequest {
                    medium,
                    content: content.data,
                    content_type_hint: ContentTypeHint::Up,
                    server_info: server_info.clone(),
                }
            }));
        }
        Ok(broadcast_medium_requests)
    }

    fn add_psm_de(encoding_requests: &mut [EncodingRequest], psm: u16) {
        for request in encoding_requests.iter_mut() {
            match request {
                EncodingRequest::V0 { data_elements, .. } => {
                    data_elements.push(CoreDataElement::BleL2capCocPsm(psm));
                }
                EncodingRequest::V1 { data_elements } => {
                    for data_element in data_elements.values_mut() {
                        data_element.push(CoreDataElement::BleConnectionInformation {
                            mac_address: vec![0; 6],
                            gatt_characteristic: vec![],
                            psm,
                            device_token: 0,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    /// Constructs and inserts the special Fast Initiation control advertisements into the list
    /// of encoding requests.
    ///
    /// Fast Init ads are sent over both BLE Legacy (short format) and BLE Extended (long format)
    /// to support a wider range of discovering devices. They are inserted at the beginning of
    /// the request list to give them priority.
    fn insert_fast_init_encoding_requests(
        requests_by_medium: &mut HashMap<BroadcastMedium, Vec<EncodingRequest>>,
        state: &FastInitAdvState,
    ) {
        let service_ids_supports_legacy: Vec<_> =
            state.service_ids.iter().filter(|a| a.supports_ble_legacy_adv()).cloned().collect();

        if !service_ids_supports_legacy.is_empty() {
            let fast_init_encoding_request = EncodingRequest::Control {
                short_format: true,
                data_elements: vec![
                    CoreDataElement::Requirements(
                        state.required_capabilities.iter().copied().collect(),
                    ),
                    CoreDataElement::ServiceIds(service_ids_supports_legacy.to_vec()),
                    CoreDataElement::DiscoveryType(state.discovery_type),
                ],
            };
            // Fast Init adv should have higher priority that normal advertisement.
            // Insert it at the head.
            requests_by_medium
                .entry(BroadcastMedium::BleLegacy)
                .or_default()
                .insert(0, fast_init_encoding_request);
        }
        if service_ids_supports_legacy.len() != state.service_ids.len() {
            let fast_init_encoding_request = EncodingRequest::Control {
                short_format: false,
                data_elements: vec![
                    CoreDataElement::Requirements(
                        state.required_capabilities.iter().copied().collect(),
                    ),
                    CoreDataElement::ServiceIds(state.service_ids.iter().cloned().collect()),
                    CoreDataElement::DiscoveryType(state.discovery_type),
                ],
            };
            requests_by_medium
                .entry(BroadcastMedium::BleExtended)
                .or_default()
                .insert(0, fast_init_encoding_request);
        }
    }

    /// Determines the `EncodingScheme` to use for advertisements based on the current
    /// `BroadcastState`.
    ///
    /// This function translates the high-level broadcast state (e.g., `Foreground`, `Background`)
    /// into a concrete `EncodingScheme` that defines what data to include in the advertisements.
    /// It sets the maximum visibility level and includes necessary information like the L2CAP PSM
    /// if available.
    fn calculate_encoding_scheme(&self, broadcast_state: BroadcastState) -> EncodingScheme {
        let max_visibility_scope = match broadcast_state {
            BroadcastState::ScreenLockedOrOff => VisibilityScope::SelfScope,
            BroadcastState::Background => VisibilityScope::Contacts,
            BroadcastState::Foreground => VisibilityScope::Everyone,
        };
        let encoder = SchemeEncoder::new(&self.request, max_visibility_scope, vec![]);
        encoder.encoding_scheme()
    }

    /// Calculates the high-level `BroadcastState` based on the current `EngineState`.
    ///
    /// This state determines the overall broadcasting strategy (e.g., power levels,
    /// mediums to use).
    fn calculate_broadcast_state(&self) -> BroadcastState {
        if self.state.screen_state != ScreenState::Unlocked {
            return BroadcastState::ScreenLockedOrOff;
        }

        // Get all services currently being broadcasted from the client request.
        let requested_services: HashSet<ServiceId> = self
            .request
            .services
            .values()
            .flat_map(|per_identity_request| per_identity_request.services.iter())
            .cloned()
            .collect();
        // Check if any of the detected services (from the scanner) match the services we are broadcasting.
        if !self.state.fast_init_detected_services.is_disjoint(&requested_services) {
            // A discoverer is looking for something we are offering. Switch to foreground mode.
            BroadcastState::Foreground
        } else {
            BroadcastState::Background
        }
    }
}

/// Represents the high-level operational state of broadcasting, primarily influenced by
/// Fast Init scan results from a discoverer.
#[derive(Debug, Eq, PartialEq, Ord, PartialOrd, Clone, Copy, Default)]
pub(super) enum BroadcastState {
    #[default]
    ScreenLockedOrOff,
    Background,
    Foreground,
}

/// Holds the state related to Fast Initiation advertisements.
#[derive(Debug, Eq, PartialEq, Clone)]
struct FastInitAdvState {
    service_ids: HashSet<ServiceId>,
    discovery_type: DiscoveryType,
    required_capabilities: HashSet<DeviceCapability>,
}
