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

use crate::session::data_link::AdhocWifiCredentials;
use crate::session::transport::control::requests::{
    ControlParseError, ControlRequestType, DeviceInfoPayload, Platform,
};
use crate::session::transport::control::ControlSequenceId;
use unified_protocol_common::DeviceType;
use up_wire_proto::proto::ControlFrame;

#[derive(Debug, Clone)]
pub(in crate::session) enum MediumMigrationResponsePayload {
    WifiDirect { credentials: AdhocWifiCredentials, is_responder_group_owner: bool },
    Ble { psm: u16, temp_session_id: Vec<u8> },
    AdhocServerInfo { ip_address: std::net::IpAddr, port: u16 },
    NoneAvailable,
}

#[derive(Debug, Clone)]
pub(in crate::session) struct DeviceInfoResponsePayload {
    pub(in crate::session) device_info: DeviceInfoPayload,
}

#[derive(Debug, Clone)]
pub(in crate::session) struct CloseResponsePayload;

#[derive(Debug, Clone)]
pub(in crate::session) enum AuthenticationResponsePayload {
    InitiatePinCompare {
        responder_unsecured_metadata: String,
        responder_nonce_commitment: Vec<u8>,
    },
    ContinuePinCompare {
        responder_nonce: Vec<u8>,
    },
    FinishPinCompare {
        approved: bool,
    },
    AuthenticatePublicKey {
        challenge_signature: Vec<u8>,
    },
    Attestation {
        certified_claims: Vec<u8>,
        local_app_ids: Vec<String>,
        challenge_signature: Vec<u8>,
    },
}

#[derive(Debug, Clone)]
pub(in crate::session) struct SaveDeviceResponsePayload {
    pub(in crate::session) public_key: Vec<u8>,
}

#[derive(Debug, Clone)]
pub(in crate::session) enum ClientSessionResponsePayload {
    OpenSession { session_metadata: String },
    CloseSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::session) enum ErrorCode {
    Unspecified = 0,
    InvalidRequest = 1,
    NotAllowed = 2,
    OutOfMemory = 3,
}

#[derive(Debug, Clone)]
pub(in crate::session) struct ErrorResponsePayload {
    pub(in crate::session) error_code: ErrorCode,
}

#[derive(Debug, Clone)]
pub(in crate::session) enum ControlResponse {
    MediumMigration(MediumMigrationResponsePayload),
    DeviceInfo(DeviceInfoResponsePayload),
    Close(CloseResponsePayload),
    Authentication(AuthenticationResponsePayload),
    SaveDevice(SaveDeviceResponsePayload),
    ClientSession(ClientSessionResponsePayload),
    Error(ErrorResponsePayload),
}

impl ControlResponse {
    pub(in crate::session) fn matches_request_type(&self, req_type: ControlRequestType) -> bool {
        match self {
            ControlResponse::MediumMigration(_) => {
                matches!(
                    req_type,
                    ControlRequestType::MediumMigration
                        | ControlRequestType::MediumMigrationAbort
                        | ControlRequestType::AdhocServerInfo
                )
            }
            ControlResponse::DeviceInfo(_) => req_type == ControlRequestType::DeviceInfo,
            ControlResponse::Close(_) => req_type == ControlRequestType::Close,
            ControlResponse::Authentication(_) => req_type == ControlRequestType::Authentication,
            ControlResponse::SaveDevice(_) => req_type == ControlRequestType::SaveDevice,
            ControlResponse::ClientSession(_) => req_type == ControlRequestType::ClientSession,
            ControlResponse::Error(_) => true,
        }
    }
}

