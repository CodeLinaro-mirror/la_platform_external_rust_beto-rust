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

use crate::{CoapCode, CoapResponseCode};
use coap_lite::{MessageClass, RequestType, ResponseType};

//Used by CoapRequest builder in client's request sending
impl From<CoapCode> for RequestType {
    fn from(m: CoapCode) -> Self {
        match m {
            CoapCode::Get => RequestType::Get,
            CoapCode::Post => RequestType::Post,
            CoapCode::Put => RequestType::Put,
            CoapCode::Delete => RequestType::Delete,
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
            //TODO: how to map other methods?
            _ => CoapCode::Get,
        }
    }
}

//Used by client when receiving and converting a CoAP packet.
impl From<MessageClass> for CoapResponseCode {
    fn from(m: MessageClass) -> Self {
        match m {
            MessageClass::Response(ResponseType::Content) => CoapResponseCode::Success,
            MessageClass::Response(ResponseType::BadRequest) => CoapResponseCode::BadRequest,
            MessageClass::Response(ResponseType::NotFound) => CoapResponseCode::NotFound,
            //TODO: how to map other types?
            _ => CoapResponseCode::Success,
        }
    }
}

//Used by server's request handler when converting UP's CoapResponseCode to CoAP's.
impl From<CoapResponseCode> for MessageClass {
    fn from(m: CoapResponseCode) -> Self {
        match m {
            CoapResponseCode::Success => MessageClass::Response(ResponseType::Content),
            CoapResponseCode::BadRequest => MessageClass::Response(ResponseType::BadRequest),
            CoapResponseCode::NotFound => MessageClass::Response(ResponseType::NotFound),
        }
    }
}
