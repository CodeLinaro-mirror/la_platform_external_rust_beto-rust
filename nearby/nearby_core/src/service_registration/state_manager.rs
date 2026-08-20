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
//

use crate::api::{ServiceId, VisibilityScope};
use crate::medium::{
    BroadcastMedium, BroadcastMediumRequest, BroadcastPriority, ConnectionMedium,
    ConnectionServerId, ConnectionServerInfo, ConnectionServerType, MediumManager,
};
use crate::service_registration::engine::{BroadcastEngineStateManager, EngineActionV2};
use crate::service_registration::instant_on_lost::InstantOnLostManagerV2;
use crate::service_registration::scheme_encoder::SchemeEncoderV2;
use crate::service_registration::server_config::ConnectionServerConfigV2;
use crate::service_registration::wakeup_scan::WakeupScanState;
use crate::service_registration::Result;
use crate::service_registration::ServiceInfo;
use crate::service_registration::TemporaryCredentialInfo;
use crate::system_state::ScreenState;
use identity_codec::api::{Codec, ConnectivityConfig, CredentialScope, SectionEncoding};
use identity_codec::errors::EncodingWithVisibilityError;
use identity_codec::types::{AdvertisementFormat, ContentTypeHint};

use log::debug;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[allow(dead_code)]
pub(crate) struct StateManagerV2 {
    requests: HashMap<VisibilityScope, Vec<ServiceInfo>>,
    wakeup_requests: HashMap<ServiceId, VisibilityScope>,
    wake_up_state: WakeupScanState,
    screen_state: ScreenState,
    identity_codec: Arc<dyn Codec>,
    medium_manager: Arc<dyn MediumManager>,
    server_config: ConnectionServerConfigV2,
    on_lost_manager: InstantOnLostManagerV2,
    temp_credentials: HashMap<ServiceId, TemporaryCredentialInfo>,
    migration_session_id_advs: HashMap<[u8; 7], BroadcastMediumRequest>,
}

impl StateManagerV2 {
    #[allow(dead_code)]
    pub(crate) fn new(
        identity_codec: Arc<dyn Codec>,
        medium_manager: Arc<dyn MediumManager>,
    ) -> Self {
        Self {
            requests: HashMap::new(),
            wakeup_requests: HashMap::new(),
            wake_up_state: WakeupScanState::default(),
            screen_state: ScreenState::default(),
            identity_codec,
            server_config: ConnectionServerConfigV2::new(
                medium_manager.supported_connection_server_types().iter().copied().collect(),
            ),
            on_lost_manager: InstantOnLostManagerV2::new(),
            medium_manager,
            temp_credentials: HashMap::new(),
            migration_session_id_advs: HashMap::new(),
        }
    }

