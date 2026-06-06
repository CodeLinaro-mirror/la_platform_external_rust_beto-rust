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
mod provider;
#[cfg(any(test, feature = "test-util"))]
use mockall::automock;
use tokio::sync::watch;
pub(crate) type SystemStateProviderImpl = provider::SystemStateProviderImpl;
/// Represents the current state of the device's screen.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
#[allow(unused)]
pub enum ScreenState {
    /// The screen is on and unlocked.
    Unlocked,
    /// The screen is on but locked.
    Locked,
    /// The screen is off.
    #[default]
    Off,
}
/// Represents the current state of the device's network connectivity.
///
/// This information can be used to make decisions about which network mediums to use.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NetworkState {
    pub(crate) is_restricted: bool,
    pub(crate) is_online: bool,
    pub(crate) is_congested: bool,
    pub(crate) is_metered: bool,
    pub(crate) is_wifi_connected: bool,
}
impl Default for NetworkState {
    fn default() -> Self {
        Self {
            is_restricted: false,
            is_online: true,
            is_congested: false,
            is_metered: false,
            is_wifi_connected: false,
        }
    }
}
#[allow(unused)]
impl NetworkState {
    /// Creates a new `NetworkState` struct.
    pub fn new(
        is_restricted: bool,
        is_online: bool,
        is_congested: bool,
        is_metered: bool,
        is_wifi_connected: bool,
    ) -> Self {
        Self { is_restricted, is_online, is_congested, is_metered, is_wifi_connected }
    }
    /// Returns `true` if the current network is a restricted network (e.g., a captive portal).
    pub fn is_restricted(&self) -> bool {
        self.is_restricted
    }
    /// Returns `true` if the current network has access to the Internet.
    pub fn is_online(&self) -> bool {
        self.is_online
    }
    /// Returns `true` if the current network is congested.
    pub fn is_congested(&self) -> bool {
        self.is_congested
    }
    /// Returns `true` if the current network is metered.
    pub fn is_metered(&self) -> bool {
        self.is_metered
    }
    /// Returns `true` if the device is currently connected to a Wi-Fi network.
    pub fn is_wifi_connected(&self) -> bool {
        self.is_wifi_connected
    }
}
/// A trait for providing real-time system state information.
///
/// This abstraction allows the core logic to react to changes in the device's state,
/// such as the screen turning on or off, or the network connection changing.
#[cfg_attr(any(test, feature = "test-util"), automock)]
pub trait SystemStateProvider: Send + Sync {
    /// Returns a `watch::Receiver` that emits updates whenever the screen state changes.
    fn observe_screen_state(&self) -> watch::Receiver<ScreenState>;
}
