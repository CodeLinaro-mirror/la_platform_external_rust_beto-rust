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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

//! FFI implementation for the new V2 Nearby API.

use crate::types::BetoCoreErrorFfi;
use nearby_core::api::{
    AttestationProfile, AuthenticationPolicy, AuthenticationResult, DeviceInfo as DeviceInfoV2,
    DeviceToDeviceError, DeviceToDeviceInteractionClient, DiscoveredDevice,
    DiscoveredDeviceHandler, DiscoveryConfig, FormFactor as FormFactorV2,
    HighBandwidthClientSession, OptimizationProfile, PinCompareHandler, PinComparison, QrCodeData,
    RegisteredService, ServerSession, ServiceConfig, ServiceId as ServiceIdV2, SessionConfig,
    SmallMessageClientSession, VisibilityScope as VisibilityScopeV2,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio::sync::watch;
use tokio::sync::Mutex as AsyncMutex;

/// Error returned by device-to-device interaction operations in V2.
#[derive(uniffi::Error, Debug, thiserror::Error)]
pub enum DeviceToDeviceErrorFfi {
    /// Failed to start or update device discovery.
    #[error("failed to start/update discovery: {0}")]
    DiscoveryFailure(String),
    /// Failed to register a service.
    #[error("failed to register service: {0}")]
    ServiceRegistrationFailure(String),
}

impl From<DeviceToDeviceError> for DeviceToDeviceErrorFfi {
    fn from(value: DeviceToDeviceError) -> Self {
        match value {
            DeviceToDeviceError::DiscoveryFailure(s) => DeviceToDeviceErrorFfi::DiscoveryFailure(s),
            DeviceToDeviceError::ServiceRegistrationFailure(s) => {
                DeviceToDeviceErrorFfi::ServiceRegistrationFailure(s)
            }
        }
    }
}

/// Service ID for V2.
#[derive(uniffi::Record, Debug, Clone, PartialEq, Eq)]
pub struct ServiceIdV2Ffi {
    /// The 128-bit service ID.
    pub id: Vec<u8>,
}

impl TryFrom<ServiceIdV2Ffi> for ServiceIdV2 {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: ServiceIdV2Ffi) -> Result<Self, Self::Error> {
        if value.id.len() != 16 {
            return Err(BetoCoreErrorFfi::InvalidArgument(
                "ServiceId must be 16 bytes".to_string(),
            ));
        }
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&value.id);
        Ok(ServiceIdV2::from_u128(u128::from_be_bytes(bytes)))
    }
}

impl From<ServiceIdV2> for ServiceIdV2Ffi {
    fn from(value: ServiceIdV2) -> Self {
        ServiceIdV2Ffi { id: value.as_u128().to_be_bytes().to_vec() }
    }
}

/// Visibility scope for V2.
#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibilityScopeV2Ffi {
    /// Visible only to other devices owned by the same user.
    SelfScope,
    /// Visible to devices owned by family members.
    Family,
    /// Visible to devices owned by managed devices (e.g. enterprise).
    Organization,
    /// Visible to devices owned by contacts.
    Contacts,
    /// Visible to all nearby devices.
    Everyone,
}

impl From<VisibilityScopeV2Ffi> for VisibilityScopeV2 {
    fn from(value: VisibilityScopeV2Ffi) -> Self {
        match value {
            VisibilityScopeV2Ffi::SelfScope => VisibilityScopeV2::SelfScope,
            VisibilityScopeV2Ffi::Family => VisibilityScopeV2::Family,
            VisibilityScopeV2Ffi::Organization => VisibilityScopeV2::Organization,
            VisibilityScopeV2Ffi::Contacts => VisibilityScopeV2::Contacts,
            VisibilityScopeV2Ffi::Everyone => VisibilityScopeV2::Everyone,
        }
    }
}

impl From<VisibilityScopeV2> for VisibilityScopeV2Ffi {
    fn from(value: VisibilityScopeV2) -> Self {
        match value {
            VisibilityScopeV2::SelfScope => VisibilityScopeV2Ffi::SelfScope,
            VisibilityScopeV2::Family => VisibilityScopeV2Ffi::Family,
            VisibilityScopeV2::Organization => VisibilityScopeV2Ffi::Organization,
            VisibilityScopeV2::Contacts => VisibilityScopeV2Ffi::Contacts,
            VisibilityScopeV2::Everyone => VisibilityScopeV2Ffi::Everyone,
        }
    }
}

