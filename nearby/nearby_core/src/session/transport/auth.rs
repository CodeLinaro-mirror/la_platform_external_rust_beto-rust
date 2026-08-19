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

use crate::api::{AuthenticationPolicy, SessionConfig};

pub(super) mod pin_code_compare;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) use pin_code_compare::{calculate_commitment, derive_pin};
pub(super) use pin_code_compare::{PinCodeCompareInitiator, PinCodeCompareResponder};
pub(super) use pin_code_compare::{PinCompareInitiatorEvent, PinCompareResponderEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::session) enum PostHandshakeFlow {
    PinCodeCompare,
}

/// Represents the authentication state established purely by the TLS handshake on a newly connected socket.
/// For example, whether it was mutually authenticated using a PSK or certificates.
/// This is primarily used only for the very first connection of a session. Subsequent connections
/// (e.g., during medium migration) ignore the TLS handshake context and rely on the session's overall
/// post-handshake `SecurityContext`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::session) struct TlsSecurityContext {}

/// Represents the overall authentication and security state of a session.
/// This context is initialized from the first socket's `TlsSecurityContext` and is subsequently
/// updated by post-handshake flows (such as PIN code comparison). It persists across multiple
/// connections (e.g., during medium migrations) as the source of truth for the session's security level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::session) struct SecurityContext {
    /// True if PIN code comparison has been successfully performed and verified by users on both sides.
    pub(in crate::session) pin_code_compared: bool,
    // TODO: add more security properties, like attestation verified, etc.
}

impl From<TlsSecurityContext> for SecurityContext {
    fn from(_tls_context: TlsSecurityContext) -> Self {
        // TODO: implement real logic
        Self::new()
    }
}

impl SecurityContext {
    pub(in crate::session) fn new() -> Self {
        Self { pin_code_compared: false }
    }

    /// Returns true if this property set satisfies the requirements of the given session configuration.
    pub(in crate::session) fn satisfies(&self, _config: &SessionConfig) -> bool {
        // TODO: Temporarily use pin_code_compared, need a full implementation.
        self.pin_code_compared
    }

    /// Returns the required post-handshake flows to satisfy the given session configuration.
    pub(in crate::session) fn required_post_handshake_flows(
        &self,
        config: &SessionConfig,
    ) -> Vec<PostHandshakeFlow> {
        // TODO: implement real logic.
        let mut flows = Vec::new();
        if !self.satisfies(config) {
            // Always push PinCodeCompare for now as the primary post-handshake flow
            flows.push(PostHandshakeFlow::PinCodeCompare);
        }
        flows
    }

    /// Returns true if this property set satisfies the requirements of the given authentication policy.
    pub(in crate::session) fn satisfies_policy(&self, _policy: &AuthenticationPolicy) -> bool {
        // TODO: Temporarily use pin_code_compared, need a full implementation.
        self.pin_code_compared
    }

    /// Returns the required post-handshake flows to satisfy the given authentication policy.
    pub(in crate::session) fn required_post_handshake_flows_for_policy(
        &self,
        policy: &AuthenticationPolicy,
    ) -> Vec<PostHandshakeFlow> {
        // TODO: implement real logic.
        let mut flows = Vec::new();
        if !self.satisfies_policy(policy) {
            // Always push PinCodeCompare for now as the primary post-handshake flow
            flows.push(PostHandshakeFlow::PinCodeCompare);
        }
        flows
    }
}
