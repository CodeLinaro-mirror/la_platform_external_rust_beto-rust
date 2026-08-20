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
//
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::api::{ClientSessionId, ServiceId};
use crate::session::data_link::{AdhocWifiCredentials, ConnectionConstraints, WifiInfraSta};
use crate::session::transport::control::ControlSequenceId;
use crate::OptimizationProfile as ApiOptimizationProfile;
use unified_protocol_common::DeviceType;
use up_wire_proto::proto::{
    ControlFrame, OptimizationProfile as ProtoOptimizationProfile, SessionType as ProtoSessionType,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::session) enum Platform {
    Unknown = 0,
    Android = 1,
    Ios = 2,
    Windows = 3,
}

#[derive(Debug, Clone)]
pub(in crate::session) struct DeviceInfoPayload {
    pub(in crate::session) device_model: String,
    pub(in crate::session) device_platform: Platform,
    pub(in crate::session) country_code: String,
    pub(in crate::session) manufacturer: String,
    pub(in crate::session) device_name: String,
    pub(in crate::session) device_form_factor: DeviceType,
    pub(in crate::session) service_information: Vec<u8>,
    pub(in crate::session) session_id: Vec<u8>,
}

#[derive(Debug, Clone)]
pub(in crate::session) struct DeviceInfoRequestPayload {
    pub(in crate::session) device_info: DeviceInfoPayload,
}