/// Defines the level of attestation required for a connection.
#[derive(uniffi::Enum)]
pub enum AttestationProfileFfi {
    /// No attestation required.
    None,
    /// Basic attestation (e.g., hardware-backed key).
    Basic,
    /// Secure attestation (e.g., TEE or StrongBox).
    Secure,
}

impl From<AttestationProfileFfi> for AttestationProfile {
    fn from(value: AttestationProfileFfi) -> Self {
        match value {
            AttestationProfileFfi::None => AttestationProfile::None,
            AttestationProfileFfi::Basic => AttestationProfile::Basic,
            AttestationProfileFfi::Secure => AttestationProfile::Secure,
        }
    }
}

/// Options for PIN comparison during connection establishment.
#[derive(uniffi::Enum)]
pub enum PinComparisonFfi {
    /// PIN comparison is not allowed.
    NotAllowed,
    /// PIN comparison is allowed as a fallback.
    FallbackAllowed {
        /// Whether a single-button confirmation is allowed.
        single_confirm_allowed: bool,
    },
    /// Force to use PIN-code comparison.
    CredentialPossessionNotAllowed,
}

impl From<PinComparisonFfi> for PinComparison {
    fn from(value: PinComparisonFfi) -> Self {
        match value {
            PinComparisonFfi::NotAllowed => PinComparison::NotAllowed,
            PinComparisonFfi::FallbackAllowed { single_confirm_allowed } => {
                PinComparison::FallbackAllowed { single_confirm_allowed }
            }
            PinComparisonFfi::CredentialPossessionNotAllowed => {
                PinComparison::CredentialPossessionNotAllowed
            }
        }
    }
}

/// Defines the optimization profile for a connection.
#[derive(uniffi::Enum)]
pub enum OptimizationProfileFfi {
    /// Optimized for high throughput.
    BulkTransfer,
    /// Optimized for low-latency streaming.
    AudioVideoStreaming,
}

impl From<OptimizationProfileFfi> for OptimizationProfile {
    fn from(value: OptimizationProfileFfi) -> Self {
        match value {
            OptimizationProfileFfi::BulkTransfer => OptimizationProfile::BulkTransfer,
            OptimizationProfileFfi::AudioVideoStreaming => OptimizationProfile::AudioVideoStreaming,
        }
    }
}

/// Policy governing authentication for a service connection.
#[derive(uniffi::Record)]
pub struct AuthenticationPolicyFfi {
    /// The required attestation level.
    pub required_attestation_profile: AttestationProfileFfi,
    /// Configuration for PIN-based authentication.
    pub pin_comparison: PinComparisonFfi,
}

impl From<AuthenticationPolicyFfi> for AuthenticationPolicy {
    fn from(value: AuthenticationPolicyFfi) -> Self {
        AuthenticationPolicy::new(
            value.required_attestation_profile.into(),
            value.pin_comparison.into(),
        )
    }
}

/// Configuration for a Nearby service registration.
#[derive(uniffi::Record)]
pub struct ServiceConfigV2Ffi {
    /// The service ID.
    pub service_id: ServiceIdV2Ffi,
    /// The visibility scope.
    pub visibility_scope: VisibilityScopeV2Ffi,
    /// The authorization policy.
    pub authentication_policy: AuthenticationPolicyFfi,
    /// Whether to use unsolicited broadcast.
    pub use_unsolicited_broadcast: bool,
    /// Optional service-specific information.
    pub service_specific_info: Option<Vec<u8>>,
}

impl TryFrom<ServiceConfigV2Ffi> for ServiceConfig {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: ServiceConfigV2Ffi) -> Result<Self, Self::Error> {
        Ok(ServiceConfig::new(
            value.service_id.try_into()?,
            value.visibility_scope.into(),
            value.authentication_policy.into(),
            value.use_unsolicited_broadcast,
            value.service_specific_info,
        ))
    }
}

/// Data extracted from a QR code.
#[derive(uniffi::Record)]
pub struct QrCodeDataFfi {
    /// The raw payload of the QR code.
    pub payload: Vec<u8>,
    /// The timestamp when the QR code was generated or scanned.
    pub timestamp: std::time::SystemTime,
}

impl From<QrCodeData> for QrCodeDataFfi {
    fn from(value: QrCodeData) -> Self {
        QrCodeDataFfi { payload: value.payload().to_vec(), timestamp: value.timestamp() }
    }
}

