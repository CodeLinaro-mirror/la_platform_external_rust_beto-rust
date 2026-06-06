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
//
//

use ble::api::identifier::Identifier;
use ble::api::uuids::BleUuid;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};

/// Virtual environment that simulates physical mediums and device interactions.
///
/// This shared state acts as a centralized registry for advertisements and
/// network state, allowing simulated devices to interact in a shared "virtual air".
pub struct VirtualEnvironment {
    /// Active BLE advertisements in the environment.
    pub ble_advertisements: Mutex<HashMap<Identifier, VirtualBleAdvertisement>>,
    /// State of simulated BLE hardware on each device.
    pub ble_device_states: Mutex<HashMap<Identifier, watch::Sender<ble::api::BleState>>>,
    /// PSM registry for L2CAP connection simulation.
    pub ble_l2cap_ports: Mutex<HashMap<Identifier, u16>>,
    /// Registry for simulated UDP packet routing.
    #[allow(clippy::type_complexity)]
    pub udp_routing: Mutex<HashMap<(IpAddr, u16), mpsc::Sender<Vec<u8>>>>,
    /// Currently active Wi-Fi Access Points (SSID -> Passphrase).
    pub wifi_access_points: Mutex<HashMap<String, String>>,
    /// Devices associated with specific Wi-Fi APs (Device Identifier -> SSID).
    pub wifi_associations: Mutex<HashMap<Identifier, String>>,
}

impl std::fmt::Debug for VirtualEnvironment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VirtualEnvironment").finish_non_exhaustive()
    }
}

/// Represents a simulated BLE advertisement.
#[derive(Clone, Debug)]
pub struct VirtualBleAdvertisement {
    /// The unique identifier of the advertiser.
    pub advertiser_id: Identifier,
    /// The GATT service data being broadcast.
    pub data: HashMap<BleUuid, Vec<u8>>,
    /// Whether this is a Legacy BLE advertisement (limited size).
    pub is_legacy: bool,
}

impl VirtualEnvironment {
    /// Creates a new empty virtual environment.
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            ble_advertisements: Mutex::new(HashMap::new()),
            ble_device_states: Mutex::new(HashMap::new()),
            ble_l2cap_ports: Mutex::new(HashMap::new()),
            udp_routing: Mutex::new(HashMap::new()),
            wifi_access_points: Mutex::new(HashMap::new()),
            wifi_associations: Mutex::new(HashMap::new()),
        })
    }

    // --- BLE Simulation ---

    /// Registers a new BLE advertisement in the environment.
    pub async fn start_ble_advertising(
        &self,
        id: Identifier,
        data: HashMap<BleUuid, Vec<u8>>,
        is_legacy: bool,
    ) {
        let mut ads = self.ble_advertisements.lock().unwrap();
        ads.insert(id, VirtualBleAdvertisement { advertiser_id: id, data, is_legacy });
    }

    /// Removes an advertisement from the environment.
    pub async fn stop_ble_advertising(&self, id: &Identifier) {
        let mut ads = self.ble_advertisements.lock().unwrap();
        ads.remove(id);
    }

    /// Allows a scanner to retrieve all currently active advertisements in the vicinity.
    pub async fn get_active_ble_advertisements(&self) -> Vec<VirtualBleAdvertisement> {
        let ads = self.ble_advertisements.lock().unwrap();
        ads.values().cloned().collect()
    }

    /// Registers the state controller for a simulated device's BLE hardware.
    pub async fn register_ble_device_state(
        &self,
        id: Identifier,
        tx: watch::Sender<ble::api::BleState>,
    ) {
        let mut states = self.ble_device_states.lock().unwrap();
        states.insert(id, tx);
    }

    /// PSM (Protocol Service Multiplexer) registry for L2CAP connections.
    pub async fn register_ble_l2cap_port(&self, id: Identifier, port: u16) {
        self.ble_l2cap_ports.lock().unwrap().insert(id, port);
    }

    /// Synchronous access to PSM registry, used during advertisement decoding.
    pub fn get_ble_l2cap_port_sync(&self, id: &Identifier) -> Option<u16> {
        self.ble_l2cap_ports.lock().unwrap().get(id).copied()
    }

    // --- Network Simulation (WFD / LAN) ---

    /// Routes a simulated UDP packet to the destination virtual address.
    pub async fn send_udp_packet(&self, ip: IpAddr, port: u16, data: Vec<u8>) -> Result<(), ()> {
        let sender = {
            let routing = self.udp_routing.lock().unwrap();
            routing.get(&(ip, port)).cloned()
        };

        if let Some(sender) = sender {
            let _ = sender.send(data).await;
            Ok(())
        } else {
            Err(())
        }
    }

    /// Associates a device with a virtual Wi-Fi Access Point.
    pub async fn connect_to_wifi_ap(&self, id: Identifier, ssid: String) {
        let mut associations = self.wifi_associations.lock().unwrap();
        associations.insert(id, ssid);
    }

    /// Disconnects a device from its current Wi-Fi AP.
    pub async fn disconnect_from_wifi_ap(&self, id: &Identifier) {
        let mut associations = self.wifi_associations.lock().unwrap();
        associations.remove(id);
    }
}
