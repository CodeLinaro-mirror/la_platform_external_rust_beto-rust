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

//! This module provides the public API for the Nearby Device-to-Device (D2D) connection system.
//!
//! The main entry point is the [`DeviceToDeviceInteractionClient`] trait, which provides
//! methods for discovering nearby devices, registering services for discovery, and
//! establishing secure communication channels.
//!
//! # Main Components
//! - [`DeviceToDeviceInteractionClient`]: The primary interface for all D2D operations.
//! - [`DeviceInfo`]: Represents a discovered nearby device.
//! - [`Session`]: Represents an established connection with a device (Client or Server side).
//! - [`ServiceConfig`]: Configuration for registering a local service.
//! - [`SessionConfig`]: Configuration for a discovery or connection session.

mod discovery;
mod http;
mod registration;
mod session;

pub use crate::service;
use async_trait::async_trait;
pub use discovery::*;
pub use http::*;
use identity_manager::{
    api::SettingsChangesReceiver,
    types::{IdentityProviderConfig, Settings},
};
pub use registration::*;
pub use session::*;
use std::fmt::Debug;
use std::time::SystemTime;
use thiserror::Error;
pub use unified_protocol_common::*;

/// Client for managing device-to-device connections.
///
/// This trait defines the core functionality for both discovery (finding other devices)
/// and registration (making the current device discoverable).
#[async_trait]
pub trait DeviceToDeviceInteractionClient: Send + Sync {
    /// Registers a service with the specified configuration.
    ///
    /// This makes the current device discoverable to others looking for the specified service ID.
    /// Returns a [`RegisteredService`] object which can be used to manage the registration
    /// and receive incoming connection requests.
    async fn register_service(
        &self,
        service_config: ServiceConfig,
    ) -> Result<Box<dyn RegisteredService>, DeviceToDeviceError>;

    /// Starts an active discovery process.
    ///
    /// This method initiates the search for nearby devices matching the criteria in `session_config`.
    /// Returns a [`DiscoveredDeviceHandler`] to manage the discovery session.
    async fn start_discovery(
        &self,
        discovery_config: DiscoveryConfig,
    ) -> Result<Box<dyn DiscoveredDeviceHandler>, DeviceToDeviceError>;
}

/// Client for managing identity operations in V2.
#[async_trait]
pub trait IdentityManagerClient: Send + Sync {
    /// Registers an identity provider.
    fn register_identity_provider(
        &self,
        provider: Box<dyn identity_provider::api::IdentityProvider>,
        config: IdentityProviderConfig,
    );

    /// Unregisters an identity provider.
    async fn unregister_identity_provider(
        &self,
        provider_name: unified_protocol_common::ProviderName,
    );

    /// Updates the local settings.
    async fn set_settings(&self, settings: Settings) -> Result<(), crate::BetoCoreError>;

    /// Gets the local settings.
    fn get_settings(&self) -> Result<Settings, crate::BetoCoreError>;

    /// Subscribes to settings change updates stream.
    /// Returns an asynchronous channel changes receiver. When this receiver is dropped, the subscription closes safely.
    fn subscribe_to_settings_changes(&self) -> SettingsChangesReceiver;

    /// Forgets a peer device by its unique record ID.
    async fn forget_saved_device(&self, record_id: u64) -> Result<(), crate::BetoCoreError>;
}

/// Data exchanged via out-of-band channels, used for out-of-band authentication.
///
/// Out-of-band discovery payloads can be used to simplify the connection process by providing a secure
/// way to exchange initial connection parameters (like public keys) out-of-band over mediums like QR code or NFC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutOfBandDiscoveryPayload {
    /// The raw payload exchanged out-of-band.
    payload: Vec<u8>,
    /// The timestamp when the out-of-band payload was generated or scanned.
    timestamp: SystemTime,
}

impl OutOfBandDiscoveryPayload {
    /// Creates a new `OutOfBandDiscoveryPayload` instance.
    pub fn new(payload: Vec<u8>, timestamp: SystemTime) -> OutOfBandDiscoveryPayload {
        OutOfBandDiscoveryPayload { payload, timestamp }
    }

    /// Returns the raw payload.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// Returns the timestamp associated with the payload.
    pub fn timestamp(&self) -> SystemTime {
        self.timestamp
    }
}

/// Represents a nearby device information. It could come from discovery or incoming connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// The unique identifier of the device within the current discovery session.
    id: u64,
    /// The human-readable name of the device.
    name: DeviceName,
    /// An optional URL to an image representing the device.
    profile_image_url: Option<String>,
    /// Form factor of the device (e.g., Phone, Tablet, Laptop).
    form_factor: DeviceType,
    /// The visibility scope of the device.
    visibility_scope: VisibilityScope,
}

impl DeviceInfo {
    /// Creates a new Device instance.
    pub fn new(
        id: u64,
        name: String,
        is_name_truncated: bool,
        profile_image_url: Option<String>,
        form_factor: DeviceType,
        visibility_scope: VisibilityScope,
    ) -> Self {
        Self {
            id,
            name: DeviceName::new(name, is_name_truncated),
            profile_image_url,
            form_factor,
            visibility_scope,
        }
    }

    /// Returns the unique identifier of the device.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Returns the name of the device.
    pub fn name(&self) -> &DeviceName {
        &self.name
    }

    /// Returns the optional profile image URL of the device.
    pub fn profile_image_url(&self) -> Option<&str> {
        self.profile_image_url.as_deref()
    }

    /// Returns the form factor of the device.
    pub fn form_factor(&self) -> DeviceType {
        self.form_factor
    }

    /// Returns the visibility scope of the device.
    pub fn visibility_scope(&self) -> VisibilityScope {
        self.visibility_scope
    }
}

impl Default for DeviceInfo {
    fn default() -> Self {
        Self {
            id: 0,
            name: Default::default(),
            profile_image_url: None,
            form_factor: Default::default(),
            visibility_scope: VisibilityScope::SelfScope,
        }
    }
}

/// Error returned by device-to-device interaction operations.
#[derive(Error, Debug)]
pub enum DeviceToDeviceError {
    /// Failed to start or update device discovery.
    #[error("failed to start/update discovery: {0}")]
    DiscoveryFailure(String),
    /// Failed to register a service.
    #[error("failed to register service: {0}")]
    ServiceRegistrationFailure(String),
    /// Failed to establish or update a connection.
    #[error("connection failure: {0}")]
    ConnectionFailure(String),
    /// Operation was cancelled by the caller.
    #[error("Operation cancelled")]
    Cancelled,
    /// Failed in transport layer.
    #[error("Transport failure: {0}")]
    TransportFailure(String),
}
