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

use crate::oscore::*;

/// Struct for TLS authentication
pub struct TlsAuth {}

impl TlsAuth {
    /// Creates a new TlsAuth
    pub fn new() -> Self {
        Self {}
    }

    /// Derives OSCORE security context
    pub fn derive_oscore_context(&self, _is_client: bool) -> Option<SecurityContext> {
        None
    }

    /// Gets OSCORE security context
    pub fn get_oscore_context(&self) -> Option<SecurityContext> {
        None
    }

    /// Auth step function for the state machine
    pub fn step(&self) {}

    /// Handshake status
    pub fn is_handshake_done(&self) -> bool {
        false
    }

    /// Push network data
    pub fn push_network_data(&self, _data: &[u8]) {}

    /// Pull network data
    pub fn pull_network_data(&self) -> Vec<u8> {
        vec![]
    }
}