impl From<QrCodeDataFfi> for QrCodeData {
    fn from(value: QrCodeDataFfi) -> Self {
        QrCodeData::new(value.payload, value.timestamp)
    }
}

/// Configuration for the discovery of a specific service.
#[derive(uniffi::Record)]
pub struct DiscoveryConfigV2Ffi {
    /// The service ID.
    pub service_id: ServiceIdV2Ffi,
    /// The visibility scope.
    pub visibility_scope: VisibilityScopeV2Ffi,
}

impl TryFrom<DiscoveryConfigV2Ffi> for DiscoveryConfig {
    type Error = BetoCoreErrorFfi;

    fn try_from(value: DiscoveryConfigV2Ffi) -> Result<Self, Self::Error> {
        Ok(DiscoveryConfig::new(value.service_id.try_into()?, value.visibility_scope.into()))
    }
}

/// Configuration for a Nearby discovery session.
#[derive(uniffi::Record)]
pub struct SessionConfigV2Ffi {
    /// Whether concurrent sessions with multiple devices are expected.
    pub expect_concurrent_sessions: bool,
    /// Optional unsecured metadata to be broadcast during discovery.
    pub unsecured_metadata: Option<Vec<u8>>,
    /// Optional authentication policy to apply to established sessions.
    pub authentication_policy: Option<AuthenticationPolicyFfi>,
}

impl From<SessionConfigV2Ffi> for SessionConfig {
    fn from(value: SessionConfigV2Ffi) -> Self {
        SessionConfig::new(
            value.expect_concurrent_sessions,
            value.unsecured_metadata,
            value.authentication_policy.map(|p| p.into()),
        )
    }
}

macro_rules! define_nearby_session_v2 {
    (
        $session_doc:literal,
        $session_ffi_name:ident,
        $core_session_trait:ident,
        $handler_doc:literal,
        $handler_ffi_name:ident,
        $auth_result_doc:literal,
        $auth_result_ffi_name:ident
    ) => {
        #[doc = $session_doc]
        #[derive(uniffi::Object)]
        pub struct $session_ffi_name {
            handle: AsyncMutex<Option<Box<dyn $core_session_trait>>>,
        }

        #[doc = $handler_doc]
        #[derive(uniffi::Object)]
        pub struct $handler_ffi_name {
            handler: AsyncMutex<Option<Box<dyn PinCompareHandler<Box<dyn $core_session_trait>>>>>,
        }

        #[uniffi::export(async_runtime = "tokio")]
        impl $handler_ffi_name {
            /// Returns the PIN code to be displayed to the user.
            pub async fn pin_code(&self) -> Result<String, BetoCoreErrorFfi> {
                let handler = self.handler.lock().await;
                if let Some(handler) = handler.as_ref() {
                    Ok(handler.pin_code().to_string())
                } else {
                    Err(BetoCoreErrorFfi::InvalidHandle)
                }
            }

            /// Accepts the PIN code and returns the established session.
            pub async fn accept(&self) -> Result<Arc<$session_ffi_name>, BetoCoreErrorFfi> {
                let mut handler = self.handler.lock().await;
                if let Some(handler) = handler.take() {
                    let session = handler
                        .accept()
                        .map_err(|e| BetoCoreErrorFfi::ConnectionFailure(e.to_string()))?;
                    Ok(Arc::new($session_ffi_name { handle: AsyncMutex::new(Some(session)) }))
                } else {
                    Err(BetoCoreErrorFfi::InvalidHandle)
                }
            }

            /// Rejects the PIN code and terminates the connection attempt.
            pub async fn reject(&self) {
                let mut handler = self.handler.lock().await;
                if let Some(handler) = handler.take() {
                    handler.reject();
                }
            }
        }

        #[doc = $auth_result_doc]
        #[derive(uniffi::Enum)]
        pub enum $auth_result_ffi_name {
            /// Successfully authenticated.
            Authenticated {
                /// The established session.
                session: Arc<$session_ffi_name>,
                /// The PIN code to be displayed.
                pin_code: Option<String>,
                /// Unsecured metadata from the peer.
                unsecured_metadata: Option<Vec<u8>>,
            },
            /// PIN comparison required.
            PinCodeCompareRequired {
                /// Handler for PIN comparison.
                pin_compare_handler: Arc<$handler_ffi_name>,
            },
        }

        impl $auth_result_ffi_name {
            pub(crate) fn from_core(
                result: AuthenticationResult<Box<dyn $core_session_trait>>,
            ) -> Self {
                match result {
                    AuthenticationResult::Authenticated {
                        session,
                        pin_code,
                        unsecured_metadata,
                    } => Self::Authenticated {
                        session: Arc::new($session_ffi_name {
                            handle: AsyncMutex::new(Some(session)),
                        }),
                        pin_code,
                        unsecured_metadata,
                    },
                    AuthenticationResult::PinCodeCompareRequired { pin_compare_handler } => {
                        Self::PinCodeCompareRequired {
                            pin_compare_handler: Arc::new($handler_ffi_name {
                                handler: AsyncMutex::new(Some(pin_compare_handler)),
                            }),
                        }
                    }
                }
            }
        }
    };
}

