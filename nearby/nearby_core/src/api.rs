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
//! The main entry point is the [`crate::DeviceToDeviceInteractionClient`] trait, which provides
//! methods for discovering nearby devices, registering services for discovery, and
//! establishing secure communication channels.
//!
//! # Main Components
//! - [`crate::DeviceToDeviceInteractionClient`]: The primary interface for all D2D operations.
//! - [`DeviceInfo`]: Represents a discovered nearby device.
//! - [`Session`]: Represents an established connection with a device (Client or Server side).
//! - [`crate::ServiceConfig`]: Configuration for registering a local service.
//! - [`crate::SessionConfig`]: Configuration for a discovery or connection session.

#[cfg(not(any(feature = "blaze", feature = "soong")))]
mod coap;
mod discovery;
mod http;
mod registration;
mod session;

pub use crate::service_v2;
use async_trait::async_trait;
#[cfg(not(any(feature = "blaze", feature = "soong")))]
pub use coap::*;
pub use discovery::*;
pub use http::*;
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

/// Data extracted from a QR code, used for out-of-band authentication.
///
/// QR codes can be used to simplify the connection process by providing a secure
/// way to exchange initial connection parameters (like public keys) out-of-band.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrCodeData {
    /// The raw payload of the QR code.
    payload: Vec<u8>,
    /// The timestamp when the QR code was generated or scanned.
    timestamp: SystemTime,
}

impl QrCodeData {
    /// Creates a new `QrCodeData` instance.
    pub fn new(payload: Vec<u8>, timestamp: SystemTime) -> QrCodeData {
        QrCodeData { payload, timestamp }
    }

    /// Returns the raw payload of the QR code.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// Returns the timestamp associated with the QR code.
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
    form_factor: FormFactor,
}

impl DeviceInfo {
    /// Creates a new Device instance.
    #[allow(unused)]
    pub(crate) fn new(
        id: u64,
        name: String,
        is_name_truncated: bool,
        profile_image_url: Option<String>,
        form_factor: FormFactor,
    ) -> Self {
        Self { id, name: DeviceName::new(name, is_name_truncated), profile_image_url, form_factor }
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

    /// Returns the type of the device.
    pub fn form_factor(&self) -> FormFactor {
        self.form_factor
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
}
