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
// limitations under the License.

use crate::api::{MdnsApi, MdnsDiscoveryEvent, MdnsServiceInfoKey};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

/// The registration state of a Virtual mDNS device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegistrationState {
    /// Currently active registrations on this device.
    pub services: HashMap<MdnsServiceInfoKey, (u16, HashMap<String, String>)>,
}

/// The discovery state of a Virtual mDNS device.
#[derive(Clone, Debug, Default)]
pub struct DiscoveryState {
    /// Currently active discoveries on this device, mapped by service type.
    pub discoveries: HashMap<String, mpsc::UnboundedSender<MdnsDiscoveryEvent>>,
}

/// Trait representing a virtual mDNS device that can be registered in the environment.
pub trait VirtualMdnsDevice: MdnsApi + Send + Sync {
    /// Returns the IP address of this device, if assigned.
    fn ip(&self) -> Option<IpAddr>;

    /// Sets the IP address of this device.
    fn set_ip(&self, ip: IpAddr);

    /// Returns a watch receiver for the registration state.
    fn registration_state_rx(&self) -> watch::Receiver<RegistrationState>;

    /// Returns a watch receiver for the discovery state.
    fn discovery_state_rx(&self) -> watch::Receiver<DiscoveryState>;
}

/// Trait defining the mDNS simulation environment operations.
pub trait MdnsEnvironment: Send + Sync {
    /// Registers a VirtualMdnsDevice in the environment on a specific SSID, returning its assigned IP.
    fn register_device(
        &self,
        device: Arc<dyn VirtualMdnsDevice>,
        ssid: String,
        device_id: u64,
    ) -> IpAddr;

    /// Unregisters a VirtualMdnsDevice from the environment.
    fn unregister_device(&self, ip: IpAddr);

    /// Returns the VirtualNetworkRouting associated with this environment.
    fn routing(&self) -> Arc<unified_protocol_common_virtual_network::VirtualNetworkRouting>;
}

/// Device implementation of Virtual mDNS.
pub mod device;
/// Environment/Hub implementation of Virtual mDNS.
pub mod environment;

pub use device::VirtualMdnsApi;
pub use environment::VirtualMdnsHub;