define_nearby_session_v2!(
    "A client session optimized for small messages (CoAP).",
    SmallMessageClientSessionV2,
    SmallMessageClientSession,
    "A handler for managing the PIN code comparison process on the client side for small messages.",
    SmallMessageClientPinCompareHandlerV2,
    "Represents the result of an authentication attempt for a small-message session.",
    SmallMessageClientAuthenticationResultFfi
);

#[uniffi::export(async_runtime = "tokio")]
impl SmallMessageClientSessionV2 {
    /// Closes the session and releases resources.
    pub async fn close_session(&self) {
        let mut handle = self.handle.lock().await;
        if let Some(handle) = handle.take() {
            handle.close().await;
        }
    }
}

define_nearby_session_v2!(
    "A client session optimized for high bandwidth (HTTP/3).",
    HighBandwidthClientSessionV2,
    HighBandwidthClientSession,
    "A handler for managing the PIN code comparison process for high-bandwidth sessions.",
    HighBandwidthClientPinCompareHandlerV2,
    "Represents the result of an authentication attempt for a high-bandwidth session.",
    HighBandwidthClientAuthenticationResultFfi
);

#[uniffi::export(async_runtime = "tokio")]
impl HighBandwidthClientSessionV2 {
    /// Closes the session and releases resources.
    pub async fn close_session(&self) {
        let mut handle = self.handle.lock().await;
        if let Some(handle) = handle.take() {
            handle.close().await;
        }
    }
}

define_nearby_session_v2!(
    "Represents a server-side session.",
    ServerSessionV2,
    ServerSession,
    "A handler for managing the PIN code comparison process on the server side.",
    ServerPinCompareHandlerV2,
    "Represents the result of an authentication attempt from the server side.",
    ServerAuthenticationResultFfi
);

#[uniffi::export(async_runtime = "tokio")]
impl ServerSessionV2 {
    /// Returns the device information associated with the remote client.
    pub async fn device(&self) -> Result<DeviceInfoV2Ffi, BetoCoreErrorFfi> {
        let handle = self.handle.lock().await;
        if let Some(handle) = handle.as_ref() {
            Ok(handle.device().clone().into())
        } else {
            Err(BetoCoreErrorFfi::InvalidHandle)
        }
    }

    /// Returns the visibility scope under which the remote device was authenticated.
    pub async fn visibility_scope(&self) -> Result<VisibilityScopeV2Ffi, BetoCoreErrorFfi> {
        let handle = self.handle.lock().await;
        if let Some(handle) = handle.as_ref() {
            Ok(handle.visibility_scope().into())
        } else {
            Err(BetoCoreErrorFfi::InvalidHandle)
        }
    }
}

/// Form factor of the device for V2.
#[derive(uniffi::Enum)]
pub enum FormFactorV2Ffi {
    /// Unknown device type.
    Unknown,
    /// Phone.
    Phone,
    /// Tablet.
    Tablet,
    /// Laptop.
    Laptop,
    /// Desktop.
    Desktop,
    /// TV.
    Tv,
    /// Watch.
    Watch,
    /// Auto.
    Automotive,
    /// XR.
    Xr,
}

impl From<FormFactorV2> for FormFactorV2Ffi {
    fn from(value: FormFactorV2) -> Self {
        match value {
            FormFactorV2::Unknown => FormFactorV2Ffi::Unknown,
            FormFactorV2::Phone => FormFactorV2Ffi::Phone,
            FormFactorV2::Tablet => FormFactorV2Ffi::Tablet,
            FormFactorV2::Laptop => FormFactorV2Ffi::Laptop,
            FormFactorV2::Desktop => FormFactorV2Ffi::Desktop,
            FormFactorV2::Tv => FormFactorV2Ffi::Tv,
            FormFactorV2::Watch => FormFactorV2Ffi::Watch,
            FormFactorV2::Automotive => FormFactorV2Ffi::Automotive,
            FormFactorV2::Xr => FormFactorV2Ffi::Xr,
        }
    }
}

