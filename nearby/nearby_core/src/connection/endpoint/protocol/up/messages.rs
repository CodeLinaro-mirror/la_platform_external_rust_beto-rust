// Copyright 2026 Google LLC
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

#![allow(dead_code)]

use crate::connection::endpoint::protocol::{
    BwmNegotiationEvent, BwmRejectReason, UpgradeCapability, UpgradeCredentials, UpgradeResponse,
};
use crate::medium::MediumCapability;
use protobuf::{Parse, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use up_wire_proto::proto::{
    self, medium_capability, upgrade_capability, upgrade_credentials, UpPacket,
};

pub(crate) const UP_DATA_PATH: &str = "/data";
pub(crate) const UP_CONTROL_PATH: &str = "/control";

#[derive(Debug, Clone)]
pub enum PinComparisonEvent {
    InitiatePinCompare {},
    PinCompareCommitment { server_nonce_commitment: Vec<u8> },
    ContinuePinCompare { client_nonce: Vec<u8> },
    PinCompareResponse { server_nonce: Vec<u8> },
}

#[derive(Debug, Clone)]
pub(crate) enum UpControlEvent {
    BwmNegotiationEvent(BwmNegotiationEvent),
    SessionMigrationRequest { device_id: Vec<u8> },
    SessionMigrationResponse { success: bool },
    PinComparisonEvent(PinComparisonEvent),
}
pub(crate) const UP_REGISTER_PATH: &str = "/register";

pub(crate) const HEADER_PAYLOAD_ID: &str = "PayloadId";
pub(crate) const HEADER_FILE_NAME: &str = "X-Nearby-File-Name";
pub(crate) const HEADER_PARENT_FOLDER: &str = "X-Nearby-Parent-Folder";
pub(crate) const HEADER_CONTENT_LENGTH: &str = "Content-Length";

pub fn serialize_upgrade_request(capability: UpgradeCapability, nonce: i64) -> Vec<u8> {
    let mut packet = UpPacket::new();
    let mut mut_packet = packet.as_mut();
    let mut req = mut_packet.upgrade_request_mut();
    req.set_nonce(nonce);
    req.set_capability(to_proto_upgrade_capability(capability));
    packet.serialize().unwrap_or_default()
}

pub(crate) fn deserialize_up_packet(data: &[u8]) -> Option<UpControlEvent> {
    let packet = UpPacket::parse(data).ok()?;
    let view = packet.as_view();
    match view.body() {
        proto::up_packet::BodyOneof::UpgradeRequest(req) => {
            let capability = from_proto_upgrade_capability(req.capability().to_owned())?;
            Some(UpControlEvent::BwmNegotiationEvent(BwmNegotiationEvent::UpgradeRequest {
                capability,
                nonce: req.nonce(),
            }))
        }
        proto::up_packet::BodyOneof::UpgradeResponse(resp) => {
            let response = from_proto_upgrade_response(resp.to_owned())?;
            Some(UpControlEvent::BwmNegotiationEvent(BwmNegotiationEvent::UpgradeResponse {
                response,
            }))
        }
        proto::up_packet::BodyOneof::MediumJoined(joined) => {
            let ip_address = joined.ip_address();
            let ip_addr = if ip_address.len() == 4 {
                let bytes: [u8; 4] = ip_address.try_into().ok()?;
                IpAddr::V4(Ipv4Addr::from(bytes))
            } else if ip_address.len() == 16 {
                let bytes: [u8; 16] = ip_address.try_into().ok()?;
                IpAddr::V6(Ipv6Addr::from(bytes))
            } else {
                return None;
            };
            Some(UpControlEvent::BwmNegotiationEvent(BwmNegotiationEvent::MediumJoined {
                socket_addr: SocketAddr::new(ip_addr, joined.port() as u16),
            }))
        }
        proto::up_packet::BodyOneof::SessionMigrationRequest(req) => {
            Some(UpControlEvent::SessionMigrationRequest { device_id: req.device_id().to_vec() })
        }
        proto::up_packet::BodyOneof::SessionMigrationResponse(resp) => {
            Some(UpControlEvent::SessionMigrationResponse { success: resp.success() })
        }
        proto::up_packet::BodyOneof::InitiatePinCompare(_) => {
            Some(UpControlEvent::PinComparisonEvent(PinComparisonEvent::InitiatePinCompare {}))
        }
        proto::up_packet::BodyOneof::PinCompareCommitment(msg) => {
            Some(UpControlEvent::PinComparisonEvent(PinComparisonEvent::PinCompareCommitment {
                server_nonce_commitment: msg.server_nonce_commitment().to_vec(),
            }))
        }
        proto::up_packet::BodyOneof::ContinuePinCompare(msg) => {
            Some(UpControlEvent::PinComparisonEvent(PinComparisonEvent::ContinuePinCompare {
                client_nonce: msg.client_nonce().to_vec(),
            }))
        }
        proto::up_packet::BodyOneof::PinCompareResponse(msg) => {
            Some(UpControlEvent::PinComparisonEvent(PinComparisonEvent::PinCompareResponse {
                server_nonce: msg.server_nonce().to_vec(),
            }))
        }
        _ => None,
    }
}

pub fn serialize_session_migration_request(device_id: &[u8]) -> Vec<u8> {
    let mut packet = UpPacket::new();
    packet.as_mut().session_migration_request_mut().set_device_id(device_id.to_vec());
    packet.serialize().unwrap_or_default()
}

pub fn serialize_session_migration_response(success: bool) -> Vec<u8> {
    let mut packet = UpPacket::new();
    packet.as_mut().session_migration_response_mut().set_success(success);
    packet.serialize().unwrap_or_default()
}

pub fn serialize_upgrade_response(response: UpgradeResponse) -> Vec<u8> {
    let mut packet = UpPacket::new();
    let mut mut_packet = packet.as_mut();
    let mut resp = mut_packet.upgrade_response_mut();
    match response {
        UpgradeResponse::Join => {
            resp.set_type(proto::upgrade_response::ResponseType::Join);
        }
        UpgradeResponse::Host { credentials } => {
            resp.set_type(proto::upgrade_response::ResponseType::Host);
            resp.set_credentials(to_proto_upgrade_credentials(credentials));
        }
        UpgradeResponse::Client { credentials } => {
            resp.set_type(proto::upgrade_response::ResponseType::Client);
            resp.set_credentials(to_proto_upgrade_credentials(credentials));
        }
        UpgradeResponse::Reject(_) => {
            resp.set_type(proto::upgrade_response::ResponseType::Reject);
        }
    }
    packet.serialize().unwrap_or_default()
}

pub fn serialize_medium_joined(socket_addr: SocketAddr) -> Vec<u8> {
    let mut packet = UpPacket::new();
    let mut mut_packet = packet.as_mut();
    let mut joined = mut_packet.medium_joined_mut();
    joined.set_port(socket_addr.port() as i32);
    match socket_addr.ip() {
        IpAddr::V4(addr) => joined.set_ip_address(addr.octets().to_vec()),
        IpAddr::V6(addr) => joined.set_ip_address(addr.octets().to_vec()),
    }
    packet.serialize().unwrap_or_default()
}

pub fn serialize_initiate_pin_compare() -> Vec<u8> {
    let mut packet = UpPacket::new();
    let _ = packet.as_mut().initiate_pin_compare_mut();
    packet.serialize().unwrap_or_default()
}

pub fn serialize_pin_compare_commitment(server_nonce_commitment: &[u8]) -> Vec<u8> {
    let mut packet = UpPacket::new();
    packet
        .as_mut()
        .pin_compare_commitment_mut()
        .set_server_nonce_commitment(server_nonce_commitment.to_vec());
    packet.serialize().unwrap_or_default()
}

pub fn serialize_continue_pin_compare(client_nonce: &[u8]) -> Vec<u8> {
    let mut packet = UpPacket::new();
    packet.as_mut().continue_pin_compare_mut().set_client_nonce(client_nonce.to_vec());
    packet.serialize().unwrap_or_default()
}

pub fn serialize_pin_compare_response(server_nonce: &[u8]) -> Vec<u8> {
    let mut packet = UpPacket::new();
    packet.as_mut().pin_compare_response_mut().set_server_nonce(server_nonce.to_vec());
    packet.serialize().unwrap_or_default()
}

fn to_proto_upgrade_capability(cap: UpgradeCapability) -> proto::UpgradeCapability {
    let mut proto_msg = proto::UpgradeCapability::new();
    let mut mut_msg = proto_msg.as_mut();
    match cap {
        UpgradeCapability::Supported { medium_capabilities, supports_hosting } => {
            let mut supported = mut_msg.supported_mut();
            supported.set_supports_hosting(supports_hosting);
            supported.set_medium_capabilities(
                medium_capabilities.into_iter().map(to_proto_medium_capability),
            );
        }
        UpgradeCapability::HasExistingNetwork(creds) => {
            mut_msg.has_existing_network_mut().set_credentials(to_proto_upgrade_credentials(creds));
        }
    }
    proto_msg
}

fn from_proto_upgrade_capability(proto_msg: proto::UpgradeCapability) -> Option<UpgradeCapability> {
    let view = proto_msg.as_view();
    match view.kind() {
        upgrade_capability::KindOneof::Supported(supported) => Some(UpgradeCapability::Supported {
            supports_hosting: supported.supports_hosting(),
            medium_capabilities: supported
                .medium_capabilities()
                .into_iter()
                .filter_map(|c| from_proto_medium_capability(c.to_owned()))
                .collect(),
        }),
        upgrade_capability::KindOneof::HasExistingNetwork(existing) => {
            let creds = from_proto_upgrade_credentials(existing.credentials().to_owned())?;
            Some(UpgradeCapability::HasExistingNetwork(creds))
        }
        _ => None,
    }
}

fn to_proto_medium_capability(cap: MediumCapability) -> proto::MediumCapability {
    let mut proto_msg = proto::MediumCapability::new();
    let mut mut_msg = proto_msg.as_mut();
    match cap {
        MediumCapability::WifiDirect { usable_channels, current_ap_frequency } => {
            mut_msg.set_medium_type(medium_capability::MediumType::WifiDirect);
            let mut wd_proto = mut_msg.wifi_direct_mut();
            wd_proto.set_usable_channels(usable_channels.iter().map(|&c| c as i32));
            if let Some(freq) = current_ap_frequency {
                wd_proto.set_current_ap_frequency(freq as i32);
            }
        }
    }
    proto_msg
}

fn from_proto_medium_capability(proto_msg: proto::MediumCapability) -> Option<MediumCapability> {
    let view = proto_msg.as_view();
    match view.medium_type() {
        medium_capability::MediumType::WifiDirect => {
            let wd = view.wifi_direct();
            Some(MediumCapability::WifiDirect {
                usable_channels: wd.usable_channels().into_iter().map(|c| c as u32).collect(),
                current_ap_frequency: if wd.current_ap_frequency() != 0 {
                    Some(wd.current_ap_frequency() as u32)
                } else {
                    None
                },
            })
        }
        _ => None,
    }
}

fn to_proto_upgrade_credentials(creds: UpgradeCredentials) -> proto::UpgradeCredentials {
    let mut proto_msg = proto::UpgradeCredentials::new();
    let mut mut_msg = proto_msg.as_mut();
    match creds {
        UpgradeCredentials::WifiDirect { ssid, password, frequency } => {
            let mut wd = mut_msg.wifi_direct_mut();
            wd.set_ssid(ssid);
            wd.set_password(password);
            wd.set_frequency(frequency as i32);
        }
        UpgradeCredentials::WifiAware => {
            // Placeholder: Not implemented in proto yet
        }
    }
    proto_msg
}

fn from_proto_upgrade_credentials(
    proto_msg: proto::UpgradeCredentials,
) -> Option<UpgradeCredentials> {
    let view = proto_msg.as_view();
    match view.creds() {
        upgrade_credentials::CredsOneof::WifiDirect(wd) => Some(UpgradeCredentials::WifiDirect {
            ssid: wd.ssid().to_string(),
            password: wd.password().to_string(),
            frequency: wd.frequency() as u32,
        }),
        _ => None,
    }
}

fn from_proto_upgrade_response(proto_msg: proto::UpgradeResponse) -> Option<UpgradeResponse> {
    let view = proto_msg.as_view();
    match view.r#type() {
        proto::upgrade_response::ResponseType::Join => Some(UpgradeResponse::Join),
        proto::upgrade_response::ResponseType::Host => {
            let creds = from_proto_upgrade_credentials(view.credentials().to_owned())?;
            Some(UpgradeResponse::Host { credentials: creds })
        }
        proto::upgrade_response::ResponseType::Client => {
            let creds = from_proto_upgrade_credentials(view.credentials().to_owned())?;
            Some(UpgradeResponse::Client { credentials: creds })
        }
        proto::upgrade_response::ResponseType::Reject => {
            Some(UpgradeResponse::Reject(BwmRejectReason::UserRejected))
        } // TODO: add reason to proto
        _ => None,
    }
}
