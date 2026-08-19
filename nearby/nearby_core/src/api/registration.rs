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
    DeviceToDeviceError, OutOfBandDiscoveryPayload, ServerAuthenticationResult, ServiceId,
    VisibilityScope,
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
        self.authorization_policy.clone()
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

    /// Generates an out-of-band discovery payload for this service.
    ///
    /// Out-of-band discovery via mediums like QR codes or NFC provides a secure and easy way for
    /// clients to find and connect to this service.
    async fn get_out_of_band_discovery_payload(
        &self,
    ) -> Result<OutOfBandDiscoveryPayload, DeviceToDeviceError>;

    /// Notifies the service that an out-of-band discovery payload from a client has been received locally.
    ///
    /// This can be used to initiate a connection back to the client that shared the payload.
    async fn on_out_of_band_discovery_payload(
        &self,
        data: OutOfBandDiscoveryPayload,
    ) -> Result<(), DeviceToDeviceError>;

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticationPolicy {
    /// Whether fallback to PIN compare is allowed if connection cannot be authenticated another way.
    pin_compare_fallback_allowed: bool,
    /// Whether authentication by proving possession of a previously distributed discovery
    /// credential (public key) is allowed when the relying party has no other information
    /// about the other device (e.g. non-mutual contacts or scanned QR codes).
    one_way_credential_allowed: bool,
    /// The required attestation level for connecting devices.
    required_attestation_profile: AttestationProfile,
    /// The required attested application IDs.
    required_attested_app_ids: Vec<String>,
}

impl Default for AuthenticationPolicy {
    fn default() -> Self {
        Self {
            pin_compare_fallback_allowed: true,
            one_way_credential_allowed: true,
            required_attestation_profile: AttestationProfile::None,
            required_attested_app_ids: Vec::new(),
        }
    }
}

impl Clone for Box<dyn RegisteredService> {
    fn clone(&self) -> Box<dyn RegisteredService> {
        self.box_clone()
    }
}

impl AuthenticationPolicy {
    /// Returns a new instance of `AuthenticationPolicy`.
    pub fn new(
        pin_compare_fallback_allowed: bool,
        one_way_credential_allowed: bool,
        required_attestation_profile: AttestationProfile,
        required_attested_app_ids: Vec<String>,
    ) -> AuthenticationPolicy {
        Self {
            pin_compare_fallback_allowed,
            one_way_credential_allowed,
            required_attestation_profile,
            required_attested_app_ids,
        }
    }

    /// Returns whether fallback to PIN compare is allowed.
    pub fn pin_compare_fallback_allowed(&self) -> bool {
        self.pin_compare_fallback_allowed
    }

    /// Returns whether authentication by proving possession of a one-way discovery credential is allowed.
    pub fn one_way_credential_allowed(&self) -> bool {
        self.one_way_credential_allowed
    }

    /// Returns the required attestation profile.
    pub fn required_attestation_profile(&self) -> AttestationProfile {
        self.required_attestation_profile
    }

    /// Returns the required attested application IDs.
    pub fn required_attested_app_ids(&self) -> &[String] {
        &self.required_attested_app_ids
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
    /// The client wants a session optimized for fast small messages.
    #[default]
    SmallMessage,

    /// The client wants high throughput to transfer a large amount of data, and is willing to accept
    /// some setup latency to do that.
    BulkTransfer,

    /// The client is going to be streaming real data and is willing to accept a lossy connection in
    /// order to prioritize speed of delivery of individual frames of data.
    AudioVideoStreaming,
}
