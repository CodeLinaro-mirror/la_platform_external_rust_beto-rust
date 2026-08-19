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

use super::{VirtualWfdGroup, VirtualWifiDirectDevice, WifiDirectEnvironment, WifiDirectState};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, Weak};
use tokio::task::JoinHandle;
use unified_protocol_common_virtual_network::VirtualNetworkRouting;

/// Concrete implementation of `WifiDirectEnvironment` that coordinates WFD groups in-memory.
pub struct VirtualWifiDirectHub {
    groups: Mutex<HashMap<String, VirtualWfdGroup>>,
    devices: Mutex<HashMap<u64, Arc<dyn VirtualWifiDirectDevice>>>,
    device_tasks: Mutex<HashMap<u64, JoinHandle<()>>>,
    owner_groups: Mutex<HashMap<u64, String>>,
    self_weak: Mutex<Weak<VirtualWifiDirectHub>>,
    auto_setup: Mutex<bool>,
    routing: Arc<VirtualNetworkRouting>,
}

impl Default for VirtualWifiDirectHub {
    fn default() -> Self {
        Self {
            groups: Mutex::new(HashMap::new()),
            devices: Mutex::new(HashMap::new()),
            device_tasks: Mutex::new(HashMap::new()),
            owner_groups: Mutex::new(HashMap::new()),
            self_weak: Mutex::new(Weak::new()),
            auto_setup: Mutex::new(true),
            routing: VirtualNetworkRouting::new(),
        }
    }
}

impl VirtualWifiDirectHub {
    /// Creates a new `VirtualWifiDirectHub` wrapped in an `Arc`.
    pub fn new() -> Arc<Self> {
        let hub = Arc::new(Self::default());
        *hub.self_weak.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(&hub);
        hub
    }

    /// Registers a Virtual Wi-Fi Direct device in the environment.
    pub fn register_device(&self, device: Arc<dyn VirtualWifiDirectDevice>) {
        let id = device.id();
        eprintln!("[VirtualWifiDirectHub] Registering device with ID: {id}");
        let ip = self.routing.allocate_ip(id);
        device.set_ip(ip);
        let _ = self.devices.lock().unwrap_or_else(|e| e.into_inner()).insert(id, device.clone());

        // Watch device state changes
        let mut state_rx = device.state();
        let self_weak_clone = self.self_weak.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let handle = tokio::spawn(async move {
            eprintln!("[VirtualWifiDirectHub] Spawned watcher task for device ID: {id}");
            while state_rx.changed().await.is_ok() {
                let state = state_rx.borrow().clone();
                eprintln!("[VirtualWifiDirectHub] Watcher task for device ID: {id} received state: {state:?}");
                if let Some(hub) = self_weak_clone.upgrade() {
                    hub.handle_device_state_change(id, state);
                } else {
                    break;
                }
            }
            eprintln!("[VirtualWifiDirectHub] Watcher task for device ID: {id} exited");
        });

        if let Some(old_task) =
            self.device_tasks.lock().unwrap_or_else(|e| e.into_inner()).insert(id, handle)
        {
            old_task.abort();
        }
    }

    /// Unregisters a Virtual Wi-Fi Direct device from the environment.
    pub fn unregister_device(&self, id: u64) {
        if let Some(task) = self.device_tasks.lock().unwrap_or_else(|e| e.into_inner()).remove(&id)
        {
            task.abort();
        }
        let _ = self.devices.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        let ssid = self.owner_groups.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        if let Some(ref ssid_str) = ssid {
            let _ = self.groups.lock().unwrap_or_else(|e| e.into_inner()).remove(ssid_str);
        }
    }

    /// Registers a new Wi-Fi Direct group.
    pub fn register_wfd_group(&self, owner_ip: IpAddr, ssid: String, passphrase: String) {
        let group = VirtualWfdGroup {
            ssid: ssid.clone(),
            passphrase,
            owner_ip,
            frequency_mhz: 5180, // Default frequency
        };
        let mut groups_guard = self.groups.lock().unwrap_or_else(|e| e.into_inner());
        let _ = groups_guard.insert(ssid, group);
    }

    /// Removes a Wi-Fi Direct group.
    pub fn remove_wfd_group(&self, ssid: &str) {
        let mut groups_guard = self.groups.lock().unwrap_or_else(|e| e.into_inner());
        let _ = groups_guard.remove(ssid);
    }

    fn get_ipv6_from_id(&self, id: u64) -> IpAddr {
        IpAddr::V6(std::net::Ipv6Addr::new(
            0xfe80,
            0,
            0,
            0,
            (id >> 48) as u16,
            (id >> 32) as u16,
            (id >> 16) as u16,
            id as u16,
        ))
    }

    fn handle_device_state_change(&self, id: u64, state: WifiDirectState) {
        let auto_setup = *self.auto_setup.lock().unwrap_or_else(|e| e.into_inner());
        eprintln!("[VirtualWifiDirectHub] handle_device_state_change ID={id}, state={state:?}, auto_setup={auto_setup}");
        if !auto_setup {
            // If auto-setup is blocked, record the attempting state locally but do not transition the device
            if let WifiDirectState::AttemptingGroupOwner { ref ssid, .. } = state {
                let _ = self
                    .owner_groups
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id, ssid.clone());
            }
            return;
        }