    #[allow(dead_code)]
    fn refresh(&mut self, check_connection_server: bool) -> Result<Option<EngineActionV2>> {
        let supported_mediums: HashSet<_> =
            self.medium_manager.supported_broadcast_mediums().iter().copied().collect();

        let max_visibility = self.calculate_max_visibility_scope();

        let mut active_service_ids = HashSet::new();
        if let Some(max) = max_visibility {
            for (scope, services) in &self.requests {
                if scope <= &max {
                    for service in services {
                        let _ = active_service_ids.insert(service.service_id);
                    }
                }
            }
        }
        self.identity_codec.set_active_service_ids(active_service_ids);

        if check_connection_server {
            let server_action = if self.screen_state == ScreenState::Off
                || self.screen_state == ScreenState::Locked
            {
                if max_visibility == Some(VisibilityScope::SelfScope) {
                    self.server_config.calculate_server_action(&self.requests)
                } else {
                    self.server_config.calculate_server_action(&HashMap::new())
                }
            } else {
                self.server_config.calculate_server_action(&self.requests)
            };
            if let Some(server_config) = server_action {
                return Ok(Some(EngineActionV2::UpdateConnectionServer { server_config }));
            }
        }
        if self.server_config.is_pending_update() {
            debug!("StateManagerV2::refresh: server update is pending, delaying broadcast update");
            return Ok(None);
        }
        let encoding_scheme = if let Some(max) = max_visibility {
            SchemeEncoderV2::new(&self.requests, max).encoding_scheme()
        } else {
            Default::default()
        };

        let mut wakeup_medium_to_adv_data = HashMap::new();
        for (sid, scope) in &self.wakeup_requests {
            let adv_datas = match self.identity_codec.encode_wakeup(*scope, *sid) {
                Ok(data) => data,
                Err(EncodingWithVisibilityError::UnsupportedApiRequest) => {
                    debug!("Skipping wakeup advertisement for {sid:?} with scope {scope:?} as it's not supported by the codec");
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            for adv_data in adv_datas {
                // Wakeup advertisements are limited to BLE legacy medium.
                if supported_mediums.contains(&BroadcastMedium::BleLegacy) {
                    wakeup_medium_to_adv_data
                        .entry(BroadcastMedium::BleLegacy)
                        .or_insert_with(Vec::new)
                        .push(adv_data.clone());
                }
            }
        }

        let has_active_temp_creds = !self.temp_credentials.is_empty();

        let (instant_on_lost_seq_num, medium_to_sections) =
            self.on_lost_manager.calculate_sections_with_instant_on_lost(
                &encoding_scheme,
                &supported_mediums,
                has_active_temp_creds,
            );

        if medium_to_sections.is_empty() && wakeup_medium_to_adv_data.is_empty() {
            return Ok(Some(EngineActionV2::UpdateBroadcast {
                priority: BroadcastPriority::Low,
                requests: vec![],
                instant_on_lost_seq_num,
            }));
        }

        let priority = if self.wake_up_state.service_id_visibility_mapping.is_empty()
            && self.wakeup_requests.is_empty()
        {
            BroadcastPriority::Low
        } else {
            BroadcastPriority::High
        };

        let connectivity_config = ConnectivityConfig {
            l2cap_coc_psm: self.server_config.lookup_psm(),
            wifi_aware_supported: self.medium_manager.is_wifi_aware_supported(),
        };

        let mut medium_requests = vec![];

        // Add wakeup advertisements
        for (medium, adv_datas) in wakeup_medium_to_adv_data {
            for adv_data in adv_datas {
                medium_requests.push(BroadcastMediumRequest {
                    medium,
                    content: adv_data.data,
                    content_type_hint: ContentTypeHint::Up,
                    server_info: None,
                });
            }
        }

        for (medium, sections) in medium_to_sections {
            let server_type = match medium {
                BroadcastMedium::BleLegacy | BroadcastMedium::BleExtended => {
                    Some(ConnectionServerType::L2cap)
                }
                BroadcastMedium::Mdns => Some(ConnectionServerType::Udp(ConnectionMedium::WifiLan)),
                BroadcastMedium::WifiAware => {
                    Some(ConnectionServerType::Udp(ConnectionMedium::WifiAware))
                }
                _ => None,
            };
            let server_info = server_type.and_then(|st| self.server_config.lookup_server_info(st));

            match medium.advertisement_format() {
                AdvertisementFormat::V0 | AdvertisementFormat::DctIos => {
                    // 1. Stable visibilities
                    for (scope, encoding) in sections {
                        let mut single_section = HashMap::new();
                        let _ = single_section.insert(CredentialScope::Identity(scope), encoding);
                        let adv_data = match self.identity_codec.encode(
                            single_section,
                            true,
                            connectivity_config,
                        ) {
                            Ok(data) => data,
                            Err(EncodingWithVisibilityError::UnsupportedApiRequest) => {
                                debug!("Skipping advertisement for scope {scope:?} on medium {medium:?} as it's not supported by the codec");
                                continue;
                            }
                            Err(e) => return Err(e.into()),
                        };
                        if let Some(failed) = &adv_data.failed_sections {
                            for scope in failed.keys() {
                                debug!("Failed to encode section for scope {scope:?} due to missing credentials");
                            }
                        }
                        if !adv_data.data.is_empty() {
                            medium_requests.push(BroadcastMediumRequest {
                                medium,
                                content: adv_data.data,
                                content_type_hint: ContentTypeHint::Up,
                                server_info: server_info.clone(),
                            });
                        }
                    }
                    // 2. Temporary credentials (V0/DctIos)
                    for (&sid, temp_cred_info) in &self.temp_credentials {
                        let ssi_opt = &temp_cred_info.service_specific_info;
                        for handle in &temp_cred_info.handles {
                            let mut single_section = HashMap::new();
                            let mut service_info_map = HashMap::new();
                            let _ = service_info_map.insert(sid, ssi_opt.clone());
                            let _ = single_section.insert(
                                CredentialScope::Temporary(handle.clone()),
                                SectionEncoding::Normal { service_info_map },
                            );
                            let adv_data = match self.identity_codec.encode(
                                single_section,
                                true, // is_v0 = true for V0/DctIos
                                connectivity_config,
                            ) {
                                Ok(data) => data,
                                Err(EncodingWithVisibilityError::UnsupportedApiRequest) => {
                                    debug!("Skipping advertisement for temp cred handle {handle:?} on medium {medium:?} as it's not supported by the codec");
                                    continue;
                                }
                                Err(e) => return Err(e.into()),
                            };
                            medium_requests.push(BroadcastMediumRequest {
                                medium,
                                content: adv_data.data,
                                content_type_hint: ContentTypeHint::Up,
                                server_info: server_info.clone(),
                            });
                        }
                    }
                }
                AdvertisementFormat::V1 => {
                    let mut encoding_sections = HashMap::new();
                    // Add stable visibilities
                    for (scope, encoding) in sections {
                        let _ =
                            encoding_sections.insert(CredentialScope::Identity(scope), encoding);
                    }

                    // Add temporary credentials
                    for (&sid, temp_cred_info) in &self.temp_credentials {
                        let ssi_opt = &temp_cred_info.service_specific_info;
                        for handle in &temp_cred_info.handles {
                            let mut service_info_map = HashMap::new();
                            let _ = service_info_map.insert(sid, ssi_opt.clone());
                            let _ = encoding_sections.insert(
                                CredentialScope::Temporary(handle.clone()),
                                SectionEncoding::Normal { service_info_map },
                            );
                        }
                    }
                    let adv_data = match self.identity_codec.encode(
                        encoding_sections,
                        false,
                        connectivity_config,
                    ) {
                        Ok(data) => data,
                        Err(EncodingWithVisibilityError::UnsupportedApiRequest) => {
                            debug!("Skipping V1 advertisement on medium {medium:?} as it's not supported by the codec");
                            continue;
                        }
                        Err(e) => return Err(e.into()),
                    };
                    if let Some(failed) = &adv_data.failed_sections {
                        for scope in failed.keys() {
                            debug!("Failed to encode section for scope {scope:?} in V1 advertisement due to missing credentials");
                        }
                    }
                    if !adv_data.data.is_empty() {
                        medium_requests.push(BroadcastMediumRequest {
                            medium,
                            content: adv_data.data,
                            content_type_hint: ContentTypeHint::Up,
                            server_info,
                        });
                    }
                }
            }
        }

        if supported_mediums.contains(&BroadcastMedium::BleLegacy) {
            for migration_req in self.migration_session_id_advs.values() {
                medium_requests.push(migration_req.clone());
            }
        }

        Ok(Some(EngineActionV2::UpdateBroadcast {
            priority,
            requests: medium_requests,
            instant_on_lost_seq_num,
        }))
    }

    fn calculate_max_visibility_scope(&self) -> Option<VisibilityScope> {
        if self.screen_state == ScreenState::Off || self.screen_state == ScreenState::Locked {
            let has_self_wakeup =
                self.wake_up_state.service_id_visibility_mapping.iter().any(|(sid, scopes)| {
                    scopes.contains(&VisibilityScope::SelfScope)
                        && self
                            .requests
                            .values()
                            .any(|services| services.iter().any(|si| si.service_id == *sid))
                });
            if has_self_wakeup {
                Some(VisibilityScope::SelfScope)
            } else {
                None
            }
        } else {
            Some(VisibilityScope::Everyone)
        }
    }
}

impl BroadcastEngineStateManager for StateManagerV2 {
    fn update_broadcast_requests(
        &mut self,
        requests: HashMap<VisibilityScope, Vec<ServiceInfo>>,
        temp_credentials: HashMap<ServiceId, TemporaryCredentialInfo>,
    ) -> Result<Option<EngineActionV2>> {
        self.requests = requests;
        self.temp_credentials = temp_credentials;
        self.refresh(true)
    }

    fn update_wakeup_adv(
        &mut self,
        requests: HashMap<ServiceId, VisibilityScope>,
    ) -> Result<Option<EngineActionV2>> {
        self.wakeup_requests = requests;
        self.refresh(false)
    }

    fn on_wake_up_state_changed(
        &mut self,
        state: WakeupScanState,
    ) -> Result<Option<EngineActionV2>> {
        if self.wake_up_state == state {
            return Ok(None);
        }
        self.wake_up_state = state;
        self.refresh(true)
    }

    fn on_screen_state_changed(&mut self, state: ScreenState) -> Result<Option<EngineActionV2>> {
        if self.screen_state == state {
            return Ok(None);
        }
        debug!("BroadcastEngineStateManager: Screen state changed to {state:?}");
        self.screen_state = state;
        self.refresh(true)
    }

    fn on_server_info_changed(
        &mut self,
        server_info: HashMap<ConnectionServerId, ConnectionServerInfo>,
    ) -> Result<Option<EngineActionV2>> {
        if self.server_config.update_server_info(server_info) {
            self.refresh(false)
        } else {
            Ok(None)
        }
    }

    fn on_local_identity_changed(&mut self) -> Result<Option<EngineActionV2>> {
        self.refresh(false)
    }

    fn on_rotate_session_id(&mut self) -> Result<Option<EngineActionV2>> {
        self.identity_codec.rotate_broadcast_session_id();
        self.refresh(false)
    }

    fn on_stop_instant_on_lost_adv(&mut self, seq_num: u64) -> Result<Option<EngineActionV2>> {
        if self.on_lost_manager.stop_instant_on_lost_adv(seq_num) {
            self.refresh(false)
        } else {
            Ok(None)
        }
    }

    fn broadcast_migration_session_id(
        &mut self,
        session_id: [u8; 7],
    ) -> Result<(Option<u16>, Option<EngineActionV2>)> {
        let adv_data = match self.identity_codec.encode_migration_session_id(session_id) {
            Ok(data) => data,
            Err(e) => return Err(e.into()),
        };
        let server_info = self.server_config.lookup_server_info(ConnectionServerType::L2cap);
        let psm = if let Some(ConnectionServerInfo::L2cap { psm }) = server_info {
            Some(psm)
        } else {
            None
        };
        let request = crate::medium::BroadcastMediumRequest {
            medium: crate::medium::BroadcastMedium::BleLegacy,
            content: adv_data.data,
            content_type_hint: ContentTypeHint::Up,
            server_info,
        };
        let _ = self.migration_session_id_advs.insert(session_id, request);
        let action = self.refresh(true)?;
        Ok((psm, action))
    }

    fn stop_migration_session_id_broadcast(
        &mut self,
        session_id: [u8; 7],
    ) -> Result<Option<EngineActionV2>> {
        let _ = self.migration_session_id_advs.remove(&session_id);
        self.refresh(true)
    }
}
