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

#![allow(dead_code, unused)]

use crate::api::{AttestationProfile, AuthenticationPolicy, VisibilityScope};
use crate::session::SessionError;
use async_trait::async_trait;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::watch;
use unified_protocol_common::ServiceId;

/// A wrapper around a PIN verification code used during Out-Of-Band authentication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinCode(pub String);

/// Out-of-band PIN comparison data presented to the application/user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinCompareData {
    pub pin_code: PinCode,
    pub unencrypted_metadata: Option<Vec<u8>>,
}

/// Enumerates the secure states / authentication levels established for a path.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum AuthLevel {
    /// No authentication has been established on the path.
    Unauthenticated,
    /// Authentication succeeded.
    Authenticated,
    /// Authentication failed with a session error.
    Failure(SessionError),
}

/// Details of Public Key or Group Credential authentication per endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PublicKeyAuthState {
    /// Visibility scope of the credential local device proved to remote peer (Some if local authenticated).
    pub local_scope: Option<VisibilityScope>,
    /// Visibility scope of the credential remote peer proved to local device (Some if remote authenticated).
    pub remote_scope: Option<VisibilityScope>,
}

impl PublicKeyAuthState {
    /// Returns true if both local and remote directions are authenticated.
    pub fn is_mutual(&self) -> bool {
        self.local_scope.is_some() && self.remote_scope.is_some()
    }
}

/// PSK authentication state
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PskAuthState {
    /// No PSK authentication has been established.
    #[default]
    Unauthenticated,
    /// PSK handshake succeeded, but post-handshake public key verification is still required.
    PendingPublicKeyVerification,
    /// PSK handshake succeeded and is fully authenticated (e.g. NFC tap, session resumption),
    /// or post-handshake public key verification succeeded (verified public key will also be updated in PublicKeyAuthState).
    Authenticated,
}

/// Hardware attestation status for local and remote endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceAttestationState {
    pub local_attested: bool,
    pub remote_attested: bool,
}

/// Application attestation status for specific app/package IDs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppAttestationState {
    pub local_app_ids: HashSet<String>,
    pub remote_app_ids: HashSet<String>,
}

/// Comprehensive authentication state indicating everything authenticated for the CDS.
#[derive(Debug, Clone, Default)]
pub struct AuthState {
    /// Fatal authentication or handshake failure (if any).
    pub fatal_error: Option<SessionError>,

    /// Public Key or Group Credential authentication details.
    pub public_key_auth: PublicKeyAuthState,

    /// PSK authentication details.
    pub psk_auth: PskAuthState,

    /// True if manual PIN comparison has been successfully completed.
    pub pin_code_compared: bool,

    /// Hardware device attestation status.
    pub device_attestation: DeviceAttestationState,

    /// App-level attestation status.
    pub app_attestation: AppAttestationState,
}

impl AuthState {
    /// Evaluates the overall AuthLevel from this AuthState given max visibility scope and AuthenticationPolicy.
    pub fn evaluate_auth_level(
        &self,
        max_visibility: VisibilityScope,
        policy: &AuthenticationPolicy,
    ) -> AuthLevel {
        // Fail-fast on fatal error
        if let Some(e) = &self.fatal_error {
            return AuthLevel::Failure(e.clone());
        }

        // Validate attestation requirement
        // TODO: track and check attestation profile. Check app attestation.
        if policy.required_attestation_profile() != AttestationProfile::None
            && !self.device_attestation.remote_attested
        {
            return AuthLevel::Unauthenticated;
        }

        // PIN comparison completed -> Authenticated if scope allows Contacts
        // TODO: handle pin code not allowed case, and pin code enforced case.
        if self.pin_code_compared && VisibilityScope::Contacts <= max_visibility {
            return AuthLevel::Authenticated;
        }

        // Public Key mutual compared -> Authenticated
        let pk = &self.public_key_auth;
        if pk.is_mutual() {
            if let Some(remote_scope) = pk.remote_scope {
                if remote_scope <= max_visibility {
                    return AuthLevel::Authenticated;
                }
            }
        }

        // Standalone PSK authenticated (e.g. NFC tap, QR code)
        // TODO: handle visibility scope check in different cases, and handle one way credential not allowed case.
        if self.psk_auth == PskAuthState::Authenticated
            && VisibilityScope::Contacts <= max_visibility
        {
            return AuthLevel::Authenticated;
        }

        AuthLevel::Unauthenticated
    }

