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

use async_trait::async_trait;
use std::{collections::HashMap, sync::Arc, vec::Vec};

/// A foreign function interface for mDNS operations.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait MdnsFfi: Send + Sync + std::fmt::Debug {
    /// Starts a mDNS discovery.
    fn start_discovery(
        &self,
        request: MdnsDiscoveryRequestFfi,
    ) -> Result<Arc<dyn MdnsDiscoveryHandleFfi>, MdnsDiscoveryErrorFfi>;

    /// Starts a mDNS registration.
    fn start_registration(
        &self,
        request: MdnsRegistrationRequestFfi,
    ) -> Result<Arc<dyn MdnsRegistrationHandleFfi>, MdnsRegistrationErrorFfi>;
}

/// Errors that can occur when starting or stopping a discovery.
#[derive(uniffi::Error, thiserror::Error, Debug, Clone, Eq, PartialEq)]
pub enum MdnsDiscoveryErrorFfi {
    /// Discovery failed to start.
    #[error("Discovery failed to start.")]
    StartDiscoveryFailed,
    /// Discovery failed to stop.
    #[error("Discovery failed to stop.")]
    StopDiscoveryFailed,
}

/// Errors that can occur during explicit service resolution.
#[derive(uniffi::Enum, Debug, Clone, Eq, PartialEq)]
pub enum MdnsServiceInfoResolvingErrorFfi {
    /// Service info callback registration failed.
    ServiceInfoCallbackRegistrationFailed { service_name: String, service_type: String },

    /// Resolve failed.
    ResolveFailed { service_name: String, service_type: String, error_code: i32 },
}

/// Synchronous errors for service info operations.
#[derive(uniffi::Error, thiserror::Error, Debug, Clone, Eq, PartialEq)]
pub enum MdnsServiceInfoErrorFfi {
    #[error("Service not found in cache")]
    NotFound,

    #[error("Already processing")]
    AlreadyProcessing,

    #[error("Operation not supported on this API level")]
    NotSupported,

    #[error("Internal FFI error")]
    Internal,
}

/// Synchronous errors for service info operations.
/// A handle for a mDNS discovery operation.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait MdnsDiscoveryHandleFfi: Send + Sync + std::fmt::Debug {
    /// Returns the next discovery event, or `None` if the discovery has stopped.
    async fn event(&self) -> Option<MdnsDiscoveryEventFfi>;

    /// Requests to resolve a service. The result will be sent as an event.
    async fn resolve(&self, key: MdnsServiceInfoKeyFfi) -> Result<(), MdnsServiceInfoErrorFfi>;

    /// Requests to stop an ongoing resolution for a service.
    async fn stop_resolving(
        &self,
        key: MdnsServiceInfoKeyFfi,
    ) -> Result<(), MdnsServiceInfoErrorFfi>;

    /// Stops the discovery.
    async fn stop_discovery(&self) -> Result<(), MdnsDiscoveryErrorFfi>;
}

/// A request to discover mDNS services.
#[derive(uniffi::Record, Clone, Default, PartialEq, Debug, Eq)]
pub struct MdnsDiscoveryRequestFfi {
    /// The service type to discover, e.g., "_http._tcp".
    pub service_type: String,
}
/// A key that uniquely identifies a discovered mDNS service.
#[derive(uniffi::Record, PartialEq, Clone, Debug, Eq, Hash)]
pub struct MdnsServiceInfoKeyFfi {
    /// The name of the service.
    pub service_name: String,
    /// The type of the service.
    pub service_type: String,
}

/// An event that can occur during a mDNS discovery.
#[derive(uniffi::Enum, Clone, Debug)]
pub enum MdnsDiscoveryEventFfi {
    /// A service has been found, but not yet resolved.
    ServiceFound { key: MdnsServiceInfoKeyFfi },
    /// A service has been successfully resolved.
    ServiceResolved { key: MdnsServiceInfoKeyFfi, result: MdnsResultFfi },
    /// A service has been lost.
    ServiceLost { key: MdnsServiceInfoKeyFfi },
    /// Resolution failed for a service.
    ResolutionFailed { key: MdnsServiceInfoKeyFfi, error: MdnsServiceInfoResolvingErrorFfi },
}

/// The result of a mDNS discovery.
#[derive(uniffi::Record, Clone, Debug)]
pub struct MdnsResultFfi {
    /// The name of the service.
    pub service_name: String,
    /// The service type (e.g., "_http._tcp").
    pub service_type: String,
    /// The hostname or IP address of the service.
    pub host_name: String,
    /// The host address of the service.
    pub host_address: Vec<String>,
    /// The port number the service is running on.
    pub port: u16,
    /// TXT record attributes as key-value pairs.
    pub attributes: HashMap<String, Vec<u8>>,
}

/// A request to register a mDNS service.
#[derive(uniffi::Record, Clone, Default, PartialEq, Debug, Eq)]
pub struct MdnsRegistrationRequestFfi {
    /// The name of the service.
    pub service_name: String,
    /// The service type (e.g., "_http._tcp").
    pub service_type: String,
    /// The port number the service is running on.
    pub port: u16,
    /// TXT record attributes as key-value pairs.
    pub attributes: HashMap<String, String>,
}

/// Errors that can occur when starting an registration.
#[derive(uniffi::Error, thiserror::Error, Debug, Clone, Eq, PartialEq)]
pub enum MdnsRegistrationErrorFfi {
    /// Registration failed.
    #[error("Registration failed.")]
    RegistrationFailed,
    /// Unregistration failed.
    #[error("Unregistration failed.")]
    UnregistrationFailed,
}

/// A handle for managing a mDNS registration.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait MdnsRegistrationHandleFfi: Send + Sync + std::fmt::Debug {
    /// Returns the next registration event, or `None` if the registration has been stopped.
    async fn event(&self) -> Option<MdnsRegistrationEventFfi>;
    /// Stops the registration.
    async fn stop_registration(&self) -> Result<(), MdnsRegistrationErrorFfi>;
}
/// An event that can occur during a mDNS registration.
#[derive(uniffi::Enum, Clone, Debug, Eq, PartialEq)]
pub enum MdnsRegistrationEventFfi {
    /// Registration failed.
    RegistrationFailed,
    /// Service has been registered.
    ServiceRegistered,
    /// Service has been unregistered.
    ServiceUnregistered,
    /// Unregistration failed.
    UnregistrationFailed,
}
