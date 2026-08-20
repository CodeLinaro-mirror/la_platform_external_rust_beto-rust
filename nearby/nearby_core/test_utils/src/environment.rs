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

//! In-memory simulated network environment and hub coordinator.

use crate::device::DeviceSimulator;
use crate::virtual_nfc::VirtualNfcHub;
use ble::virtual_ble::BleEnvironment;
use mdns::virtual_mdns::{MdnsEnvironment, VirtualMdnsDevice};
use std::sync::Arc;
use wifi_aware::virtual_aware::{VirtualWifiAwareDevice, WifiAwareEnvironment};
use wifi_direct::virtual_wfd::{VirtualWifiDirectDevice, WifiDirectEnvironment};

/// The simulated multi-medium environment that coordinates BLE, mDNS, Wifi Aware,
/// Wifi Direct, and NFC networks, facilitating communication between registered simulators.
pub struct Environment {
    wifi_aware: Arc<dyn WifiAwareEnvironment>,
    wifi_direct: Arc<dyn WifiDirectEnvironment>,
    mdns: Arc<dyn MdnsEnvironment>,
    ble: Arc<dyn BleEnvironment>,
    nfc: Arc<VirtualNfcHub>,
}

impl Default for Environment {
    fn default() -> Self {
        Self::new()
    }
}

impl Environment {
    /// Creates a new, isolated virtual environment with separate hubs for all communication mediums.
    pub fn new() -> Self {
        Self {
            wifi_aware: wifi_aware::virtual_aware::VirtualWifiAwareHub::new(),
            wifi_direct: wifi_direct::virtual_wfd::VirtualWifiDirectHub::new(),
            mdns: mdns::virtual_mdns::VirtualMdnsHub::new(),
            ble: ble::virtual_ble::VirtualBleHub::new(),
            nfc: Arc::new(VirtualNfcHub::new()),
        }
    }

    /// Exposes the virtual NFC Hub of this environment.
    pub fn nfc(&self) -> Arc<VirtualNfcHub> {
        self.nfc.clone()
    }

    /// Simulates a physical NFC tap gesture connecting an initiator device to a responder device.
    pub fn trigger_nfc_tap(&self, initiator: &DeviceSimulator, responder: &DeviceSimulator) {
        self.nfc.trigger_tap(initiator.device_id(), responder.device_id());
    }

    /// Registers a device simulator into this environment, linking its virtual medium adapters
    /// to the active virtual networks.
    pub fn register_device(&self, device: &DeviceSimulator) {
        device.set_nfc_hub(self.nfc.clone());

        // BLE
        self.ble.register_device(device.ble() as Arc<dyn ble::virtual_ble::VirtualBleDevice>);

        // mDNS (registers using default "HomeNetwork" SSID)
        let _mdns_ip = self.mdns.register_device(
            device.mdns() as Arc<dyn mdns::virtual_mdns::VirtualMdnsDevice>,
            "HomeNetwork".to_string(),
            device.device_id(),
        );

        let routing = self.mdns.routing();
        let wifi_direct_routing = self.wifi_direct.routing();
        let wifi_aware_routing = self.wifi_aware.routing();
        device.set_routings(routing, Some(wifi_direct_routing), Some(wifi_aware_routing));

        // Wifi Aware
        if let Some(aware) = device.wifi_aware() {
            self.wifi_aware.register_device(
                aware as Arc<dyn wifi_aware::virtual_aware::VirtualWifiAwareDevice>,
            );
        }

        // Wifi Direct
        if let Some(wfd) = device.wifi_direct() {
            self.wifi_direct
                .register_device(wfd as Arc<dyn wifi_direct::virtual_wfd::VirtualWifiDirectDevice>);
        }
    }

    /// Unregisters and detaches a device simulator from this environment's virtual networks.
    pub fn unregister_device(&self, device: &DeviceSimulator) {
        // BLE
        self.ble.unregister_device(device.ble().device_id());

        // mDNS
        if let Some(ip) = device.mdns().ip() {
            self.mdns.unregister_device(ip);
        }

        // Wifi Aware
        if let Some(aware) = device.wifi_aware() {
            self.wifi_aware.unregister_device(aware.id());
        }

        // Wifi Direct
        if let Some(wfd) = device.wifi_direct() {
            self.wifi_direct.unregister_device(wfd.id());
        }
    }

    /// Connects a device simulator to a specific Wi-Fi SSID network.
    pub fn connect_to_wifi(&self, device: &DeviceSimulator, ssid: &str) {
        if let Some(ip) = device.mdns().ip() {
            self.mdns.unregister_device(ip);
        }
        let _mdns_ip = self.mdns.register_device(
            device.mdns() as Arc<dyn mdns::virtual_mdns::VirtualMdnsDevice>,
            ssid.to_string(),
            device.device_id(),
        );
    }

    /// Disconnects a device simulator from its Wi-Fi SSID network.
    pub fn disconnect_from_wifi(&self, device: &DeviceSimulator) {
        if let Some(ip) = device.mdns().ip() {
            self.mdns.unregister_device(ip);
        }
    }
}