/// Device information for V2.
#[derive(uniffi::Record)]
pub struct DeviceInfoV2Ffi {
    /// Unique identifier.
    pub id: u64,
    /// Device name.
    pub name: String,
    /// Whether name is truncated.
    pub is_name_truncated: bool,
    /// Optional profile image URL.
    pub profile_image_url: Option<String>,
    /// Form factor.
    pub form_factor: FormFactorV2Ffi,
}

impl From<DeviceInfoV2> for DeviceInfoV2Ffi {
    fn from(value: DeviceInfoV2) -> Self {
        DeviceInfoV2Ffi {
            id: value.id(),
            name: value.name().raw_device_name().to_string(),
            is_name_truncated: value.name().is_truncated(),
            profile_image_url: value.profile_image_url().map(|s| s.to_string()),
            form_factor: value.form_factor().into(),
        }
    }
}

/// Represents a device discovered during a discovery session.
#[derive(uniffi::Object)]
pub struct DiscoveredDeviceV2 {
    handle: Arc<dyn DiscoveredDevice>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DiscoveredDeviceV2 {
    /// Returns the device information.
    pub fn device_info(&self) -> DeviceInfoV2Ffi {
        self.handle.device_info().clone().into()
    }

    /// Optional service-specific information provided by the discovered service.
    pub fn service_specific_info(&self) -> Option<Vec<u8>> {
        self.handle.service_specific_info().map(|s| s.to_vec())
    }

    /// Creates a new small-message session with this device.
    pub async fn create_small_message_session(
        &self,
        session_config: SessionConfigV2Ffi,
    ) -> Result<SmallMessageClientAuthenticationResultFfi, DeviceToDeviceErrorFfi> {
        let result = self.handle.create_small_message_session(session_config.into()).await?;
        Ok(SmallMessageClientAuthenticationResultFfi::from_core(result))
    }

    /// Creates a new high-bandwidth session with this device.
    pub async fn create_high_bandwidth_session(
        &self,
        optimization_profile: OptimizationProfileFfi,
        session_config: SessionConfigV2Ffi,
    ) -> Result<HighBandwidthClientAuthenticationResultFfi, DeviceToDeviceErrorFfi> {
        let result = self
            .handle
            .create_high_bandwidth_session(optimization_profile.into(), session_config.into())
            .await?;
        Ok(HighBandwidthClientAuthenticationResultFfi::from_core(result))
    }
}

/// A handler for managing a discovery session and receiving discovered devices.
#[derive(uniffi::Object)]
pub struct DiscoveredDeviceHandlerV2 {
    handle: AsyncMutex<Option<Box<dyn DiscoveredDeviceHandler>>>,
    devices_receiver: AsyncMutex<watch::Receiver<Vec<Arc<dyn DiscoveredDevice>>>>,
    device_list_observed: AtomicBool,
}

#[uniffi::export(async_runtime = "tokio")]
impl DiscoveredDeviceHandlerV2 {
    /// Returns a list of `DiscoveredDevice` when they change.
    pub async fn wait_for_discovered_devices_update(&self) -> Option<Vec<Arc<DiscoveredDeviceV2>>> {
        let mut receiver = self.devices_receiver.lock().await;
        if self.device_list_observed.load(Ordering::SeqCst) {
            // Already read the initial state, we need to wait.
            if receiver.changed().await.is_err() {
                return None;
            }
        } else {
            // Mark as observed.
            self.device_list_observed.store(true, Ordering::SeqCst);
        }
        let devices = receiver.borrow_and_update().clone();
        Some(devices.into_iter().map(|d| Arc::new(DiscoveredDeviceV2 { handle: d })).collect())
    }

