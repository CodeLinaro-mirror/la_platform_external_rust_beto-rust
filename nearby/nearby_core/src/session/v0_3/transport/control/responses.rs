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

use super::ControlSequenceId;
use crate::medium::adhoc_network::AdhocWifiCredentials;
use crate::session::v0_3::transport::control::requests::{
    BroadcastInfoPayload, ControlParseError, ControlRequestType, PathInfoPayload,
    VersionInfoPayload,
};
use up_wire_proto::proto::v0_3::{ControlFrame, SavedDeviceRecordInfo};

#[derive(Debug, Clone)]
pub(crate) enum MediumMigrationResponsePayload {
    WifiDirect { credentials: AdhocWifiCredentials, is_responder_group_owner: bool },
    Ble { psm: u16 },
    NoneAvailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BroadcastResponsePayload {
    pub(crate) broadcast_info: Vec<BroadcastInfoPayload>,
}

#[derive(Debug, Clone)]
pub(crate) struct CloseResponsePayload;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InitiatePinCompareResponsePayload {
    pub(crate) responder_unsecured_metadata: String,
    pub(crate) responder_nonce_commitment: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContinuePinCompareResponsePayload {
    pub(crate) responder_nonce: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfirmPinCompareResponsePayload;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuthenticatePublicKeyResponsePayload {
    pub(crate) challenge_signature: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttestationResponsePayload {
    pub(crate) certified_claims: Vec<u8>,
    pub(crate) local_app_ids: Vec<String>,
    pub(crate) challenge_signature: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetupIntegrityResponsePayload {
    pub(crate) responder_mac: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct AuthenticationResponsePayload {
    pub(crate) initiate_pin_compare: Option<InitiatePinCompareResponsePayload>,
    pub(crate) continue_pin_compare: Option<ContinuePinCompareResponsePayload>,
    pub(crate) confirm_pin_compare: Option<ConfirmPinCompareResponsePayload>,
    pub(crate) authenticate_public_key: Option<AuthenticatePublicKeyResponsePayload>,
    pub(crate) attestation: Option<AttestationResponsePayload>,
    pub(crate) setup_integrity: Option<SetupIntegrityResponsePayload>,
}

#[derive(Debug, Clone)]
pub(crate) struct SaveDeviceResponsePayload {
    pub(crate) sdr_info: Option<SavedDeviceRecordInfo>,
}

#[derive(Debug, Clone)]
pub(crate) enum ClientSessionResponsePayload {
    OpenSession { session_metadata: String },
    CloseSession,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VersionResponsePayload {
    pub(crate) selected_version: VersionInfoPayload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PathResponsePayload {
    pub(crate) path_info: Vec<PathInfoPayload>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorCode {
    Unspecified = 0,
    InvalidRequest = 1,
    NotAllowed = 2,
    OutOfMemory = 3,
}

#[derive(Debug, Clone)]
pub(crate) struct ErrorResponsePayload {
    pub(crate) error_code: ErrorCode,
}

#[derive(Debug, Clone)]
pub(crate) enum ControlResponsePayload {
    MediumMigration(MediumMigrationResponsePayload),
    Broadcast(BroadcastResponsePayload),
    Close(CloseResponsePayload),
    Authentication(AuthenticationResponsePayload),
    SaveDevice(SaveDeviceResponsePayload),
    ClientSession(ClientSessionResponsePayload),
    Version(VersionResponsePayload),
    Path(PathResponsePayload),
    Error(ErrorResponsePayload),
}

#[derive(Debug, Clone)]
pub(crate) struct ControlResponse {
    pub sequence_id: ControlSequenceId,
    pub payload: ControlResponsePayload,
}

impl ControlResponse {
    pub(crate) fn new(sequence_id: ControlSequenceId, payload: ControlResponsePayload) -> Self {
        Self { sequence_id, payload }
    }

    pub(crate) fn matches_request_type(&self, req_type: ControlRequestType) -> bool {
        self.payload.matches_request_type(req_type)
    }
}

impl ControlResponsePayload {
    pub(crate) fn matches_request_type(&self, req_type: ControlRequestType) -> bool {
        match self {
            ControlResponsePayload::MediumMigration(_) => {
                matches!(
                    req_type,
                    ControlRequestType::MediumMigration | ControlRequestType::MediumMigrationAbort
                )
            }
            ControlResponsePayload::Broadcast(_) => req_type == ControlRequestType::Broadcast,
            ControlResponsePayload::Close(_) => req_type == ControlRequestType::Close,
            ControlResponsePayload::Authentication(_) => {
                req_type == ControlRequestType::Authentication
            }
            ControlResponsePayload::SaveDevice(_) => req_type == ControlRequestType::SaveDevice,
            ControlResponsePayload::ClientSession(_) => {
                req_type == ControlRequestType::ClientSession
            }
            ControlResponsePayload::Version(_) => req_type == ControlRequestType::Version,
            ControlResponsePayload::Path(_) => req_type == ControlRequestType::Path,
            ControlResponsePayload::Error(_) => true,
        }
    }
}

impl From<ControlResponse> for ControlFrame {
    fn from(resp: ControlResponse) -> Self {
        let mut frame = ControlFrame::new();
        frame.set_sequence_id(resp.sequence_id);
        match resp.payload {
            ControlResponsePayload::MediumMigration(payload) => {
                let mut proto_resp = up_wire_proto::proto::v0_3::MediumMigrationResponse::new();
                match payload {
                    MediumMigrationResponsePayload::WifiDirect {
                        credentials,
                        is_responder_group_owner,
                    } => {
                        let mut wfd =
                            up_wire_proto::proto::v0_3::medium_migration_response::WiFiDirect::new(
                            );
                        wfd.set_initiator_as_group_owner(!is_responder_group_owner);
                        if let AdhocWifiCredentials::WifiDirect { ssid, password, frequency } =
                            credentials
                        {
                            let mut go_info =
                                up_wire_proto::proto::v0_3::WiFiDirectGroupOwnerInfo::new();
                            go_info.set_ssid(ssid.into_bytes());
                            go_info.set_password(password);
                            go_info.set_frequency(frequency as i32);
                            wfd.set_group_owner_info(go_info);
                        }
                        proto_resp.set_wifi_direct(wfd);
                    }
                    MediumMigrationResponsePayload::Ble { psm } => {
                        let mut ble =
                            up_wire_proto::proto::v0_3::medium_migration_response::BluetoothLowEnergy::new(
                            );
                        ble.set_psm(psm as i32);
                        proto_resp.set_ble(ble);
                    }
                    MediumMigrationResponsePayload::NoneAvailable => {
                        let none =
                            up_wire_proto::proto::v0_3::medium_migration_response::NoneAvailable::new();
                        proto_resp.set_none_available(none);
                    }
                }
                frame.set_medium_migration_response(proto_resp);
            }
            ControlResponsePayload::Broadcast(payload) => {
                let mut proto_resp = up_wire_proto::proto::v0_3::BroadcastResponse::new();
                for info_payload in payload.broadcast_info {
                    let mut info = up_wire_proto::proto::v0_3::BroadcastInfo::new();
                    info.set_profile_id(info_payload.profile_id);
                    info.set_broadcast_payload(info_payload.broadcast_payload);
                    proto_resp.broadcast_info_mut().push(info);
                }
                frame.set_broadcast_response(proto_resp);
            }
            ControlResponsePayload::Close(_payload) => {
                let proto_resp = up_wire_proto::proto::v0_3::CloseResponse::new();
                frame.set_close_response(proto_resp);
            }
            ControlResponsePayload::Authentication(payload) => {
                let mut proto_resp = up_wire_proto::proto::v0_3::AuthenticationResponse::new();
                if let Some(init) = payload.initiate_pin_compare {
                    let mut sub = up_wire_proto::proto::v0_3::InitiatePinCompareResponse::new();
                    sub.set_responder_unsecured_metadata(
                        init.responder_unsecured_metadata.into_bytes(),
                    );
                    sub.set_responder_nonce_commitment(init.responder_nonce_commitment);
                    proto_resp.set_initiate_pin_compare(sub);
                }
                if let Some(cont) = payload.continue_pin_compare {
                    let mut sub = up_wire_proto::proto::v0_3::ContinuePinCompareResponse::new();
                    sub.set_responder_nonce(cont.responder_nonce);
                    proto_resp.set_continue_pin_compare(sub);
                }
                if let Some(_fin) = payload.confirm_pin_compare {
                    let sub = up_wire_proto::proto::v0_3::ConfirmPinCompareResponse::new();
                    proto_resp.set_confirm_pin_compare(sub);
                }
                if let Some(auth_key) = payload.authenticate_public_key {
                    let mut sub = up_wire_proto::proto::v0_3::AuthenticatePublicKeyResponse::new();
                    sub.set_challenge_signature(auth_key.challenge_signature);
                    proto_resp.set_authenticate_public_key(sub);
                }
                if let Some(att) = payload.attestation {
                    let mut sub = up_wire_proto::proto::v0_3::AttestationResponse::new();
                    sub.set_certified_claims(att.certified_claims);
                    sub.local_app_ids_mut().extend(att.local_app_ids);
                    sub.set_challenge_signature(att.challenge_signature);
                    proto_resp.set_attestation(sub);
                }
                if let Some(mac) = payload.setup_integrity {
                    let mut sub = up_wire_proto::proto::v0_3::SetupProtocolIntegrityResponse::new();
                    sub.set_responder_mac(mac.responder_mac);
                    proto_resp.set_setup_integrity(sub);
                }
                frame.set_authentication_response(proto_resp);
            }
            ControlResponsePayload::SaveDevice(payload) => {
                let mut proto_resp = up_wire_proto::proto::v0_3::SaveDeviceResponse::new();
                if let Some(sdr_info) = payload.sdr_info {
                    proto_resp.set_sdr_info(sdr_info);
                }
                frame.set_save_device_response(proto_resp);
            }
            ControlResponsePayload::ClientSession(payload) => {
                let mut proto_resp = up_wire_proto::proto::v0_3::ClientSessionResponse::new();
                match payload {
                    ClientSessionResponsePayload::OpenSession { session_metadata } => {
                        let mut sub = up_wire_proto::proto::v0_3::OpenSessionResponse::new();
                        sub.set_session_metadata(session_metadata.into_bytes());
                        proto_resp.set_open_session(sub);
                    }
                    ClientSessionResponsePayload::CloseSession => {
                        let sub = up_wire_proto::proto::v0_3::CloseSessionResponse::new();
                        proto_resp.set_close_session(sub);
                    }
                }
                frame.set_client_session_response(proto_resp);
            }
            ControlResponsePayload::Version(payload) => {
                let mut proto_resp = up_wire_proto::proto::v0_3::VersionResponse::new();
                let mut info = up_wire_proto::proto::v0_3::VersionInfo::new();
                info.set_version(payload.selected_version.version);
                info.set_flags(payload.selected_version.flags);
                proto_resp.set_selected_version(info);
                frame.set_version_response(proto_resp);
            }
            ControlResponsePayload::Path(payload) => {
                let mut proto_resp = up_wire_proto::proto::v0_3::PathResponse::new();
                for path_info in payload.path_info {
                    let mut info = up_wire_proto::proto::v0_3::PathInfo::new();
                    info.set_profile_id(path_info.profile_id);
                    info.set_connection_id(path_info.connection_id);
                    info.set_ip_address(path_info.ip_address);
                    info.set_quic_client_port_number(path_info.quic_client_port_number);
                    info.set_quic_server_port_number(path_info.quic_server_port_number);
                    proto_resp.path_info_mut().push(info);
                }
                frame.set_path_response(proto_resp);
            }
            ControlResponsePayload::Error(payload) => {
                let mut proto_resp = up_wire_proto::proto::v0_3::ErrorResponse::new();
                proto_resp.set_error_code(match payload.error_code {
                    ErrorCode::Unspecified => up_wire_proto::proto::v0_3::ErrorCode::Unspecified,
                    ErrorCode::InvalidRequest => {
                        up_wire_proto::proto::v0_3::ErrorCode::InvalidRequest
                    }
                    ErrorCode::NotAllowed => up_wire_proto::proto::v0_3::ErrorCode::NotAllowed,
                    ErrorCode::OutOfMemory => up_wire_proto::proto::v0_3::ErrorCode::OutOfMemory,
                });
                frame.set_error_response(proto_resp);
            }
        }
        frame
    }
}

impl TryFrom<ControlFrame> for ControlResponse {
    type Error = ControlParseError;

    fn try_from(frame: ControlFrame) -> Result<Self, ControlParseError> {
        let sequence_id = frame.sequence_id();

        let payload = if frame.has_medium_migration_response() {
            let resp = frame.medium_migration_response();
            if resp.has_wifi_direct() {
                let wfd = resp.wifi_direct();
                let credentials = if wfd.has_group_owner_info() {
                    let go_info = wfd.group_owner_info();
                    let ssid = String::from_utf8_lossy(go_info.ssid()).to_string();
                    AdhocWifiCredentials::WifiDirect {
                        ssid,
                        password: go_info.password().to_string(),
                        frequency: go_info.frequency() as u32,
                    }
                } else {
                    return Err(ControlParseError::MissingField("group_owner_info".to_string()));
                };
                ControlResponsePayload::MediumMigration(
                    MediumMigrationResponsePayload::WifiDirect {
                        credentials,
                        is_responder_group_owner: !wfd.initiator_as_group_owner(),
                    },
                )
            } else if resp.has_ble() {
                let ble = resp.ble();
                let psm = u16::try_from(ble.psm()).map_err(|_| {
                    ControlParseError::InvalidValue(format!("Invalid PSM: {}", ble.psm()))
                })?;
                ControlResponsePayload::MediumMigration(MediumMigrationResponsePayload::Ble { psm })
            } else if resp.has_none_available() {
                ControlResponsePayload::MediumMigration(
                    MediumMigrationResponsePayload::NoneAvailable,
                )
            } else {
                return Err(ControlParseError::InvalidValue(
                    "MediumMigrationResponse chosen_medium not recognized".to_string(),
                ));
            }
        } else if frame.has_broadcast_response() {
            let resp = frame.broadcast_response();
            let broadcast_info = resp
                .broadcast_info()
                .iter()
                .map(|info| BroadcastInfoPayload {
                    profile_id: info.profile_id(),
                    broadcast_payload: info.broadcast_payload().to_vec(),
                })
                .collect();
            ControlResponsePayload::Broadcast(BroadcastResponsePayload { broadcast_info })
        } else if frame.has_close_response() {
            ControlResponsePayload::Close(CloseResponsePayload)
        } else if frame.has_authentication_response() {
            let resp = frame.authentication_response();
            let initiate_pin_compare = if resp.has_initiate_pin_compare() {
                let sub = resp.initiate_pin_compare();
                Some(InitiatePinCompareResponsePayload {
                    responder_unsecured_metadata: String::from_utf8_lossy(
                        sub.responder_unsecured_metadata(),
                    )
                    .to_string(),
                    responder_nonce_commitment: sub.responder_nonce_commitment().to_vec(),
                })
            } else {
                None
            };
            let continue_pin_compare = if resp.has_continue_pin_compare() {
                let sub = resp.continue_pin_compare();
                Some(ContinuePinCompareResponsePayload {
                    responder_nonce: sub.responder_nonce().to_vec(),
                })
            } else {
                None
            };
            let confirm_pin_compare = if resp.has_confirm_pin_compare() {
                Some(ConfirmPinCompareResponsePayload)
            } else {
                None
            };
            let authenticate_public_key = if resp.has_authenticate_public_key() {
                let sub = resp.authenticate_public_key();
                Some(AuthenticatePublicKeyResponsePayload {
                    challenge_signature: sub.challenge_signature().to_vec(),
                })
            } else {
                None
            };
            let attestation = if resp.has_attestation() {
                let sub = resp.attestation();
                Some(AttestationResponsePayload {
                    certified_claims: sub.certified_claims().to_vec(),
                    local_app_ids: sub.local_app_ids().iter().map(|s| s.to_string()).collect(),
                    challenge_signature: sub.challenge_signature().to_vec(),
                })
            } else {
                None
            };
            let setup_integrity = if resp.has_setup_integrity() {
                let sub = resp.setup_integrity();
                Some(SetupIntegrityResponsePayload { responder_mac: sub.responder_mac().to_vec() })
            } else {
                None
            };

            ControlResponsePayload::Authentication(AuthenticationResponsePayload {
                initiate_pin_compare,
                continue_pin_compare,
                confirm_pin_compare,
                authenticate_public_key,
                attestation,
                setup_integrity,
            })
        } else if frame.has_save_device_response() {
            let resp = frame.save_device_response();
            let sdr_info =
                if resp.has_sdr_info() { Some(resp.sdr_info().to_owned()) } else { None };
            ControlResponsePayload::SaveDevice(SaveDeviceResponsePayload { sdr_info })
        } else if frame.has_client_session_response() {
            let resp = frame.client_session_response();
            if resp.has_open_session() {
                ControlResponsePayload::ClientSession(ClientSessionResponsePayload::OpenSession {
                    session_metadata: String::from_utf8_lossy(
                        resp.open_session().session_metadata(),
                    )
                    .to_string(),
                })
            } else if resp.has_close_session() {
                ControlResponsePayload::ClientSession(ClientSessionResponsePayload::CloseSession)
            } else {
                return Err(ControlParseError::InvalidValue(
                    "ClientSessionResponse payload not set".to_string(),
                ));
            }
        } else if frame.has_version_response() {
            let resp = frame.version_response();
            let selected_version = if resp.has_selected_version() {
                let info = resp.selected_version();
                VersionInfoPayload { version: info.version(), flags: info.flags() }
            } else {
                return Err(ControlParseError::MissingField("selected_version".to_string()));
            };
            ControlResponsePayload::Version(VersionResponsePayload { selected_version })
        } else if frame.has_path_response() {
            let resp = frame.path_response();
            let path_info = resp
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
            ControlResponsePayload::Path(PathResponsePayload { path_info })
        } else if frame.has_error_response() {
            let resp = frame.error_response();
            let error_code = match resp.error_code() {
                up_wire_proto::proto::v0_3::ErrorCode::Unspecified => ErrorCode::Unspecified,
                up_wire_proto::proto::v0_3::ErrorCode::InvalidRequest => ErrorCode::InvalidRequest,
                up_wire_proto::proto::v0_3::ErrorCode::NotAllowed => ErrorCode::NotAllowed,
                up_wire_proto::proto::v0_3::ErrorCode::OutOfMemory => ErrorCode::OutOfMemory,
                _ => ErrorCode::Unspecified,
            };
            ControlResponsePayload::Error(ErrorResponsePayload { error_code })
        } else {
            return Err(ControlParseError::InvalidValue(
                "ControlFrame is not a response".to_string(),
            ));
        };

        Ok(ControlResponse { sequence_id, payload })
    }
}
