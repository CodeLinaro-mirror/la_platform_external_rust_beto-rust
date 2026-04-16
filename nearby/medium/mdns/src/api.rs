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

//! Defines the core traits and types for mDNS operations.
use async_trait::async_trait;
use std::collections::HashMap;
use thiserror::Error;
use tokio::sync::mpsc::UnboundedReceiver;

/// The core mDNS API trait for platform-independent operations.
#[async_trait]
pub trait MdnsApi: Send + Sync {
    /// Gets a platform-specific `MdnsApi` implementation.
    fn get() -> Result<Self, MdnsLibError>
    where
        Self: Sized;

    /// Starts discovering mDNS services of a given type.
    async fn start_discovery(
        &self,
        request: MdnsDiscoveryRequest,
    ) -> Result<Box<dyn MdnsDiscoveryHandle>, MdnsDiscoveryError>;

    /// Registers an mDNS service.
    async fn start_registration(
        &self,
        request: MdnsRegistrationRequest,
    ) -> Result<Box<dyn MdnsRegistrationHandle>, MdnsRegistrationError>;
}

/// A handle for an ongoing mDNS discovery operation.
#[async_trait]
pub trait MdnsDiscoveryHandle: Send + Sync {
    /// Returns a receiver for discovery events.
    fn events(&mut self) -> Result<UnboundedReceiver<MdnsDiscoveryEvent>, MdnsDiscoveryError>;
    /// Stops an ongoing mDNS service discovery.
    async fn stop_discovery(self: Box<Self>) -> Result<(), MdnsDiscoveryError>;
}

/// A handle for an ongoing mDNS registration operation.
#[async_trait]
pub trait MdnsRegistrationHandle: Send + Sync {
    /// Unregisters a previously registered mDNS service.
    async fn stop_registration(self: Box<Self>) -> Result<(), MdnsRegistrationError>;
}

/// A request to discover mDNS services.
#[derive(PartialEq, Clone, Default, Debug, Eq)]
pub struct MdnsDiscoveryRequest {
    /// The service type to discover, e.g., "_http._tcp".
    pub service_type: String,
    /// Optional: The list of the local IP addresses.
    /// TODO: implement mDNS discovery on specified network with input ip addresses.
    pub addresses: Option<Vec<String>>,
}

/// A request to register an mDNS service.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct MdnsRegistrationRequest {
    /// The name of the service to register.
    pub service_name: String,
    /// The type of the service to register, e.g., "_http._tcp".
    pub service_type: String,
    /// The port on which the service is available.
    pub port: u16,
    /// A map of attributes to include in the TXT record of the service.
    pub attributes: HashMap<String, String>,
    /// Optional: The list of the local IP addresses.
    /// TODO: implement mDNS registration on specified network with input ip addresses.
    pub addresses: Option<Vec<String>>,
}

/// A key that uniquely identifies a discovered mDNS service.
#[derive(PartialEq, Clone, Debug, Eq, Hash)]
pub struct MdnsServiceInfoKey {
    /// The name of the service.
    pub service_name: String,
    /// The type of the service.
    pub service_type: String,
}

/// An event related to mDNS service discovery.
#[derive(Clone, Debug)]
pub enum MdnsDiscoveryEvent {
    /// A service has been discovered.
    Discovered {
        /// The key of the discovered service.
        key: MdnsServiceInfoKey,
        /// The details of the discovered service.
        result: MdnsResult,
    },
    /// A previously discovered service is no longer available.
    Lost {
        /// The key of the lost service.
        key: MdnsServiceInfoKey,
    },
}

impl MdnsDiscoveryEvent {
    /// Returns the key of the service associated with the event.
    pub fn key(&self) -> &MdnsServiceInfoKey {
        match self {
            MdnsDiscoveryEvent::Discovered { key, .. } | MdnsDiscoveryEvent::Lost { key } => key,
        }
    }
}

/// The result of an mDNS service discovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdnsResult {
    /// The hostname or IP address of the service.
    pub host_name: String,
    /// The host address of the service.
    pub host_address: Vec<String>,
    /// The port number the service is running on.
    pub port: u16,
    /// TXT record attributes as key-value pairs.
    /// Retrieve attributes as a map of String keys to byte-array values.
    pub attributes: HashMap<String, Vec<u8>>,
}

/// Errors that can occur during mDNS service discovery.
#[derive(Error, Debug, Clone, Eq, PartialEq)]
pub enum MdnsDiscoveryError {
    /// Discovery failed to start.
    #[error("Failed to start discovery.")]
    StartDiscoveryFailed,
    /// Discovery failed to stop.
    #[error("Failed to stop discovery.")]
    StopDiscoveryFailed,
    /// Events can only be subscribed to once.
    #[error("Events can only be subscribed to once")]
    ShouldBeCalledOnlyOnce,
}

/// Errors that can occur during mDNS service registration.
#[derive(Error, Debug, Clone, Eq, PartialEq)]
pub enum MdnsRegistrationError {
    /// Registration failed.
    #[error("Registration failed.")]
    RegistrationFailed,
    /// Service unregistration failed.
    #[error("Unregistration failed.")]
    UnregistrationFailed,
}

/// Enum representing potential errors during mDNS operations.
#[derive(Error, Debug, Eq, PartialEq)]
pub enum MdnsLibError {
    /// The lib is not initialized.
    #[error("mDNS lib needs to be initialized.")]
    NotInitialized,
    /// An internal error occurred.
    #[error("Internal error.")]
    InternalError,
}