#[derive(Debug, Clone)]
pub(in crate::session) enum MediumMigrationRequestPayload {
    WifiDirectNegotiate {
        supported_frequencies: Vec<u32>,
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
pub(in crate::session) struct MediumMigrationAbortPayload {
    pub(in crate::session) sequence_id: ControlSequenceId,
}

#[derive(Debug, Clone)]
pub(in crate::session) struct CloseRequestPayload {
    pub(in crate::session) connection_id: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::session) enum AttestationProfile {
    Unknown = 0,
    Basic = 1,
    Strong = 2,
}

#[derive(Debug, Clone)]
pub(in crate::session) enum AuthenticationRequestPayload {
    InitiatePinCompare { initiator_unsecured_metadata: String },
    ContinuePinCompare { initiator_nonce: Vec<u8> },
    FinishPinCompare { approved: bool },
    AuthenticatePublicKey { chosen_public_key_hash: Vec<u8>, challenge: Vec<u8> },
    Attestation { profile: AttestationProfile, challenge: Vec<u8> },
}

#[derive(Debug, Clone)]
pub(in crate::session) struct SaveDeviceRequestPayload {
    pub(in crate::session) public_key: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::session) enum SessionType {
    SmallMessages = 1,
    HighBandwidth = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::session) enum OptimizationProfile {
    BulkTransfer = 1,
    Streaming = 2,
}

#[derive(Debug, Clone)]
pub(in crate::session) enum ClientSessionRequestPayload {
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

#[derive(Debug)]
pub(in crate::session) enum ControlRequest {
    MediumMigration { sequence_id: ControlSequenceId, request: MediumMigrationRequestPayload },
    MediumMigrationAbort { sequence_id: ControlSequenceId, abort: MediumMigrationAbortPayload },
    DeviceInfo { sequence_id: ControlSequenceId, request: DeviceInfoRequestPayload },
    Close { sequence_id: ControlSequenceId, request: CloseRequestPayload },
    Authentication { sequence_id: ControlSequenceId, request: AuthenticationRequestPayload },
    SaveDevice { sequence_id: ControlSequenceId, request: SaveDeviceRequestPayload },
    ClientSession { sequence_id: ControlSequenceId, request: ClientSessionRequestPayload },
    AdhocServerInfo { sequence_id: ControlSequenceId },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::session) enum ControlRequestType {
    MediumMigration,
    MediumMigrationAbort,
    DeviceInfo,
    Close,
    Authentication,
    SaveDevice,
    ClientSession,
    AdhocServerInfo,
}

impl ControlRequest {
    pub(in crate::session) fn request_type(&self) -> ControlRequestType {
        match self {
            ControlRequest::MediumMigration { .. } => ControlRequestType::MediumMigration,
            ControlRequest::MediumMigrationAbort { .. } => ControlRequestType::MediumMigrationAbort,
            ControlRequest::DeviceInfo { .. } => ControlRequestType::DeviceInfo,
            ControlRequest::Close { .. } => ControlRequestType::Close,
            ControlRequest::Authentication { .. } => ControlRequestType::Authentication,
            ControlRequest::SaveDevice { .. } => ControlRequestType::SaveDevice,
            ControlRequest::ClientSession { .. } => ControlRequestType::ClientSession,
            ControlRequest::AdhocServerInfo { .. } => ControlRequestType::AdhocServerInfo,
        }
    }
}

impl TryFrom<ControlRequest> for ControlFrame {
    type Error = ControlParseError;

    fn try_from(req: ControlRequest) -> Result<Self, Self::Error> {
        let mut frame = ControlFrame::new();
        match req {
            ControlRequest::MediumMigration { sequence_id, request } => {
                frame.set_sequence_id(sequence_id);
                let mut proto_req = up_wire_proto::proto::MediumMigrationRequest::new();
                match request {
                    MediumMigrationRequestPayload::WifiDirectNegotiate {
                        supported_frequencies,
                        prefers_group_owner,
                        connected_ap_frequency,
                    } => {
                        let mut wfd =
                            up_wire_proto::proto::medium_migration_request::WiFiDirect::new();
                        wfd.set_supported_frequencies(
                            supported_frequencies.iter().map(|&f| f as i32),
                        );
                        wfd.set_prefers_group_owner(prefers_group_owner);
                        if let Some(freq) = connected_ap_frequency {
                            wfd.set_connected_ap_frequency(freq as i32);
                        }
                        proto_req.set_wifi_direct(wfd);
                    }
                    MediumMigrationRequestPayload::WifiDirectJoin { credentials } => {
                        let mut wfd =
                            up_wire_proto::proto::medium_migration_request::WiFiDirect::new();
                        if let AdhocWifiCredentials::WifiDirect { ssid, password, frequency } =
                            credentials
                        {
                            let mut go_info = up_wire_proto::proto::WiFiDirectGroupOwnerInfo::new();
                            go_info.set_ssid(ssid.into_bytes());
                            go_info.set_password(password);
                            go_info.set_frequency(frequency as i32);
                            wfd.set_existing_group_owner_info(go_info);
                        }
                        proto_req.set_wifi_direct(wfd);
                    }
                    MediumMigrationRequestPayload::BleFallback { offered_psm, wifi_infra_sta } => {
                        let mut ble =
                            up_wire_proto::proto::medium_migration_request::BluetoothLowEnergy::new(
                            );
                        ble.set_offered_psm(offered_psm as i32);
                        proto_req.set_ble(ble);

                        if let Some(sta) = wifi_infra_sta {
                            let mut lan =
                                up_wire_proto::proto::medium_migration_request::LocalAreaNetwork::new(
                                );
                            let mut sta_info =
                                up_wire_proto::proto::medium_migration_request::WiFiInfraSta::new();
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
            ControlRequest::MediumMigrationAbort { sequence_id, abort } => {
                frame.set_sequence_id(sequence_id);
                let mut proto_abort = up_wire_proto::proto::MediumMigrationAbort::new();
                proto_abort.set_sequence_id(abort.sequence_id);
                frame.set_medium_migration_abort(proto_abort);
            }
            ControlRequest::DeviceInfo { sequence_id, request } => {
                frame.set_sequence_id(sequence_id);
                let mut proto_req = up_wire_proto::proto::DeviceInfoRequest::new();
                let mut info = up_wire_proto::proto::DeviceInfo::new();
                info.set_device_model(request.device_info.device_model);
                info.set_device_platform(match request.device_info.device_platform {
                    Platform::Unknown => up_wire_proto::proto::Platform::Unknown,
                    Platform::Android => up_wire_proto::proto::Platform::Android,
                    Platform::Ios => up_wire_proto::proto::Platform::Ios,
                    Platform::Windows => up_wire_proto::proto::Platform::Windows,
                });
                info.set_country_code(request.device_info.country_code);
                info.set_manufacturer(request.device_info.manufacturer);
                info.set_device_name(request.device_info.device_name);
                info.set_device_form_factor(match request.device_info.device_form_factor {
                    DeviceType::Unknown => up_wire_proto::proto::DeviceType::Unknown,
                    DeviceType::Phone => up_wire_proto::proto::DeviceType::Phone,
                    DeviceType::Tablet => up_wire_proto::proto::DeviceType::Tablet,
                    DeviceType::Laptop => up_wire_proto::proto::DeviceType::Laptop,
                    DeviceType::Desktop => up_wire_proto::proto::DeviceType::Desktop,
                    DeviceType::Tv => up_wire_proto::proto::DeviceType::Tv,
                    DeviceType::Watch => up_wire_proto::proto::DeviceType::Watch,
                    DeviceType::Automotive => up_wire_proto::proto::DeviceType::Automobile,
                    DeviceType::Xr => up_wire_proto::proto::DeviceType::Xr,
                });
                info.set_service_information(request.device_info.service_information);
                info.set_session_id(request.device_info.session_id);
                proto_req.set_device_info(info);
                frame.set_device_info_request(proto_req);
            }
            ControlRequest::Close { sequence_id, request } => {
                frame.set_sequence_id(sequence_id);
                let mut proto_req = up_wire_proto::proto::CloseRequest::new();
                proto_req.set_connection_id(request.connection_id);
                frame.set_close_request(proto_req);
            }
            ControlRequest::Authentication { sequence_id, request } => {
                frame.set_sequence_id(sequence_id);
                let mut proto_req = up_wire_proto::proto::AuthenticationRequest::new();
                match request {
                    AuthenticationRequestPayload::InitiatePinCompare {
                        initiator_unsecured_metadata,
                    } => {
                        let mut sub = up_wire_proto::proto::InitiatePinCompareRequest::new();
                        sub.set_initiator_unsecured_metadata(initiator_unsecured_metadata);
                        proto_req.set_initiate_pin_compare(sub);
                    }
                    AuthenticationRequestPayload::ContinuePinCompare { initiator_nonce } => {
                        let mut sub = up_wire_proto::proto::ContinuePinCompareRequest::new();
                        sub.set_initiator_nonce(initiator_nonce);
                        proto_req.set_continue_pin_compare(sub);
                    }
                    AuthenticationRequestPayload::FinishPinCompare { approved } => {
                        let mut sub = up_wire_proto::proto::FinishPinCompareRequest::new();
                        sub.set_approved(approved);
                        proto_req.set_finish_pin_compare(sub);
                    }
                    AuthenticationRequestPayload::AuthenticatePublicKey {
                        chosen_public_key_hash,
                        challenge,
                    } => {
                        let mut sub = up_wire_proto::proto::AuthenticatePublicKeyRequest::new();
                        sub.set_chosen_public_key_hash(chosen_public_key_hash);
                        sub.set_challenge(challenge);
                        proto_req.set_authenticate_public_key(sub);
                    }
                    AuthenticationRequestPayload::Attestation { profile, challenge } => {
                        let mut sub = up_wire_proto::proto::AttestationRequest::new();
                        sub.set_profile(match profile {
                            AttestationProfile::Unknown => {
                                up_wire_proto::proto::AttestationProfile::Unknown
                            }
                            AttestationProfile::Basic => {
                                up_wire_proto::proto::AttestationProfile::Basic
                            }
                            AttestationProfile::Strong => {
                                up_wire_proto::proto::AttestationProfile::Strong
                            }
                        });
                        sub.set_challenge(challenge);
                        proto_req.set_attestation(sub);
                    }
                }
                frame.set_authentication_request(proto_req);
            }
            ControlRequest::SaveDevice { sequence_id, request } => {
                frame.set_sequence_id(sequence_id);
                let mut proto_req = up_wire_proto::proto::SaveDeviceRequest::new();
                proto_req.set_public_key(request.public_key);
                frame.set_save_device_request(proto_req);
            }
            ControlRequest::ClientSession { sequence_id, request } => {
                frame.set_sequence_id(sequence_id);
                let mut proto_req = up_wire_proto::proto::ClientSessionRequest::new();
                match request {
                    ClientSessionRequestPayload::OpenSession {
                        profile_id,
                        service_id,
                        client_session_id,
                        connection_constraints,
                        session_metadata,
                    } => {
                        let mut sub = up_wire_proto::proto::OpenSessionRequest::new();
                        sub.set_profile_id(profile_id);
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

                        let (session_type, optimization_profile) = match &connection_constraints {
                            ConnectionConstraints::LowBandwidth => (
                                ProtoSessionType::SmallMessages,
                                ProtoOptimizationProfile::Unspecified,
                            ),
                            ConnectionConstraints::HighBandwidth {
                                optimization_profile, ..
                            } => (
                                ProtoSessionType::HighBandwidth,
                                match optimization_profile {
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
                            ),
                        };
                        sub.set_session_type(session_type);
                        sub.set_optimization_profile(optimization_profile);
                        sub.set_session_metadata(session_metadata);
                        proto_req.set_open_session(sub);
                    }
                    ClientSessionRequestPayload::CloseSession { client_session_id } => {
                        let mut sub = up_wire_proto::proto::CloseSessionRequest::new();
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
            ControlRequest::AdhocServerInfo { sequence_id } => {
                frame.set_sequence_id(sequence_id);
                frame.set_adhoc_server_info_request(
                    up_wire_proto::proto::AdhocServerInfoRequest::new(),
                );
            }
        }
        Ok(frame)
    }
}

#[derive(Debug, thiserror::Error)]
pub(in crate::session) enum ControlParseError {
    #[error("Missing field: {0}")]
    MissingField(String),
    #[error("Invalid value: {0}")]
    InvalidValue(String),
}

impl TryFrom<ControlFrame> for ControlRequest {
    type Error = ControlParseError;

    fn try_from(frame: ControlFrame) -> Result<Self, Self::Error> {
        let seq_id = frame.sequence_id();

        if frame.has_medium_migration_request() {
            let req = frame.medium_migration_request();
            let payload = if req.has_wifi_direct() {
                let wfd = req.wifi_direct();
                if wfd.has_existing_group_owner_info() {
                    let go_info = wfd.existing_group_owner_info();
                    let ssid = String::from_utf8_lossy(go_info.ssid()).to_string();
                    let credentials = AdhocWifiCredentials::WifiDirect {
                        ssid,
                        password: go_info.password().to_string(),
                        frequency: go_info.frequency() as u32,
                    };
                    MediumMigrationRequestPayload::WifiDirectJoin { credentials }
                } else {
                    let connected_ap_freq = wfd.connected_ap_frequency();
                    let connected_ap_frequency =
                        if connected_ap_freq > 0 { Some(connected_ap_freq as u32) } else { None };
                    MediumMigrationRequestPayload::WifiDirectNegotiate {
                        supported_frequencies: wfd
                            .supported_frequencies()
                            .into_iter()
                            .map(|f| f as u32)
                            .collect(),
                        prefers_group_owner: wfd.prefers_group_owner(),
                        connected_ap_frequency,
                    }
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
                MediumMigrationRequestPayload::BleFallback { offered_psm, wifi_infra_sta }
            } else {
                return Err(ControlParseError::InvalidValue(
                    "MediumMigrationRequest must have either wifi_direct or ble".to_string(),
                ));
            };

            Ok(ControlRequest::MediumMigration { sequence_id: seq_id, request: payload })
        } else if frame.has_medium_migration_abort() {
            let abort = frame.medium_migration_abort();
            Ok(ControlRequest::MediumMigrationAbort {
                sequence_id: seq_id,
                abort: MediumMigrationAbortPayload { sequence_id: abort.sequence_id() },
            })
        } else if frame.has_device_info_request() {
            let req = frame.device_info_request();
            if !req.has_device_info() {
                return Err(ControlParseError::MissingField("device_info".to_string()));
            }
            let info = req.device_info();
            let platform = match info.device_platform() {
                up_wire_proto::proto::Platform::Unknown => Platform::Unknown,
                up_wire_proto::proto::Platform::Android => Platform::Android,
                up_wire_proto::proto::Platform::Ios => Platform::Ios,
                up_wire_proto::proto::Platform::Windows => Platform::Windows,
                _ => Platform::Unknown,
            };
            let form_factor = match info.device_form_factor() {
                up_wire_proto::proto::DeviceType::Unknown => DeviceType::Unknown,
                up_wire_proto::proto::DeviceType::Phone => DeviceType::Phone,
                up_wire_proto::proto::DeviceType::Tablet => DeviceType::Tablet,
                up_wire_proto::proto::DeviceType::Laptop => DeviceType::Laptop,
                up_wire_proto::proto::DeviceType::Desktop => DeviceType::Desktop,
                up_wire_proto::proto::DeviceType::Tv => DeviceType::Tv,
                up_wire_proto::proto::DeviceType::Watch => DeviceType::Watch,
                up_wire_proto::proto::DeviceType::Automobile => DeviceType::Automotive,
                up_wire_proto::proto::DeviceType::Xr => DeviceType::Xr,
                _ => DeviceType::Unknown,
            };

            Ok(ControlRequest::DeviceInfo {
                sequence_id: seq_id,
                request: DeviceInfoRequestPayload {
                    device_info: DeviceInfoPayload {
                        device_model: info.device_model().to_string(),
                        device_platform: platform,
                        country_code: info.country_code().to_string(),
                        manufacturer: info.manufacturer().to_string(),
                        device_name: info.device_name().to_string(),
                        device_form_factor: form_factor,
                        service_information: info.service_information().to_vec(),
                        session_id: info.session_id().to_vec(),
                    },
                },
            })
        } else if frame.has_close_request() {
            let req = frame.close_request();
            Ok(ControlRequest::Close {
                sequence_id: seq_id,
                request: CloseRequestPayload { connection_id: req.connection_id().to_vec() },
            })
        } else if frame.has_authentication_request() {
            let req = frame.authentication_request();
            let payload = if req.has_initiate_pin_compare() {
                AuthenticationRequestPayload::InitiatePinCompare {
                    initiator_unsecured_metadata: req
                        .initiate_pin_compare()
                        .initiator_unsecured_metadata()
                        .to_string(),
                }
            } else if req.has_continue_pin_compare() {
                AuthenticationRequestPayload::ContinuePinCompare {
                    initiator_nonce: req.continue_pin_compare().initiator_nonce().to_vec(),
                }
            } else if req.has_authenticate_public_key() {
                AuthenticationRequestPayload::AuthenticatePublicKey {
                    chosen_public_key_hash: req
                        .authenticate_public_key()
                        .chosen_public_key_hash()
                        .to_vec(),
                    challenge: req.authenticate_public_key().challenge().to_vec(),
                }
            } else if req.has_attestation() {
                let att = req.attestation();
                let profile = match att.profile() {
                    up_wire_proto::proto::AttestationProfile::Unknown => {
                        AttestationProfile::Unknown
                    }
                    up_wire_proto::proto::AttestationProfile::Basic => AttestationProfile::Basic,
                    up_wire_proto::proto::AttestationProfile::Strong => AttestationProfile::Strong,
                    _ => AttestationProfile::Unknown,
                };
                AuthenticationRequestPayload::Attestation {
                    profile,
                    challenge: att.challenge().to_vec(),
                }
            } else if req.has_finish_pin_compare() {
                AuthenticationRequestPayload::FinishPinCompare {
                    approved: req.finish_pin_compare().approved(),
                }
            } else {
                return Err(ControlParseError::InvalidValue(
                    "AuthenticationRequest payload is not set".to_string(),
                ));
            };

            Ok(ControlRequest::Authentication { sequence_id: seq_id, request: payload })
        } else if frame.has_save_device_request() {
            let req = frame.save_device_request();
            Ok(ControlRequest::SaveDevice {
                sequence_id: seq_id,
                request: SaveDeviceRequestPayload { public_key: req.public_key().to_vec() },
            })
        } else if frame.has_client_session_request() {
            let req = frame.client_session_request();
            let payload = if req.has_open_session() {
                let open = req.open_session();
                ClientSessionRequestPayload::OpenSession {
                    profile_id: open.profile_id(),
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
                    connection_constraints: match open.session_type() {
                        ProtoSessionType::HighBandwidth => ConnectionConstraints::HighBandwidth {
                            optimization_profile: match open.optimization_profile() {
                                ProtoOptimizationProfile::BulkTransfer => {
                                    ApiOptimizationProfile::BulkTransfer
                                }
                                ProtoOptimizationProfile::Streaming => {
                                    ApiOptimizationProfile::AudioVideoStreaming
                                }
                                _ => {
                                    return Err(ControlParseError::InvalidValue(
                                            "OptimizationProfile cannot be Unspecified for HighBandwidth".to_string(),
                                        ));
                                }
                            },
                            expect_concurrent_sessions: false,
                        },
                        ProtoSessionType::SmallMessages => ConnectionConstraints::LowBandwidth,
                        _ => {
                            return Err(ControlParseError::InvalidValue(
                                "SessionType cannot be Unspecified".to_string(),
                            ));
                        }
                    },
                    session_metadata: open.session_metadata().to_string(),
                }
            } else if req.has_close_session() {
                ClientSessionRequestPayload::CloseSession {
                    client_session_id: ClientSessionId(hex::encode(
                        req.close_session().client_session_id().to_le_bytes(),
                    )),
                }
            } else {
                return Err(ControlParseError::InvalidValue(
                    "ClientSessionRequest payload not set".to_string(),
                ));
            };
            Ok(ControlRequest::ClientSession { sequence_id: seq_id, request: payload })
        } else if frame.has_adhoc_server_info_request() {
            Ok(ControlRequest::AdhocServerInfo { sequence_id: seq_id })
        } else {
            Err(ControlParseError::InvalidValue("ControlFrame is not a request".to_string()))
        }
    }
}