impl From<ControlResponse> for ControlFrame {
    fn from(resp: ControlResponse) -> Self {
        let mut frame = ControlFrame::new();
        match resp {
            ControlResponse::MediumMigration(payload) => {
                let mut proto_resp = up_wire_proto::proto::MediumMigrationResponse::new();
                match payload {
                    MediumMigrationResponsePayload::WifiDirect {
                        credentials,
                        is_responder_group_owner,
                    } => {
                        let mut wfd =
                            up_wire_proto::proto::medium_migration_response::WiFiDirect::new();
                        wfd.set_is_responder_group_owner(is_responder_group_owner);
                        if let AdhocWifiCredentials::WifiDirect { ssid, password, frequency } =
                            credentials
                        {
                            let mut go_info = up_wire_proto::proto::WiFiDirectGroupOwnerInfo::new();
                            go_info.set_ssid(ssid.into_bytes());
                            go_info.set_password(password);
                            go_info.set_frequency(frequency as i32);
                            wfd.set_group_owner_info(go_info);
                        }
                        proto_resp.set_wifi_direct(wfd);
                    }
                    MediumMigrationResponsePayload::Ble { psm, temp_session_id } => {
                        let mut ble =
                            up_wire_proto::proto::medium_migration_response::BluetoothLowEnergy::new(
                            );
                        ble.set_psm(psm as i32);
                        ble.set_temp_session_id(temp_session_id);
                        proto_resp.set_ble(ble);
                    }
                    MediumMigrationResponsePayload::AdhocServerInfo { ip_address, port } => {
                        let mut info =
                            up_wire_proto::proto::medium_migration_response::AdhocServerInfo::new();
                        info.set_ip_address(ip_address.to_string());
                        info.set_port(port as i32);
                        proto_resp.set_adhoc_server_info(info);
                    }
                    MediumMigrationResponsePayload::NoneAvailable => {
                        let none =
                            up_wire_proto::proto::medium_migration_response::NoneAvailable::new();
                        proto_resp.set_none_available(none);
                    }
                }
                frame.set_medium_migration_response(proto_resp);
            }
            ControlResponse::DeviceInfo(payload) => {
                let mut proto_resp = up_wire_proto::proto::DeviceInfoResponse::new();
                let mut info = up_wire_proto::proto::DeviceInfo::new();
                info.set_device_model(payload.device_info.device_model);
                info.set_device_platform(match payload.device_info.device_platform {
                    Platform::Unknown => up_wire_proto::proto::Platform::Unknown,
                    Platform::Android => up_wire_proto::proto::Platform::Android,
                    Platform::Ios => up_wire_proto::proto::Platform::Ios,
                    Platform::Windows => up_wire_proto::proto::Platform::Windows,
                });
                info.set_country_code(payload.device_info.country_code);
                info.set_manufacturer(payload.device_info.manufacturer);
                info.set_device_name(payload.device_info.device_name);
                info.set_device_form_factor(match payload.device_info.device_form_factor {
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
                info.set_service_information(payload.device_info.service_information);
                info.set_session_id(payload.device_info.session_id);
                proto_resp.set_device_info(info);
                frame.set_device_info_response(proto_resp);
            }
            ControlResponse::Close(_payload) => {
                let proto_resp = up_wire_proto::proto::CloseResponse::new();
                frame.set_close_response(proto_resp);
            }
            ControlResponse::Authentication(payload) => {
                let mut proto_resp = up_wire_proto::proto::AuthenticationResponse::new();
                match payload {
                    AuthenticationResponsePayload::InitiatePinCompare {
                        responder_unsecured_metadata,
                        responder_nonce_commitment,
                    } => {
                        let mut sub = up_wire_proto::proto::InitiatePinCompareResponse::new();
                        sub.set_responder_unsecured_metadata(responder_unsecured_metadata);
                        sub.set_responder_nonce_commitment(responder_nonce_commitment);
                        proto_resp.set_initiate_pin_compare(sub);
                    }
                    AuthenticationResponsePayload::ContinuePinCompare { responder_nonce } => {
                        let mut sub = up_wire_proto::proto::ContinuePinCompareResponse::new();
                        sub.set_responder_nonce(responder_nonce);
                        proto_resp.set_continue_pin_compare(sub);
                    }
                    AuthenticationResponsePayload::FinishPinCompare { approved } => {
                        let mut sub = up_wire_proto::proto::FinishPinCompareResponse::new();
                        sub.set_approved(approved);
                        proto_resp.set_finish_pin_compare(sub);
                    }
                    AuthenticationResponsePayload::AuthenticatePublicKey {
                        challenge_signature,
                    } => {
                        let mut sub = up_wire_proto::proto::AuthenticatePublicKeyResponse::new();
                        sub.set_challenge_signature(challenge_signature);
                        proto_resp.set_authenticate_public_key(sub);
                    }
                    AuthenticationResponsePayload::Attestation {
                        certified_claims,
                        local_app_ids,
                        challenge_signature,
                    } => {
                        let mut sub = up_wire_proto::proto::AttestationResponse::new();
                        sub.set_certified_claims(certified_claims);
                        sub.local_app_ids_mut().extend(local_app_ids);
                        sub.set_challenge_signature(challenge_signature);
                        proto_resp.set_attestation(sub);
                    }
                }
                frame.set_authentication_response(proto_resp);
            }
            ControlResponse::SaveDevice(payload) => {
                let mut proto_resp = up_wire_proto::proto::SaveDeviceResponse::new();
                proto_resp.set_public_key(payload.public_key);
                frame.set_save_device_response(proto_resp);
            }
            ControlResponse::ClientSession(payload) => {
                let mut proto_resp = up_wire_proto::proto::ClientSessionResponse::new();
                match payload {
                    ClientSessionResponsePayload::OpenSession { session_metadata } => {
                        let mut sub = up_wire_proto::proto::OpenSessionResponse::new();
                        sub.set_session_metadata(session_metadata);
                        proto_resp.set_open_session(sub);
                    }
                    ClientSessionResponsePayload::CloseSession => {
                        let sub = up_wire_proto::proto::CloseSessionResponse::new();
                        proto_resp.set_close_session(sub);
                    }
                }
                frame.set_client_session_response(proto_resp);
            }
            ControlResponse::Error(payload) => {
                let mut proto_resp = up_wire_proto::proto::ErrorResponse::new();
                proto_resp.set_error_code(match payload.error_code {
                    ErrorCode::Unspecified => up_wire_proto::proto::ErrorCode::Unspecified,
                    ErrorCode::InvalidRequest => up_wire_proto::proto::ErrorCode::InvalidRequest,
                    ErrorCode::NotAllowed => up_wire_proto::proto::ErrorCode::NotAllowed,
                    ErrorCode::OutOfMemory => up_wire_proto::proto::ErrorCode::OutOfMemory,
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
        if frame.has_medium_migration_response() {
            let resp = frame.medium_migration_response();
            let payload = if resp.has_wifi_direct() {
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
                MediumMigrationResponsePayload::WifiDirect {
                    credentials,
                    is_responder_group_owner: wfd.is_responder_group_owner(),
                }
            } else if resp.has_ble() {
                let ble = resp.ble();
                let psm = u16::try_from(ble.psm()).map_err(|_| {
                    ControlParseError::InvalidValue(format!("Invalid PSM: {}", ble.psm()))
                })?;
                MediumMigrationResponsePayload::Ble {
                    psm,
                    temp_session_id: ble.temp_session_id().to_vec(),
                }
            } else if resp.has_adhoc_server_info() {
                let info = resp.adhoc_server_info();
                let ip_address =
                    info.ip_address().to_string().parse::<std::net::IpAddr>().map_err(|_| {
                        ControlParseError::InvalidValue(format!(
                            "Invalid IP address: {}",
                            info.ip_address()
                        ))
                    })?;
                let port = u16::try_from(info.port()).map_err(|_| {
                    ControlParseError::InvalidValue(format!("Invalid port number: {}", info.port()))
                })?;
                MediumMigrationResponsePayload::AdhocServerInfo { ip_address, port }
            } else if resp.has_none_available() {
                MediumMigrationResponsePayload::NoneAvailable
            } else {
                return Err(ControlParseError::InvalidValue(
                    "MediumMigrationResponse chosen_medium not recognized".to_string(),
                ));
            };
            Ok(ControlResponse::MediumMigration(payload))
        } else if frame.has_device_info_response() {
            let resp = frame.device_info_response();
            if !resp.has_device_info() {
                return Err(ControlParseError::MissingField("device_info".to_string()));
            }
            let info = resp.device_info();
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
            Ok(ControlResponse::DeviceInfo(DeviceInfoResponsePayload {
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
            }))
        } else if frame.has_close_response() {
            Ok(ControlResponse::Close(CloseResponsePayload))
        } else if frame.has_authentication_response() {
            let resp = frame.authentication_response();
            let payload = if resp.has_initiate_pin_compare() {
                let sub = resp.initiate_pin_compare();
                AuthenticationResponsePayload::InitiatePinCompare {
                    responder_unsecured_metadata: sub.responder_unsecured_metadata().to_string(),
                    responder_nonce_commitment: sub.responder_nonce_commitment().to_vec(),
                }
            } else if resp.has_continue_pin_compare() {
                let sub = resp.continue_pin_compare();
                AuthenticationResponsePayload::ContinuePinCompare {
                    responder_nonce: sub.responder_nonce().to_vec(),
                }
            } else if resp.has_authenticate_public_key() {
                let sub = resp.authenticate_public_key();
                AuthenticationResponsePayload::AuthenticatePublicKey {
                    challenge_signature: sub.challenge_signature().to_vec(),
                }
            } else if resp.has_attestation() {
                let sub = resp.attestation();
                AuthenticationResponsePayload::Attestation {
                    certified_claims: sub.certified_claims().to_vec(),
                    local_app_ids: sub.local_app_ids().iter().map(|s| s.to_string()).collect(),
                    challenge_signature: sub.challenge_signature().to_vec(),
                }
            } else if resp.has_finish_pin_compare() {
                let sub = resp.finish_pin_compare();
                AuthenticationResponsePayload::FinishPinCompare { approved: sub.approved() }
            } else {
                return Err(ControlParseError::InvalidValue(
                    "AuthenticationResponse payload not set".to_string(),
                ));
            };
            Ok(ControlResponse::Authentication(payload))
        } else if frame.has_save_device_response() {
            let resp = frame.save_device_response();
            Ok(ControlResponse::SaveDevice(SaveDeviceResponsePayload {
                public_key: resp.public_key().to_vec(),
            }))
        } else if frame.has_client_session_response() {
            let resp = frame.client_session_response();
            let payload = if resp.has_open_session() {
                ClientSessionResponsePayload::OpenSession {
                    session_metadata: resp.open_session().session_metadata().to_string(),
                }
            } else if resp.has_close_session() {
                ClientSessionResponsePayload::CloseSession
            } else {
                return Err(ControlParseError::InvalidValue(
                    "ClientSessionResponse payload not set".to_string(),
                ));
            };
            Ok(ControlResponse::ClientSession(payload))
        } else if frame.has_error_response() {
            let resp = frame.error_response();
            let error_code = match resp.error_code() {
                up_wire_proto::proto::ErrorCode::Unspecified => ErrorCode::Unspecified,
                up_wire_proto::proto::ErrorCode::InvalidRequest => ErrorCode::InvalidRequest,
                up_wire_proto::proto::ErrorCode::NotAllowed => ErrorCode::NotAllowed,
                up_wire_proto::proto::ErrorCode::OutOfMemory => ErrorCode::OutOfMemory,
                _ => ErrorCode::Unspecified,
            };
            Ok(ControlResponse::Error(ErrorResponsePayload { error_code }))
        } else {
            Err(ControlParseError::InvalidValue("ControlFrame is not a response".to_string()))
        }
    }
}
