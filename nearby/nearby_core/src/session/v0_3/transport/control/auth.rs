// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::api::{AuthenticationPolicy, VisibilityScope};
use crate::session::v0_3::transport::auth::PinCode;
use crate::session::SessionError;
use async_trait::async_trait;
use unified_protocol_common::ServiceId;

/// Controller managing authentication state and post-handshake authentication flows over transport.
#[async_trait]
#[cfg_attr(test, mockall::automock)]
pub trait AuthenticationController: Send + Sync {
    /// Initiates out-of-band PIN code comparison with the peer (Client/Initiator role).
    async fn negotiate_pin_code(
        &self,
        service_id: ServiceId,
        metadata: Option<Vec<u8>>,
    ) -> Result<PinCode, SessionError>;

    /// Called when local user accepts or rejects the PIN code (for both Initiator & Responder roles).
    async fn on_pin_compare_result(
        &self,
        session_id: u64,
        accept: bool,
    ) -> Result<(), SessionError>;

    /// Initiates public-key based session authentication.
    async fn authenticate_public_key(
        &self,
        target_scope: VisibilityScope,
    ) -> Result<(), SessionError>;

    /// Requests device/app attestation from the peer.
    async fn request_attestation(&self, policy: &AuthenticationPolicy) -> Result<(), SessionError>;
}

/// Stub implementation of AuthenticationController.
pub struct AuthenticationControllerImpl;

#[async_trait]
impl AuthenticationController for AuthenticationControllerImpl {
    async fn negotiate_pin_code(
        &self,
        _service_id: ServiceId,
        _metadata: Option<Vec<u8>>,
    ) -> Result<PinCode, SessionError> {
        Err(SessionError::AuthenticationFailed("not implemented".into()))
    }

    async fn on_pin_compare_result(
        &self,
        _session_id: u64,
        _accept: bool,
    ) -> Result<(), SessionError> {
        Ok(())
    }

    async fn authenticate_public_key(
        &self,
        _target_scope: VisibilityScope,
    ) -> Result<(), SessionError> {
        Ok(())
    }

    async fn request_attestation(
        &self,
        _policy: &AuthenticationPolicy,
    ) -> Result<(), SessionError> {
        Ok(())
    }
}