        match state {
            WifiDirectState::AttemptingGroupOwner { ssid, passphrase } => {
                let owner_ip = {
                    let devices_guard = self.devices.lock().unwrap_or_else(|e| e.into_inner());
                    devices_guard
                        .get(&id)
                        .map(|d| d.local_ip())
                        .unwrap_or_else(|| self.get_ipv6_from_id(id))
                };
                eprintln!("[VirtualWifiDirectHub] AttemptingGroupOwner ID={id} created group={ssid}, ip={owner_ip}");

                // Record GO group info
                self.register_wfd_group(owner_ip, ssid.clone(), passphrase.clone());
                let _ = self
                    .owner_groups
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id, ssid.clone());

                let devices_guard = self.devices.lock().unwrap_or_else(|e| e.into_inner());
                // Transition device state to GroupOwner
                if let Some(device) = devices_guard.get(&id) {
                    eprintln!("[VirtualWifiDirectHub] Transitioning ID={id} to GroupOwner");
                    device.set_state(WifiDirectState::GroupOwner {
                        ssid: ssid.clone(),
                        passphrase,
                        owner_ip,
                        frequency_mhz: 5180,
                    });
                } else {
                    eprintln!("[VirtualWifiDirectHub] Device ID={id} not found in devices list!");
                }

                // Notify waiting clients for this group
                for (other_id, other_device) in devices_guard.iter() {
                    if *other_id != id {
                        let other_state = other_device.state().borrow().clone();
                        if let WifiDirectState::AttemptingGroupClient { ssid: ref other_ssid } =
                            other_state
                        {
                            if other_ssid == &ssid {
                                let client_ip = other_device.local_ip();
                                eprintln!("[VirtualWifiDirectHub] Transitioning waiting client ID={other_id} to GroupClient");
                                other_device.set_state(WifiDirectState::GroupClient {
                                    ssid: ssid.clone(),
                                    client_ip,
                                    interface_name: "p2p0".to_string(),
                                });
                            }
                        }
                    }
                }
            }
            WifiDirectState::AttemptingGroupClient { ssid } => {
                // Check if the group exists in our registered groups
                let wfd_group = self.get_wfd_group(&ssid);
                eprintln!("[VirtualWifiDirectHub] AttemptingGroupClient ID={id} wants to join group={ssid}, group exists={}", wfd_group.is_some());
                if let Some(_group) = wfd_group {
                    let devices_guard = self.devices.lock().unwrap_or_else(|e| e.into_inner());
                    // Transition device state to GroupClient
                    if let Some(device) = devices_guard.get(&id) {
                        let client_ip = device.local_ip();
                        eprintln!("[VirtualWifiDirectHub] Transitioning ID={id} to GroupClient");
                        device.set_state(WifiDirectState::GroupClient {
                            ssid,
                            client_ip,
                            interface_name: "p2p0".to_string(),
                        });
                    } else {
                        eprintln!(
                            "[VirtualWifiDirectHub] Device ID={id} not found in devices list!"
                        );
                    }
                }
            }
            WifiDirectState::GroupOwner { .. } | WifiDirectState::GroupClient { .. } => {
                // Do nothing, these are valid active states!
            }
            WifiDirectState::None => {
                // If they transitioned to None, remove any group they owned
                let ssid = self.owner_groups.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                if let Some(ref ssid_str) = ssid {
                    self.remove_wfd_group(ssid_str);
                }
            }
        }
    }
}

impl WifiDirectEnvironment for VirtualWifiDirectHub {
    fn set_auto_setup(&self, allow: bool) {
        let old = {
            let mut guard = self.auto_setup.lock().unwrap_or_else(|e| e.into_inner());
            let old = *guard;
            *guard = allow;
            old
        };

        if allow && !old {
            let devices_list: Vec<(u64, WifiDirectState)> = {
                let devices_guard = self.devices.lock().unwrap_or_else(|e| e.into_inner());
                devices_guard
                    .iter()
                    .map(|(id, device)| (*id, device.state().borrow().clone()))
                    .collect()
            };

            for (id, state) in devices_list {
                if matches!(
                    state,
                    WifiDirectState::AttemptingGroupOwner { .. }
                        | WifiDirectState::AttemptingGroupClient { .. }
                ) {
                    self.handle_device_state_change(id, state);
                }
            }
        }
    }

    fn register_device(&self, device: Arc<dyn VirtualWifiDirectDevice>) {
        self.register_device(device);
    }

    fn unregister_device(&self, id: u64) {
        self.unregister_device(id);
    }

    fn get_wfd_group(&self, ssid: &str) -> Option<VirtualWfdGroup> {
        let groups_guard = self.groups.lock().unwrap_or_else(|e| e.into_inner());
        groups_guard.get(ssid).cloned()
    }

    fn routing(&self) -> Arc<VirtualNetworkRouting> {
        self.routing.clone()
    }
}
