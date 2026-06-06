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

//! Contains `From` implementations for converting between FFI types
//! defined in `ffi.rs` and the internal API types defined in `api.rs`.

use crate::api::{MdnsRegistrationRequest, MdnsResult, MdnsServiceInfoKey};
use crate::platform::android::ffi::{
    MdnsRegistrationRequestFfi, MdnsResultFfi, MdnsServiceInfoKeyFfi,
};

impl From<MdnsServiceInfoKeyFfi> for MdnsServiceInfoKey {
    fn from(key: MdnsServiceInfoKeyFfi) -> Self {
        MdnsServiceInfoKey { service_name: key.service_name, service_type: key.service_type }
    }
}

impl From<MdnsServiceInfoKey> for MdnsServiceInfoKeyFfi {
    fn from(key: MdnsServiceInfoKey) -> Self {
        MdnsServiceInfoKeyFfi { service_name: key.service_name, service_type: key.service_type }
    }
}

impl From<MdnsResultFfi> for MdnsResult {
    fn from(result: MdnsResultFfi) -> Self {
        MdnsResult {
            host_name: result.host_name,
            host_address: result.host_address,
            port: result.port,
            attributes: result.attributes,
        }
    }
}

impl From<MdnsRegistrationRequest> for MdnsRegistrationRequestFfi {
    fn from(value: MdnsRegistrationRequest) -> Self {
        MdnsRegistrationRequestFfi {
            service_name: value.service_name,
            service_type: value.service_type,
            port: value.port,
            attributes: value.attributes,
        }
    }
}