    /// Stops the discovery operation.
    pub async fn stop(&self) {
        let mut handle = self.handle.lock().await;
        if let Some(handle) = handle.take() {
            handle.close().await;
        }
    }
}

/// A receiver that fires when temporary visibility expires.
#[derive(uniffi::Object)]
pub struct VisibilityExpirationReceiverFfi {
    rx: AsyncMutex<Option<oneshot::Receiver<()>>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl VisibilityExpirationReceiverFfi {
    /// Waits until expiration occurs.
    pub async fn wait_for_expiration(&self) {
        if let Some(rx) = self.rx.lock().await.take() {
            let _ = rx.await;
        }
    }
}

/// A handler for managing a registered service.
#[derive(uniffi::Object)]
pub struct RegisteredServiceV2 {
    handle: Box<dyn RegisteredService>,
}

#[uniffi::export(async_runtime = "tokio")]
impl RegisteredServiceV2 {
    /// Waits for a new server session to be established.
    pub async fn next_session(&self) -> Option<ServerAuthenticationResultFfi> {
        let result = self.handle.clone().next_session().await?;
        Some(ServerAuthenticationResultFfi::from_core(result))
    }

    /// Generates a QR code payload for this service.
    pub async fn get_qr_code_payload(&self) -> QrCodeDataFfi {
        self.handle.get_qr_code_payload().into()
    }

    /// Notifies the service that a QR code from a client has been scanned locally.
    pub async fn on_qr_code_payload(&self, data: QrCodeDataFfi) {
        self.handle.on_qr_code_payload(data.into());
    }

    /// Sets unsecured metadata to be sent to clients before authentication.
    pub async fn set_unsecured_metadata(&self, data: Option<Vec<u8>>) {
        self.handle.set_unsecured_metadata(data);
    }

    /// Unregisters the service and stops advertising.
    pub async fn unregister(&self) {
        self.handle.clone().unregister().await;
    }

    /// Waits until wakeup is observed.
    pub async fn on_wakeup_observed(&self) -> bool {
        let mut rx = self.handle.on_wakeup_observed();
        // unblock if wakeup observed only after changed() resolved to avoid busy loop.
        while rx.changed().await.is_ok() {
            if *rx.borrow() {
                return true;
            }
        }
        false
    }

    /// Makes the service visible publicly temporarily for 10 minutes.
    ///
    /// This is typically used when the user explicitly triggers a "make me discoverable"
    /// action. Returns a receiver that fires when the temporary visibility expires.
    pub async fn request_temporary_public_visibility(
        &self,
    ) -> Result<Arc<VisibilityExpirationReceiverFfi>, DeviceToDeviceErrorFfi> {
        let rx = self.handle.request_temporary_public_visibility().await?;
        Ok(Arc::new(VisibilityExpirationReceiverFfi { rx: AsyncMutex::new(Some(rx)) }))
    }

    /// Cancels a previous request for temporary public visibility.
    pub async fn cancel_temporary_public_visibility(&self) {
        self.handle.cancel_temporary_public_visibility().await;
    }
}

/// Client for managing V2 device-to-device connections.
#[derive(uniffi::Object)]
pub struct D2DClientV2 {
    client: Arc<dyn DeviceToDeviceInteractionClient>,
}

impl D2DClientV2 {
    /// Creates a new D2D client with the specified interaction client.
    pub fn new(client: Arc<dyn DeviceToDeviceInteractionClient>) -> Self {
        Self { client }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl D2DClientV2 {
    /// Registers a service with the specified configuration.
    pub async fn register_service(
        &self,
        service_config: ServiceConfigV2Ffi,
    ) -> Result<Arc<RegisteredServiceV2>, DeviceToDeviceErrorFfi> {
        let config = service_config.try_into().map_err(|e: BetoCoreErrorFfi| {
            DeviceToDeviceErrorFfi::ServiceRegistrationFailure(e.to_string())
        })?;
        let handle = self.client.register_service(config).await?;
        Ok(Arc::new(RegisteredServiceV2 { handle }))
    }

    /// Starts an active discovery process.
    pub async fn start_discovery(
        &self,
        discovery_config: DiscoveryConfigV2Ffi,
    ) -> Result<Arc<DiscoveredDeviceHandlerV2>, DeviceToDeviceErrorFfi> {
        let config = discovery_config.try_into().map_err(|e: BetoCoreErrorFfi| {
            DeviceToDeviceErrorFfi::DiscoveryFailure(e.to_string())
        })?;
        let handle = self.client.start_discovery(config).await?;
        let devices_receiver = handle.discovered_devices();
        Ok(Arc::new(DiscoveredDeviceHandlerV2 {
            handle: AsyncMutex::new(Some(handle)),
            devices_receiver: AsyncMutex::new(devices_receiver),
            device_list_observed: Default::default(),
        }))
    }
}
