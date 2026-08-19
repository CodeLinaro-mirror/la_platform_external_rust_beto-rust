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

//! In-memory Virtual Wi-Fi Aware (NAN) setup and environment simulation.

#![allow(clippy::unwrap_used)]

/// Device implementation of Virtual Wi-Fi Aware.
pub mod device;
/// Environment/Hub implementation of Virtual Wi-Fi Aware.
pub mod environment;

pub use device::VirtualWifiAwareMedium;
pub use environment::VirtualWifiAwareHub;

use crate::{
    WifiAwareConnection, WifiAwareConnectionConfig, WifiAwareError, WifiAwareMedium, WifiAwarePeer,
};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

/// State of an active Publish session.
#[derive(Clone, Debug)]
pub struct PublishState {
    /// Service name of the publish.
    pub service_name: String,
    /// SSI service info metadata.
    pub service_info: Vec<u8>,
    /// Port of the publisher.
    pub port: Option<u16>,
    /// Connection configuration.
    pub connection_config: Option<WifiAwareConnectionConfig>,
    /// Channel to send incoming connections to.
    pub connection_tx: mpsc::Sender<Box<dyn WifiAwareConnection>>,
}

/// State of an active Subscribe session.
#[derive(Clone, Debug)]
pub struct SubscribeState {
    /// Service name to subscribe to.
    pub service_name: String,
    /// Channel to receive discovered peers over.
    pub peer_tx: mpsc::Sender<WifiAwarePeer>,
}

/// Active connection request.
#[derive(Clone, Debug)]
pub struct ConnectionRequest {
    /// Hardware/Peer handle of target publisher.
    pub peer_handle_id: i64,
    /// Port number requested.
    pub port: u16,
    /// Connection configuration.
    pub config: WifiAwareConnectionConfig,
    /// Responder side response channel.
    pub response_tx: mpsc::Sender<Result<Box<dyn WifiAwareConnection>, WifiAwareError>>,
}

/// Total simulation state of a Virtual Wi-Fi Aware device.
#[derive(Clone, Debug, Default)]
pub struct VirtualWifiAwareDeviceState {
    /// Active publish configurations.
    pub publishes: HashMap<String, PublishState>,
    /// Active subscribe configurations.
    pub subscribes: HashMap<String, SubscribeState>,
    /// Pending connection requests.
    pub connection_requests: Vec<ConnectionRequest>,
}

/// Trait representing a virtual Wi-Fi Aware device that can be registered in the environment.
pub trait VirtualWifiAwareDevice: WifiAwareMedium + Send + Sync {
    /// Returns the unique u64 ID of this device.
    fn id(&self) -> u64;

    /// Returns the local IP address of the device.
    fn local_ip(&self) -> IpAddr;

    /// Sets the local IP address of the device.
    fn set_ip(&self, ip: IpAddr);

    /// Returns a watch receiver for the device's state.
    fn state_rx(&self) -> watch::Receiver<VirtualWifiAwareDeviceState>;

    /// Clears any pending connection requests from this device's state.
    fn clear_connection_requests(&self);
}

/// Trait defining the Wi-Fi Aware simulation environment operations.
pub trait WifiAwareEnvironment: Send + Sync {
    /// Configures whether the environment should automatically complete setup.
    /// By default, this is true. Setting it to false allows testing cancellation.
    fn set_auto_setup(&self, allow: bool);

    /// Registers a VirtualWifiAwareDevice in the environment.
    fn register_device(&self, device: Arc<dyn VirtualWifiAwareDevice>);

    /// Unregisters a VirtualWifiAwareDevice from the environment.
    fn unregister_device(&self, id: u64);

    /// Returns the VirtualNetworkRouting associated with this environment.
    fn routing(&self) -> Arc<unified_protocol_common_virtual_network::VirtualNetworkRouting>;
}