    /// Merges secondary AuthState into self (combines authenticated claims from both paths).
    pub fn merge(&mut self, secondary: &AuthState) {
        // Merge Fatal Error
        self.fatal_error = self.fatal_error.clone().or(secondary.fatal_error.clone());

        // Merge Public Key Auth: preserve the narrowest / most privileged scope proved
        self.public_key_auth.local_scope =
            match (self.public_key_auth.local_scope, secondary.public_key_auth.local_scope) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        self.public_key_auth.remote_scope =
            match (self.public_key_auth.remote_scope, secondary.public_key_auth.remote_scope) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };

        // Merge PSK
        self.psk_auth = match (self.psk_auth, secondary.psk_auth) {
            (PskAuthState::Authenticated, _) | (_, PskAuthState::Authenticated) => {
                PskAuthState::Authenticated
            }
            (PskAuthState::PendingPublicKeyVerification, _)
            | (_, PskAuthState::PendingPublicKeyVerification) => {
                PskAuthState::PendingPublicKeyVerification
            }
            _ => PskAuthState::Unauthenticated,
        };

        // Merge PIN comparison
        self.pin_code_compared |= secondary.pin_code_compared;

        // Merge Attestation
        self.device_attestation.local_attested |= secondary.device_attestation.local_attested;
        self.device_attestation.remote_attested |= secondary.device_attestation.remote_attested;

        self.app_attestation.local_app_ids.extend(secondary.app_attestation.local_app_ids.clone());
        self.app_attestation
            .remote_app_ids
            .extend(secondary.app_attestation.remote_app_ids.clone());
    }
}

/// Secure cryptographic context associated with an established transport path.
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub trait AuthContext: Send + Sync {
    /// Returns a watch receiver for the comprehensive authentication claims.
    fn auth_state(&self) -> watch::Receiver<AuthState>;

    /// Evaluates the AuthLevel dynamically against a target service's scope and policy.
    /// Defaults to `VisibilityScope::Contacts` and default `AuthenticationPolicy` if `None` is passed.
    fn evaluate_auth_level(
        &self,
        max_visibility: Option<VisibilityScope>,
        policy: Option<AuthenticationPolicy>,
    ) -> AuthLevel {
        let max_vis = max_visibility.unwrap_or(VisibilityScope::Contacts);
        let pol = policy.unwrap_or_default();
        self.auth_state().borrow().evaluate_auth_level(max_vis, &pol)
    }

    /// Evaluates the AuthLevel using default parameters (VisibilityScope::Contacts and default policy).
    fn evaluate_default_auth_level(&self) -> AuthLevel {
        self.evaluate_auth_level(None, None)
    }

    /// Backwards-compatible watch receiver for the authentication level.
    /// Will remove in later changes.
    fn auth_level(&self) -> watch::Receiver<AuthLevel> {
        let (_tx, rx) = watch::channel(self.evaluate_default_auth_level());
        rx
    }

    /// Legacy PIN comparison request.
    /// Will remove in later changes.
    async fn pin_compare_request(
        &self,
        _service_id: ServiceId,
        _metadata: Option<Vec<u8>>,
    ) -> Result<PinCompareData, SessionError> {
        Err(SessionError::Internal("Not implemented".into()))
    }

    /// Legacy PIN comparison result handler.
    /// Will remove in later changes.
    async fn on_pin_compare_result(&self, _accept: bool) -> Result<(), SessionError> {
        Ok(())
    }
}
