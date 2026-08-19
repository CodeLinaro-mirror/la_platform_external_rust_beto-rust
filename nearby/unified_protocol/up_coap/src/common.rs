// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::api::{CoapCode, CoapResponseCode};
use coap_lite::{MessageClass, RequestType, ResponseType};

/// The control message observe path
pub const COAP_CONTROL_OBSERVE_PATH: &str = "control_observer";
/// The control message path
pub const COAP_CONTROL_MESSAGE_PATH: &str = "control";

/// The transport type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportType {
    /// For reliable transports like TCP, Ble L2CAP
    Stream,
    /// For unreliable transport like UDP
    Datagram,
}

/// The role of the transport
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// client role
    Client,
    /// server role
    Server,
}

//Used by CoapRequest builder in client's request sending
impl From<CoapCode> for RequestType {
    fn from(m: CoapCode) -> Self {
        match m {
            CoapCode::Get => RequestType::Get,
            CoapCode::Post => RequestType::Post,
            CoapCode::Put => RequestType::Put,
            CoapCode::Delete => RequestType::Delete,
            CoapCode::Fetch => RequestType::Fetch,
            CoapCode::Patch => RequestType::Patch,
            CoapCode::IPatch => RequestType::IPatch,
        }
    }
}

//Used by server's request handler to convert header.code to CoapCode.
impl From<MessageClass> for CoapCode {
    fn from(m: MessageClass) -> Self {
        match m {
            MessageClass::Request(RequestType::Get) => CoapCode::Get,
            MessageClass::Request(RequestType::Post) => CoapCode::Post,
            MessageClass::Request(RequestType::Put) => CoapCode::Put,
            MessageClass::Request(RequestType::Delete) => CoapCode::Delete,
            MessageClass::Request(RequestType::Fetch) => CoapCode::Fetch,
            MessageClass::Request(RequestType::Patch) => CoapCode::Patch,
            MessageClass::Request(RequestType::IPatch) => CoapCode::IPatch,
            _ => CoapCode::Get,
        }
    }
}

//Used by client when receiving and converting a CoAP packet.
impl From<MessageClass> for CoapResponseCode {
    fn from(m: MessageClass) -> Self {
        match m {
            MessageClass::Response(ResponseType::Created) => CoapResponseCode::Created,
            MessageClass::Response(ResponseType::Deleted) => CoapResponseCode::Deleted,
            MessageClass::Response(ResponseType::Valid) => CoapResponseCode::Valid,
            MessageClass::Response(ResponseType::Changed) => CoapResponseCode::Changed,
            MessageClass::Response(ResponseType::Content) => CoapResponseCode::Success,
            MessageClass::Response(ResponseType::Continue) => CoapResponseCode::Continue,
            MessageClass::Response(ResponseType::BadRequest) => CoapResponseCode::BadRequest,
            MessageClass::Response(ResponseType::Unauthorized) => CoapResponseCode::Unauthorized,
            MessageClass::Response(ResponseType::Forbidden) => CoapResponseCode::Forbidden,
            MessageClass::Response(ResponseType::NotFound) => CoapResponseCode::NotFound,
            MessageClass::Response(ResponseType::MethodNotAllowed) => {
                CoapResponseCode::MethodNotAllowed
            }
            MessageClass::Response(ResponseType::InternalServerError) => {
                CoapResponseCode::InternalServerError
            }
            MessageClass::Response(ResponseType::NotImplemented) => {
                CoapResponseCode::NotImplemented
            }
            MessageClass::Response(ResponseType::ServiceUnavailable) => {
                CoapResponseCode::ServiceUnavailable
            }
            _ => CoapResponseCode::Success,
        }
    }
}

//Used by server's request handler when converting UP's CoapResponseCode to CoAP's.
impl From<CoapResponseCode> for MessageClass {
    fn from(m: CoapResponseCode) -> Self {
        match m {
            CoapResponseCode::Created => MessageClass::Response(ResponseType::Created),
            CoapResponseCode::Deleted => MessageClass::Response(ResponseType::Deleted),
            CoapResponseCode::Valid => MessageClass::Response(ResponseType::Valid),
            CoapResponseCode::Changed => MessageClass::Response(ResponseType::Changed),
            CoapResponseCode::Success => MessageClass::Response(ResponseType::Content),
            CoapResponseCode::Continue => MessageClass::Response(ResponseType::Continue),
            CoapResponseCode::BadRequest => MessageClass::Response(ResponseType::BadRequest),
            CoapResponseCode::Unauthorized => MessageClass::Response(ResponseType::Unauthorized),
            CoapResponseCode::Forbidden => MessageClass::Response(ResponseType::Forbidden),
            CoapResponseCode::NotFound => MessageClass::Response(ResponseType::NotFound),
            CoapResponseCode::MethodNotAllowed => {
                MessageClass::Response(ResponseType::MethodNotAllowed)
            }
            CoapResponseCode::InternalServerError => {
                MessageClass::Response(ResponseType::InternalServerError)
            }
            CoapResponseCode::NotImplemented => {
                MessageClass::Response(ResponseType::NotImplemented)
            }
            CoapResponseCode::ServiceUnavailable => {
                MessageClass::Response(ResponseType::ServiceUnavailable)
            }
        }
    }
}
