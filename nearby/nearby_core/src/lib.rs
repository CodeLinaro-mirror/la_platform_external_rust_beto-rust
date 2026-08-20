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
//
//! Public Beto Core API.
//!
//! This module provides the nearby_core interface for interacting with the Nearby Presence
//! and Nearby Connections protocol,
//! enabling applications to discover, connect, and exchange data with nearby devices.
mod analytics;
/// Public Beto Core API.
pub mod api;
mod discovery;

#[cfg(feature = "test-utils")]
#[allow(missing_docs, private_interfaces, private_bounds)]
pub mod medium;
#[cfg(not(feature = "test-utils"))]
mod medium;
/// Implementation of the BetoCoreService for the V2 API.
pub mod service;
mod service_registration;
mod session;
/// Types and traits for managing device system state (screen, etc).
pub mod system_state;
pub use analytics::init_telemetry_client;
pub use analytics::telemetry_client::TelemetryClient;
pub use api::*;
use identity_manager::errors::IdentityManagerError;
use std::fmt::Debug;
use thiserror::Error;

/// Represents errors that can occur during Beto Core operations.
#[derive(Error, Debug)]
pub enum BetoCoreError {
    /// The handle is invalid or not properly initialized.
    #[error("Invalid Handle")]
    InvalidHandle,
    /// Failed to start or update device discovery.
    #[error("failed to start/update discovery: {0}")]
    DiscoveryFailure(String),
    /// Failed to start or update device broadcasting.
    #[error("failed to start/update broadcast: {0}")]
    BroadcastFailure(String),
    /// Failed to initialize the Beto Core Service.
    #[error("failed to initialize Beto Core Service: {0}")]
    InitializationError(String),
    /// Failed to connect to a device.
    #[error("failed to connect: {0}")]
    ConnectionFailure(String),
    /// Failed to look up the physical device.
    #[error("failed to look up the physical device: ID {0:?}")]
    PhysicalDeviceLookup(u64),
    /// Tries to send a payload while the channel is unsecured.
    #[error("Tries to send payload while the channel is unsecured handle {0:?}.")]
    TrySendPayloadOverUnsecuredChannel(u64),
    /// Failed to update bandwidth requirement.
    ///
    /// This error indicates a failure when attempting to update the bandwidth requirement,
    /// for example, if the requested medium is unavailable or the negotiation failed.
    #[error("Bandwidth requirement update failed:  {0}.")]
    BandwidthRequirementUpdate(String),
    /// Identity manager error.
    #[error("Identity manager error: {0}")]
    IdentityManagerError(#[from] IdentityManagerError),
}
/// Error indicating that a subscription has already been made.
#[derive(Debug)]
pub struct AlreadySubscribed {}

#[cfg(test)]
#[allow(unused_results)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::panic)]
mod fakes;

#[cfg(test)]
#[allow(unused_results)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    dead_code
)]
mod tests;
