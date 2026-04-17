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

use crate::api::{
    DeviceToDeviceError, QrCodeData, ServerAuthenticationResult, ServiceId, VisibilityScope,
};
use async_trait::async_trait;
use tokio::sync::{oneshot, watch};

/// Configuration for a Nearby service registration.
///
/// This struct defines how a local service should be advertised and what
/// security policies should be applied to incoming connections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceConfig {
    service_id: ServiceId,
    visibility_scope: VisibilityScope,
    authorization_policy: AuthenticationPolicy,
    use_unsolicited_broadcast: bool,
    service_specific_info: Option<Vec<u8>>,
}

impl ServiceConfig {
    /// Constructs a new `ServiceConfig` instance.
    pub fn new(
        service_id: ServiceId,
        visibility_scope: VisibilityScope,
        authorization_policy: AuthenticationPolicy,
        use_unsolicited_broadcast: bool,
        service_specific_info: Option<Vec<u8>>,
    ) -> Self {
        Self {
            service_id,
            visibility_scope,
            authorization_policy,
            use_unsolicited_broadcast,
            service_specific_info,
        }
    }

    /// Returns the service ID.
    pub fn service_id(&self) -> ServiceId {
        self.service_id
    }

    /// Returns the maximum visibility scope.
    pub fn visibility_scope(&self) -> VisibilityScope {
        self.visibility_scope
    }

    /// Returns the authorization policy.
    pub fn authorization_policy(&self) -> AuthenticationPolicy {
        self.authorization_policy
    }

    /// Option to broadcast all the time, ambiently, instead of when there is a wakeup broadcast.
    ///
    /// Support would be decided by the platform
    pub fn use_unsolicited_broadcast(&self) -> bool {
        self.use_unsolicited_broadcast
    }

    /// Optional service-specific information (SSI).
    ///
    /// SSI is provided to a client during discovery, but before a session is started.
    /// The data will be sent over broadcast mediums that may be very small, meaning < 10 bytes of data
    /// should be included to avoid filling up advertising space.
    ///
    /// If a service provides SSI that is too large, a protocol implementation MAY omit the SSI.
    pub fn service_specific_info(&self) -> Option<&[u8]> {
        self.service_specific_info.as_deref()
    }
}

/// Defines the level of attestation required for a connection.
///
/// Attestation ensures that the remote device is a trusted platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AttestationProfile {
    /// No attestation required.
    #[default]
    None,
    /// Basic attestation (e.g., hardware-backed key).
    Basic,
    /// Secure attestation (e.g., TEE or StrongBox).
    Secure,
}

/// A handler for managing a registered service.
///
/// This trait allows the application to manage the visibility of the service
/// and accept incoming connection sessions.
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub trait RegisteredService: Send + Sync {
    /// Clones the handler into a new box.
    fn box_clone(&self) -> Box<dyn RegisteredService>;

    /// Makes the service visible publicly temporarily for 10 minutes.
    ///
    /// This is typically used when the user explicitly triggers a "make me discoverable"
    /// action. Returns a receiver that fires when the temporary visibility expires.
    async fn request_temporary_public_visibility(
        &self,
    ) -> Result<oneshot::Receiver<()>, DeviceToDeviceError>;

    /// Cancels a previous request for temporary public visibility.
    async fn cancel_temporary_public_visibility(&self);

    /// Waits for a new server session to be established.
    ///
    /// This method returns a [`ServerAuthenticationResult`] when a client initiates
    /// a connection. Returns `None` if the service is unregistered.
    async fn next_session(&self) -> Option<ServerAuthenticationResult>;

    /// Generates a QR code payload for this service.
    ///
    /// Out-of-band discovery via QR codes provides a secure and easy way for
    /// clients to find and connect to this service.
    fn get_qr_code_payload(&self) -> QrCodeData;

    /// Notifies the service that a QR code from a client has been scanned locally.
    ///
    /// This can be used to initiate a connection back to the client that showed the QR code.
    fn on_qr_code_payload(&self, data: QrCodeData);

    /// Sets unsecured metadata to be sent to clients before authentication.
    ///
    /// This metadata is used to inform the user about the incoming connection
    /// (e.g., showing the sender's name or icon) before they accept a PIN comparison.
    fn set_unsecured_metadata(&self, data: Option<Vec<u8>>);

    /// Returns a receiver that signals when a wakeup advertisement is observed.
    ///
    /// This can be used by the service to decide when it should be visible or active.
    fn on_wakeup_observed(&self) -> watch::Receiver<bool>;

    /// Unregisters the service and stops advertising.
    async fn unregister(self: Box<Self>);
}

/// Policy governing authentication for a service connection.
///
/// Specifies visibility, attestation requirements, and PIN comparison behavior.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub struct AuthenticationPolicy {
    /// The required attestation level for connecting devices.
    required_attestation_profile: AttestationProfile,
    /// Configuration for PIN-based authentication.
    pin_comparison: PinComparison,
}

/// Options for PIN comparison during connection establishment.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum PinComparison {
    /// PIN comparison is not allowed; only cryptographic authentication is used.
    #[default]
    NotAllowed,
    /// PIN comparison is allowed as a fallback if cryptographic trust is not established.
    FallbackAllowed {
        /// Whether a single-button confirmation (without typing a PIN) is allowed.
        single_confirm_allowed: bool,
    },
    /// Force to use PIN-code comparison even if devices can be authenticated through credential.
    CredentialPossessionNotAllowed,
}

impl Clone for Box<dyn RegisteredService> {
    fn clone(&self) -> Box<dyn RegisteredService> {
        self.box_clone()
    }
}

impl AuthenticationPolicy {
    /// Returns a new instance of `AuthorizationPolicy`.
    pub fn new(
        required_attestation_profile: AttestationProfile,
        pin_comparison: PinComparison,
    ) -> AuthenticationPolicy {
        Self { required_attestation_profile, pin_comparison }
    }

    /// Returns the required attestation profile.
    pub fn required_attestation_profile(&self) -> AttestationProfile {
        self.required_attestation_profile
    }

    /// Returns the PIN comparison configuration.
    pub fn pin_comparison(&self) -> PinComparison {
        self.pin_comparison
    }
}

/// Defines the optimization profile for a connection.
///
/// This determines the underlying radio medium and behavior and the system will make a best effort
/// to meet the requirements between all active clients.
///
/// The system will automatically handle migrating sessions between mediums to attempt to meet client
/// requirements, e.g. migrating from l2cap to wifi lan and back as client sessions start and stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OptimizationProfile {
    /// The client wants high throughput to transfer a large amount of data, and is willing to accept
    /// some setup latency to do that.
    #[default]
    BulkTransfer,

    /// The client is going to be streaming real data and is willing to accept a lossy connection in
    /// order to prioritize speed of delivery of individual frames of data.
    AudioVideoStreaming,
}
