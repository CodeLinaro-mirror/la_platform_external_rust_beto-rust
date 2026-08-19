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

use crate::api::{ClientSessionId, ServiceId};
use crate::medium::adhoc_network::AdhocWifiCredentials;
use crate::session::v0_3::data_link::{ConnectionConstraints, WifiInfraSta};
use crate::OptimizationProfile as ApiOptimizationProfile;
use up_wire_proto::proto::v0_3::{
    ControlFrame, OptimizationProfile as ProtoOptimizationProfile, SavedDeviceRecordInfo,
};

use super::ControlSequenceId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BroadcastInfoPayload {
    pub(crate) profile_id: i64,
    pub(crate) broadcast_payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BroadcastRequestPayload {
    pub(crate) broadcast_info: Vec<BroadcastInfoPayload>,
}

#[derive(Debug, Clone)]
pub(crate) enum MediumMigrationRequestPayload {
    WifiDirectNegotiate {
        supported_frequencies: Vec<u8>,
        prefers_group_owner: bool,
        connected_ap_frequency: Option<u32>,
    },
    WifiDirectJoin {
        credentials: AdhocWifiCredentials,
    },
    BleFallback {
        offered_psm: u16,
        wifi_infra_sta: Option<WifiInfraSta>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct MediumMigrationAbortPayload {
    pub(crate) sequence_id: ControlSequenceId,
}

#[derive(Debug, Clone)]
pub(crate) struct CloseRequestPayload {
    pub(crate) connection_id: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttestationProfile {
    Unknown = 0,
    Basic = 1,
    Strong = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InitiatePinCompareRequestPayload {
    pub(crate) initiator_unsecured_metadata: String,
    pub(crate) service_id: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContinuePinCompareRequestPayload {
    pub(crate) initiator_nonce: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfirmPinCompareRequestPayload;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuthenticatePublicKeyRequestPayload {
    pub(crate) chosen_public_key_hash: Vec<u8>,
    pub(crate) challenge: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttestationRequestPayload {
    pub(crate) profile: AttestationProfile,
    pub(crate) challenge: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetupIntegrityRequestPayload {
    pub(crate) initiator_mac: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct AuthenticationRequestPayload {
    pub(crate) initiate_pin_compare: Option<InitiatePinCompareRequestPayload>,
    pub(crate) continue_pin_compare: Option<ContinuePinCompareRequestPayload>,
    pub(crate) confirm_pin_compare: Option<ConfirmPinCompareRequestPayload>,
    pub(crate) authenticate_public_key: Option<AuthenticatePublicKeyRequestPayload>,
    pub(crate) attestation: Option<AttestationRequestPayload>,
    pub(crate) setup_integrity: Option<SetupIntegrityRequestPayload>,
    pub(crate) profile_id: Option<i64>,
    pub(crate) client_session_id: Option<u64>,
}

#[derive(Debug, Clone)]
pub(crate) struct SaveDeviceRequestPayload {
    pub(crate) sdr_info: SavedDeviceRecordInfo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionType {
    SmallMessages = 1,
    HighBandwidth = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OptimizationProfile {
    BulkTransfer = 1,
    Streaming = 2,
}

#[derive(Debug, Clone)]
pub(crate) enum ClientSessionRequestPayload {
    OpenSession {
        profile_id: u64,
        service_id: ServiceId,
        client_session_id: ClientSessionId,
        connection_constraints: ConnectionConstraints,
        session_metadata: String,
    },
    CloseSession {
        client_session_id: ClientSessionId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VersionInfoPayload {
    pub(crate) version: i32,
    pub(crate) flags: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VersionRequestPayload {
    pub(crate) offered_versions: Vec<VersionInfoPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PathInfoPayload {
    pub(crate) profile_id: i64,
    pub(crate) connection_id: u64,
    pub(crate) ip_address: String,
    pub(crate) quic_client_port_number: i32,
    pub(crate) quic_server_port_number: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PathRequestPayload {
    pub(crate) path_info: Vec<PathInfoPayload>,
}

#[derive(Debug, Clone)]
pub(crate) enum ControlRequestPayload {
    MediumMigration(MediumMigrationRequestPayload),
    MediumMigrationAbort(MediumMigrationAbortPayload),
    Broadcast(BroadcastRequestPayload),
    Close(CloseRequestPayload),
    Authentication(AuthenticationRequestPayload),
    SaveDevice(SaveDeviceRequestPayload),
    ClientSession(ClientSessionRequestPayload),
    Version(VersionRequestPayload),
    Path(PathRequestPayload),
}

#[derive(Debug, Clone)]
pub(crate) struct ControlRequest {
    pub sequence_id: ControlSequenceId,
    pub payload: ControlRequestPayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ControlRequestType {
    MediumMigration,
    MediumMigrationAbort,
    Broadcast,
    Close,
    Authentication,
    SaveDevice,
    ClientSession,
    Version,
    Path,
}

impl ControlRequest {
    pub(crate) fn new(
        sequence_id: Option<ControlSequenceId>,
        payload: ControlRequestPayload,
    ) -> Self {
        Self { sequence_id: sequence_id.unwrap_or_else(|| rand::random::<i64>() | 1), payload }
    }

    pub(crate) fn request_type(&self) -> ControlRequestType {
        self.payload.request_type()
    }
}

impl ControlRequestPayload {
    pub(crate) fn request_type(&self) -> ControlRequestType {
        match self {
            ControlRequestPayload::MediumMigration(_) => ControlRequestType::MediumMigration,
            ControlRequestPayload::MediumMigrationAbort(_) => {
                ControlRequestType::MediumMigrationAbort
            }
            ControlRequestPayload::Broadcast(_) => ControlRequestType::Broadcast,
            ControlRequestPayload::Close(_) => ControlRequestType::Close,
            ControlRequestPayload::Authentication(_) => ControlRequestType::Authentication,
            ControlRequestPayload::SaveDevice(_) => ControlRequestType::SaveDevice,
            ControlRequestPayload::ClientSession(_) => ControlRequestType::ClientSession,
            ControlRequestPayload::Version(_) => ControlRequestType::Version,
            ControlRequestPayload::Path(_) => ControlRequestType::Path,
        }
    }
}

impl TryFrom<ControlRequest> for ControlFrame {
    type Error = ControlParseError;

    fn try_from(req: ControlRequest) -> Result<Self, Self::Error> {
        let mut frame = ControlFrame::new();
        frame.set_sequence_id(req.sequence_id);
        match req.payload {
            ControlRequestPayload::MediumMigration(request) => {
                let mut proto_req = up_wire_proto::proto::v0_3::MediumMigrationRequest::new();
                match request {
                    MediumMigrationRequestPayload::WifiDirectNegotiate {
                        supported_frequencies,
                        prefers_group_owner,
                        connected_ap_frequency,
                    } => {
                        let mut wfd =
                            up_wire_proto::proto::v0_3::medium_migration_request::WiFiDirect::new();
                        let mut caps = up_wire_proto::proto::v0_3::WiFiDirectCapabilities::new();
                        caps.set_supported_frequencies(supported_frequencies);
                        caps.set_prefer_group_owner(prefers_group_owner);
                        if let Some(freq) = connected_ap_frequency {
                            caps.set_ap_frequency(freq as i32);
                        }
                        wfd.set_capabilities(caps);
                        proto_req.set_wifi_direct(wfd);
                    }
                    MediumMigrationRequestPayload::WifiDirectJoin { credentials } => {
                        let mut wfd =
                            up_wire_proto::proto::v0_3::medium_migration_request::WiFiDirect::new();
                        if let AdhocWifiCredentials::WifiDirect { ssid, password, frequency } =
                            credentials
                        {
                            let mut go_info =
                                up_wire_proto::proto::v0_3::WiFiDirectGroupOwnerInfo::new();
                            go_info.set_ssid(ssid.into_bytes());
                            go_info.set_password(password);
                            go_info.set_frequency(frequency as i32);
                            wfd.set_existing_group_owner_info(go_info);
                        }
                        proto_req.set_wifi_direct(wfd);
                    }
                    MediumMigrationRequestPayload::BleFallback { offered_psm, wifi_infra_sta } => {
                        let mut ble =
                            up_wire_proto::proto::v0_3::medium_migration_request::BluetoothLowEnergy::new(
                            );
                        ble.set_offered_psm(offered_psm as i32);
                        proto_req.set_ble(ble);

                        if let Some(sta) = wifi_infra_sta {
                            let mut lan =
                                up_wire_proto::proto::v0_3::medium_migration_request::LocalAreaNetwork::new(
                                );
                            let mut sta_info =
                                up_wire_proto::proto::v0_3::medium_migration_request::WiFiInfraSta::new();
                            sta_info.set_ap_frequency(sta.ap_frequency as i32);
                            sta_info.set_bssid(sta.bssid.to_vec());
                            sta_info.set_is_tdls_supported(sta.is_tdls_supported);
                            lan.set_wifi_infra_sta(sta_info);
                            proto_req.set_lan(lan);
                        }
                    }
                }
                frame.set_medium_migration_request(proto_req);
            }
            ControlRequestPayload::MediumMigrationAbort(_) => {
                return Err(ControlParseError::InvalidValue(
                    "MediumMigrationAbort is not supported in v0_3".to_string(),
                ));
            }
            ControlRequestPayload::Broadcast(request) => {
                let mut proto_req = up_wire_proto::proto::v0_3::BroadcastRequest::new();
                for info_payload in request.broadcast_info {
                    let mut info = up_wire_proto::proto::v0_3::BroadcastInfo::new();
                    info.set_profile_id(info_payload.profile_id);
                    info.set_broadcast_payload(info_payload.broadcast_payload);
                    proto_req.broadcast_info_mut().push(info);
                }
                frame.set_broadcast_request(proto_req);
            }
            ControlRequestPayload::Close(request) => {
                let mut proto_req = up_wire_proto::proto::v0_3::CloseRequest::new();
                proto_req.set_connection_id(u64::from_le_bytes(
                    request.connection_id.as_slice().try_into().unwrap_or([0u8; 8]),
                ));
                frame.set_close_request(proto_req);
            }
            ControlRequestPayload::Authentication(request) => {
                let mut proto_req = up_wire_proto::proto::v0_3::AuthenticationRequest::new();
                if let Some(init) = request.initiate_pin_compare {
                    let mut sub = up_wire_proto::proto::v0_3::InitiatePinCompareRequest::new();
                    sub.set_initiator_unsecured_metadata(
                        init.initiator_unsecured_metadata.into_bytes(),
                    );
                    if let Some(svc) = init.service_id {
                        sub.set_service_id(svc);
                    }
                    proto_req.set_initiate_pin_compare(sub);
                }
                if let Some(cont) = request.continue_pin_compare {
                    let mut sub = up_wire_proto::proto::v0_3::ContinuePinCompareRequest::new();
                    sub.set_initiator_nonce(cont.initiator_nonce);
                    proto_req.set_continue_pin_compare(sub);
                }
                if let Some(_fin) = request.confirm_pin_compare {
                    let sub = up_wire_proto::proto::v0_3::ConfirmPinCompareRequest::new();
                    proto_req.set_confirm_pin_compare(sub);
                }
                if let Some(auth_key) = request.authenticate_public_key {
                    let mut sub = up_wire_proto::proto::v0_3::AuthenticatePublicKeyRequest::new();
                    sub.set_chosen_public_key_hash(auth_key.chosen_public_key_hash);
                    sub.set_challenge(auth_key.challenge);
                    proto_req.set_authenticate_public_key(sub);
                }
                if let Some(att) = request.attestation {
                    let mut sub = up_wire_proto::proto::v0_3::AttestationRequest::new();
                    sub.set_profile(match att.profile {
                        AttestationProfile::Unknown => {
                            up_wire_proto::proto::v0_3::AttestationProfile::Unknown
                        }
                        AttestationProfile::Basic => {
                            up_wire_proto::proto::v0_3::AttestationProfile::Basic
                        }
                        AttestationProfile::Strong => {
                            up_wire_proto::proto::v0_3::AttestationProfile::Strong
                        }
                    });
                    sub.set_challenge(att.challenge);
                    proto_req.set_attestation(sub);
                }
                if let Some(mac) = request.setup_integrity {
                    let mut sub = up_wire_proto::proto::v0_3::SetupProtocolIntegrityRequest::new();
                    sub.set_initiator_mac(mac.initiator_mac);
                    proto_req.set_setup_integrity(sub);
                }
                if let Some(pid) = request.profile_id {
                    proto_req.set_profile_id(pid);
                }
                if let Some(csid) = request.client_session_id {
                    proto_req.set_client_session_id(csid);
                }
                frame.set_authentication_request(proto_req);
            }
            ControlRequestPayload::SaveDevice(request) => {
                let mut proto_req = up_wire_proto::proto::v0_3::SaveDeviceRequest::new();
                proto_req.set_sdr_info(request.sdr_info);
                frame.set_save_device_request(proto_req);
            }
            ControlRequestPayload::ClientSession(request) => {
                let mut proto_req = up_wire_proto::proto::v0_3::ClientSessionRequest::new();
                match request {
                    ClientSessionRequestPayload::OpenSession {
                        profile_id,
                        service_id,
                        client_session_id,
                        connection_constraints,
                        session_metadata,
                    } => {
                        let mut sub = up_wire_proto::proto::v0_3::OpenSessionRequest::new();
                        sub.set_profile_id(profile_id as i64);
                        sub.set_service_id(service_id.as_u128().to_le_bytes().to_vec());
                        sub.set_client_session_id({
                            let mut bytes = [0u8; 8];
                            if hex::decode_to_slice(&client_session_id.0, &mut bytes).is_ok() {
                                u64::from_le_bytes(bytes)
                            } else {
                                return Err(ControlParseError::InvalidValue(
                                    "Invalid client session ID".to_string(),
                                ));
                            }
                        });

                        let optimization_profile = match &connection_constraints {
                            ConnectionConstraints::LowBandwidth => {
                                ProtoOptimizationProfile::Unspecified
                            }
                            ConnectionConstraints::HighBandwidth {
                                optimization_profile, ..
                            } => match optimization_profile {
                                ApiOptimizationProfile::BulkTransfer => {
                                    ProtoOptimizationProfile::BulkTransfer
                                }
                                ApiOptimizationProfile::AudioVideoStreaming => {
                                    ProtoOptimizationProfile::Streaming
                                }
                                ApiOptimizationProfile::SmallMessage => {
                                    ProtoOptimizationProfile::Unspecified
                                }
                            },
                        };
                        sub.set_optimization_profile(optimization_profile);
                        sub.set_session_metadata(session_metadata.into_bytes());
                        proto_req.set_open_session(sub);
                    }
                    ClientSessionRequestPayload::CloseSession { client_session_id } => {
                        let mut sub = up_wire_proto::proto::v0_3::CloseSessionRequest::new();
                        sub.set_client_session_id({
                            let mut bytes = [0u8; 8];
                            if hex::decode_to_slice(&client_session_id.0, &mut bytes).is_ok() {
                                u64::from_le_bytes(bytes)
                            } else {
                                return Err(ControlParseError::InvalidValue(
                                    "Invalid client session ID".to_string(),
                                ));
                            }
                        });
                        proto_req.set_close_session(sub);
                    }
                }
                frame.set_client_session_request(proto_req);
            }
            ControlRequestPayload::Version(request) => {
                let mut proto_req = up_wire_proto::proto::v0_3::VersionRequest::new();
                for version_info in request.offered_versions {
                    let mut info = up_wire_proto::proto::v0_3::VersionInfo::new();
                    info.set_version(version_info.version);
                    info.set_flags(version_info.flags);
                    proto_req.offered_versions_mut().push(info);
                }
                frame.set_version_request(proto_req);
            }
            ControlRequestPayload::Path(request) => {
                let mut proto_req = up_wire_proto::proto::v0_3::PathRequest::new();
                for path_info in request.path_info {
                    let mut info = up_wire_proto::proto::v0_3::PathInfo::new();
                    info.set_profile_id(path_info.profile_id);
                    info.set_connection_id(path_info.connection_id);
                    info.set_ip_address(path_info.ip_address);
                    info.set_quic_client_port_number(path_info.quic_client_port_number);
                    info.set_quic_server_port_number(path_info.quic_server_port_number);
                    proto_req.path_info_mut().push(info);
                }
                frame.set_path_request(proto_req);
            }
        }
        Ok(frame)
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ControlParseError {
    #[error("Missing field: {0}")]
    MissingField(String),
    #[error("Invalid value: {0}")]
    InvalidValue(String),
}

impl TryFrom<ControlFrame> for ControlRequest {
    type Error = ControlParseError;

    fn try_from(frame: ControlFrame) -> Result<Self, Self::Error> {
        let sequence_id = frame.sequence_id();

        let payload = if frame.has_medium_migration_request() {
            let req = frame.medium_migration_request();
            if req.has_wifi_direct() {
                let wfd = req.wifi_direct();
                if wfd.has_existing_group_owner_info() {
                    let go_info = wfd.existing_group_owner_info();
                    let ssid = String::from_utf8_lossy(go_info.ssid()).to_string();
                    let credentials = AdhocWifiCredentials::WifiDirect {
                        ssid,
                        password: go_info.password().to_string(),
                        frequency: go_info.frequency() as u32,
                    };
                    ControlRequestPayload::MediumMigration(
                        MediumMigrationRequestPayload::WifiDirectJoin { credentials },
                    )
                } else if wfd.has_capabilities() {
                    let caps = wfd.capabilities();
                    let connected_ap_freq = caps.ap_frequency();
                    let connected_ap_frequency =
                        if connected_ap_freq > 0 { Some(connected_ap_freq as u32) } else { None };
                    ControlRequestPayload::MediumMigration(
                        MediumMigrationRequestPayload::WifiDirectNegotiate {
                            supported_frequencies: caps.supported_frequencies().to_vec(),
                            prefers_group_owner: caps.prefer_group_owner(),
                            connected_ap_frequency,
                        },
                    )
                } else {
                    return Err(ControlParseError::InvalidValue(
                        "WiFiDirect must have capabilities or existing_group_owner_info"
                            .to_string(),
                    ));
                }
            } else if req.has_ble() {
                let ble = req.ble();
                let wifi_infra_sta = if req.has_lan() && req.lan().has_wifi_infra_sta() {
                    let sta = req.lan().wifi_infra_sta();
                    let mut bssid = [0u8; 6];
                    let bssid_bytes = sta.bssid();
                    if bssid_bytes.len() == 6 {
                        bssid.copy_from_slice(bssid_bytes.as_ref());
                    }
                    Some(WifiInfraSta {
                        bssid,
                        ap_frequency: sta.ap_frequency() as u32,
                        is_tdls_supported: sta.is_tdls_supported(),
                    })
                } else {
                    None
                };
                let offered_psm = u16::try_from(ble.offered_psm()).map_err(|_| {
                    ControlParseError::InvalidValue(format!("Invalid PSM: {}", ble.offered_psm()))
                })?;
                ControlRequestPayload::MediumMigration(MediumMigrationRequestPayload::BleFallback {
                    offered_psm,
                    wifi_infra_sta,
                })
            } else {
                return Err(ControlParseError::InvalidValue(
                    "MediumMigrationRequest must have either wifi_direct or ble".to_string(),
                ));
            }
        } else if frame.has_broadcast_request() {
            let req = frame.broadcast_request();
            let broadcast_info = req
                .broadcast_info()
                .iter()
                .map(|info| BroadcastInfoPayload {
                    profile_id: info.profile_id(),
                    broadcast_payload: info.broadcast_payload().to_vec(),
                })
                .collect();
            ControlRequestPayload::Broadcast(BroadcastRequestPayload { broadcast_info })
        } else if frame.has_close_request() {
            let req = frame.close_request();
            ControlRequestPayload::Close(CloseRequestPayload {
                connection_id: req.connection_id().to_le_bytes().to_vec(),
            })
        } else if frame.has_authentication_request() {
            let req = frame.authentication_request();
            let initiate_pin_compare = if req.has_initiate_pin_compare() {
                let sub = req.initiate_pin_compare();
                let service_id = if !sub.service_id().is_empty() {
                    Some(sub.service_id().to_vec())
                } else {
                    None
                };
                Some(InitiatePinCompareRequestPayload {
                    initiator_unsecured_metadata: String::from_utf8_lossy(
                        sub.initiator_unsecured_metadata(),
                    )
                    .to_string(),
                    service_id,
                })
            } else {
                None
            };
            let continue_pin_compare = if req.has_continue_pin_compare() {
                let sub = req.continue_pin_compare();
                Some(ContinuePinCompareRequestPayload {
                    initiator_nonce: sub.initiator_nonce().to_vec(),
                })
            } else {
                None
            };
            let confirm_pin_compare = if req.has_confirm_pin_compare() {
                Some(ConfirmPinCompareRequestPayload)
            } else {
                None
            };
            let authenticate_public_key = if req.has_authenticate_public_key() {
                let sub = req.authenticate_public_key();
                Some(AuthenticatePublicKeyRequestPayload {
                    chosen_public_key_hash: sub.chosen_public_key_hash().to_vec(),
                    challenge: sub.challenge().to_vec(),
                })
            } else {
                None
            };
            let attestation = if req.has_attestation() {
                let sub = req.attestation();
                let profile = match sub.profile() {
                    up_wire_proto::proto::v0_3::AttestationProfile::Basic => {
                        AttestationProfile::Basic
                    }
                    up_wire_proto::proto::v0_3::AttestationProfile::Strong => {
                        AttestationProfile::Strong
                    }
                    _ => AttestationProfile::Unknown,
                };
                Some(AttestationRequestPayload { profile, challenge: sub.challenge().to_vec() })
            } else {
                None
            };
            let setup_integrity = if req.has_setup_integrity() {
                let sub = req.setup_integrity();
                Some(SetupIntegrityRequestPayload { initiator_mac: sub.initiator_mac().to_vec() })
            } else {
                None
            };
            let profile_id = if req.profile_id() != 0 { Some(req.profile_id()) } else { None };
            let client_session_id =
                if req.client_session_id() != 0 { Some(req.client_session_id()) } else { None };

            ControlRequestPayload::Authentication(AuthenticationRequestPayload {
                initiate_pin_compare,
                continue_pin_compare,
                confirm_pin_compare,
                authenticate_public_key,
                attestation,
                setup_integrity,
                profile_id,
                client_session_id,
            })
        } else if frame.has_save_device_request() {
            let req = frame.save_device_request();
            if !req.has_sdr_info() {
                return Err(ControlParseError::MissingField("sdr_info".to_string()));
            }
            ControlRequestPayload::SaveDevice(SaveDeviceRequestPayload {
                sdr_info: req.sdr_info().to_owned(),
            })
        } else if frame.has_client_session_request() {
            let req = frame.client_session_request();
            if req.has_open_session() {
                let open = req.open_session();
                ControlRequestPayload::ClientSession(ClientSessionRequestPayload::OpenSession {
                    profile_id: open.profile_id() as u64,
                    service_id: {
                        let mut arr = [0u8; 16];
                        let bytes = open.service_id();
                        let len = std::cmp::min(bytes.len(), 16);
                        if let (Some(dest), Some(src)) = (arr.get_mut(..len), bytes.get(..len)) {
                            dest.copy_from_slice(src);
                        }
                        ServiceId::from_u128(u128::from_le_bytes(arr))
                    },
                    client_session_id: ClientSessionId(hex::encode(
                        open.client_session_id().to_le_bytes(),
                    )),
                    connection_constraints: match open.optimization_profile() {
                        ProtoOptimizationProfile::BulkTransfer => {
                            ConnectionConstraints::HighBandwidth {
                                optimization_profile: ApiOptimizationProfile::BulkTransfer,
                                expect_concurrent_sessions: false,
                            }
                        }
                        ProtoOptimizationProfile::Streaming => {
                            ConnectionConstraints::HighBandwidth {
                                optimization_profile: ApiOptimizationProfile::AudioVideoStreaming,
                                expect_concurrent_sessions: false,
                            }
                        }
                        _ => ConnectionConstraints::LowBandwidth,
                    },
                    session_metadata: String::from_utf8_lossy(open.session_metadata()).to_string(),
                })
            } else if req.has_close_session() {
                ControlRequestPayload::ClientSession(ClientSessionRequestPayload::CloseSession {
                    client_session_id: ClientSessionId(hex::encode(
                        req.close_session().client_session_id().to_le_bytes(),
                    )),
                })
            } else {
                return Err(ControlParseError::InvalidValue(
                    "ClientSessionRequest payload not set".to_string(),
                ));
            }
        } else if frame.has_version_request() {
            let req = frame.version_request();
            let offered_versions = req
                .offered_versions()
                .iter()
                .map(|info| VersionInfoPayload { version: info.version(), flags: info.flags() })
                .collect();
            ControlRequestPayload::Version(VersionRequestPayload { offered_versions })
        } else if frame.has_path_request() {
            let req = frame.path_request();
            let path_info = req
                .path_info()
                .iter()
                .map(|info| PathInfoPayload {
                    profile_id: info.profile_id(),
                    connection_id: info.connection_id(),
                    ip_address: info.ip_address().to_string(),
                    quic_client_port_number: info.quic_client_port_number(),
                    quic_server_port_number: info.quic_server_port_number(),
                })
                .collect();
            ControlRequestPayload::Path(PathRequestPayload { path_info })
        } else {
            return Err(ControlParseError::InvalidValue(
                "ControlFrame is not a request".to_string(),
            ));
        };

        Ok(ControlRequest { sequence_id, payload })
    }
}
