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
// See the License for the specific language governing permissions and
// limitations under the License.

/// Device implementation of Virtual Wi-Fi Direct.
pub mod device;
/// Environment/Hub implementation of Virtual Wi-Fi Direct.
pub mod environment;

pub use device::VirtualWifiDirectMedium;
pub use environment::VirtualWifiDirectHub;

use crate::WifiDirectMedium;
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::watch;

/// Represents a simulated Wi-Fi Direct group.
#[derive(Clone, Debug)]
pub struct VirtualWfdGroup {
    /// The SSID of the group.
    pub ssid: String,
    /// The passphrase of the group.
    pub passphrase: String,
    /// The IP address of the group owner.
    pub owner_ip: IpAddr,
    /// The frequency in MHz.
    pub frequency_mhz: u16,
}

/// The state of a simulated Wi-Fi Direct device.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum WifiDirectState {
    /// No group or active operation.
    #[default]
    None,
    /// Device is attempting to create a group as Group Owner (GO).
    AttemptingGroupOwner {
        /// SSID of the group.
        ssid: String,
        /// Passphrase of the group.
        passphrase: String,
    },
    /// Actively hosting a WFD group as the owner.
    GroupOwner {
        /// SSID of the group.
        ssid: String,
        /// Passphrase of the group.
        passphrase: String,
        /// IP address of the owner.
        owner_ip: IpAddr,
        /// Frequency in MHz.
        frequency_mhz: u16,
    },
    /// Device is attempting to join a group as a Group Client (GC).
    AttemptingGroupClient {
        /// SSID of the group we want to join.
        ssid: String,
    },
    /// Actively connected to a WFD group as a client.
    GroupClient {
        /// SSID of the group we joined.
        ssid: String,
        /// Our client IP address.
        client_ip: IpAddr,
        /// Interface name.
        interface_name: String,
    },
}

/// Trait representing a virtual Wi-Fi Direct device that can be registered in the environment.
pub trait VirtualWifiDirectDevice: WifiDirectMedium {
    /// Returns the unique u64 ID of this device.
    fn id(&self) -> u64;

    /// Returns the local IP address of the device.
    fn local_ip(&self) -> IpAddr;

    /// Sets the local IP address of the device.
    fn set_ip(&self, ip: IpAddr);

    /// Sets the state of the device from the environment.
    fn set_state(&self, state: WifiDirectState);

    /// Returns a watch receiver for the device's state.
    fn state(&self) -> watch::Receiver<WifiDirectState>;
}

/// Trait defining the Wi-Fi Direct simulation environment operations.
pub trait WifiDirectEnvironment: Send + Sync {
    /// Configures whether the environment should automatically complete GO/GC setup.
    /// By default, this is true. Setting it to false allows testing cancellation.
    fn set_auto_setup(&self, allow: bool);

    /// Registers a VirtualWifiDirectDevice in the environment.
    fn register_device(&self, device: Arc<dyn VirtualWifiDirectDevice>);

    /// Unregisters a VirtualWifiDirectDevice from the environment.
    fn unregister_device(&self, id: u64);

    /// Retrieves a Wi-Fi Direct group by its SSID.
    fn get_wfd_group(&self, ssid: &str) -> Option<VirtualWfdGroup>;

    /// Returns the VirtualNetworkRouting associated with this environment.
    fn routing(&self) -> Arc<unified_protocol_common_virtual_network::VirtualNetworkRouting>;
}
