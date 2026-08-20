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

use crate::api::{MdnsDiscoveryEvent, MdnsResult, MdnsServiceInfoKey};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use unified_protocol_common_virtual_network::VirtualNetworkRouting;

use super::{DiscoveryState, MdnsEnvironment, RegistrationState, VirtualMdnsDevice};

/// Type alias for active discoveries map.
type DiscoveryMap =
    Mutex<HashMap<IpAddr, HashMap<String, mpsc::UnboundedSender<MdnsDiscoveryEvent>>>>;

/// Type alias for active registrations cache map.
type RegistrationMap =
    Mutex<HashMap<IpAddr, HashMap<MdnsServiceInfoKey, (u16, HashMap<String, String>)>>>;

/// Concrete implementation of `MdnsEnvironment` that coordinates mDNS simulation in-memory.
pub struct VirtualMdnsHub {
    wifi_associations: Mutex<HashMap<IpAddr, String>>,
    devices: Mutex<HashMap<IpAddr, Arc<dyn VirtualMdnsDevice>>>,

    // Cached states for quick lookup and diffing
    registrations: RegistrationMap,
    discoveries: DiscoveryMap,

    device_tasks: Mutex<HashMap<IpAddr, Vec<JoinHandle<()>>>>,
    self_weak: Mutex<Weak<VirtualMdnsHub>>,
    routing: Arc<VirtualNetworkRouting>,
}

impl Default for VirtualMdnsHub {
    fn default() -> Self {
        Self {
            wifi_associations: Mutex::new(HashMap::new()),
            devices: Mutex::new(HashMap::new()),
            registrations: Mutex::new(HashMap::new()),
            discoveries: Mutex::new(HashMap::new()),
            device_tasks: Mutex::new(HashMap::new()),
            self_weak: Mutex::new(Weak::new()),
            routing: VirtualNetworkRouting::new(),
        }
    }
}

impl VirtualMdnsHub {
    /// Creates a new `VirtualMdnsHub` wrapped in an `Arc`.
    pub fn new() -> Arc<Self> {
        let hub = Arc::new(Self::default());
        *hub.self_weak.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(&hub);
        hub
    }

    // Helper to get SSID for an IP
    fn get_ssid(&self, ip: &IpAddr) -> Option<String> {
        self.wifi_associations.lock().unwrap_or_else(|e| e.into_inner()).get(ip).cloned()
    }

    // Helper to get all device IPs on the same SSID
    fn get_ips_on_ssid(&self, ssid: &str) -> Vec<IpAddr> {
        self.wifi_associations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, s)| *s == ssid)
            .map(|(&ip, _)| ip)
            .collect()
    }

    fn handle_registration_state_change(&self, ip: IpAddr, state: RegistrationState) {
        let ssid = match self.get_ssid(&ip) {
            Some(s) => s,
            None => {
                // If not on Wi-Fi, just update the cache and do nothing else
                let mut regs = self.registrations.lock().unwrap_or_else(|e| e.into_inner());
                let _ = regs.insert(ip, state.services);
                return;
            }
        };

        let old_services = {
            let mut regs = self.registrations.lock().unwrap_or_else(|e| e.into_inner());
            regs.insert(ip, state.services.clone()).unwrap_or_default()
        };
        let new_services = state.services;

        // Find other devices on the same SSID
        let other_ips = self.get_ips_on_ssid(&ssid);
        let discoveries = self.discoveries.lock().unwrap_or_else(|e| e.into_inner());

        for other_ip in other_ips {
            if other_ip == ip {
                continue;
            }
            if let Some(other_discoveries) = discoveries.get(&other_ip) {
                // Check for removed services -> send Lost
                for key in old_services.keys() {
                    if !new_services.contains_key(key) {
                        if let Some(sender) = other_discoveries.get(&key.service_type) {
                            let event = MdnsDiscoveryEvent::Lost { key: key.clone() };
                            let _ = sender.send(event);
                        }
                    }
                }
                // Check for added or modified services -> send Discovered
                for (key, &(port, ref attrs)) in &new_services {
                    let changed = match old_services.get(key) {
                        Some(&(old_port, ref old_attrs)) => old_port != port || old_attrs != attrs,
                        None => true,
                    };
                    if changed {
                        if let Some(sender) = other_discoveries.get(&key.service_type) {
                            let mut attributes_bytes = HashMap::new();
                            for (k, v) in attrs {
                                let _ = attributes_bytes.insert(k.clone(), v.as_bytes().to_vec());
                            }
                            let event = MdnsDiscoveryEvent::Discovered {
                                key: key.clone(),
                                result: MdnsResult {
                                    host_name: key.service_name.clone(),
                                    host_address: vec![ip.to_string()],
                                    port,
                                    attributes: attributes_bytes,
                                },
                            };
                            let _ = sender.send(event);
                        }
                    }
                }
            }
        }
    }

    fn handle_discovery_state_change(&self, ip: IpAddr, state: DiscoveryState) {
        let ssid = match self.get_ssid(&ip) {
            Some(s) => s,
            None => {
                // If not on Wi-Fi, just update the cache and do nothing else
                let mut discs = self.discoveries.lock().unwrap_or_else(|e| e.into_inner());
                let _ = discs.insert(ip, state.discoveries);
                return;
            }
        };

        let old_discoveries = {
            let mut discs = self.discoveries.lock().unwrap_or_else(|e| e.into_inner());
            discs.insert(ip, state.discoveries.clone()).unwrap_or_default()
        };
        let new_discoveries = state.discoveries;

        // For any newly added discovery, we must scan the SSID and send Discovered events
        for (service_type, sender) in &new_discoveries {
            if !old_discoveries.contains_key(service_type) {
                // New discovery!
                let other_ips = self.get_ips_on_ssid(&ssid);
                let regs = self.registrations.lock().unwrap_or_else(|e| e.into_inner());
                for other_ip in other_ips {
                    if other_ip == ip {
                        continue;
                    }
                    if let Some(other_services) = regs.get(&other_ip) {
                        for (key, &(port, ref attrs)) in other_services {
                            if key.service_type == *service_type {
                                let mut attributes_bytes = HashMap::new();
                                for (k, v) in attrs {
                                    let _ =
                                        attributes_bytes.insert(k.clone(), v.as_bytes().to_vec());
                                }
                                let event = MdnsDiscoveryEvent::Discovered {
                                    key: key.clone(),
                                    result: MdnsResult {
                                        host_name: key.service_name.clone(),
                                        host_address: vec![other_ip.to_string()],
                                        port,
                                        attributes: attributes_bytes,
                                    },
                                };
                                let _ = sender.send(event);
                            }
                        }
                    }
                }
            }
        }
    }
}

impl MdnsEnvironment for VirtualMdnsHub {
    fn register_device(
        &self,
        device: Arc<dyn VirtualMdnsDevice>,
        ssid: String,
        device_id: u64,
    ) -> IpAddr {
        // 1. Allocate a unique virtual IP
        let ip = self.routing.allocate_ip(device_id);

        // 2. Set the allocated IP on the device
        device.set_ip(ip);

        // 3. Track device in environment maps
        let _ = self.devices.lock().unwrap_or_else(|e| e.into_inner()).insert(ip, device.clone());
        let _ = self
            .wifi_associations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(ip, ssid.clone());

        let self_weak = self.self_weak.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut tasks = Vec::new();

        let mut reg_rx = device.registration_state_rx();
        {
            let mut regs = self.registrations.lock().unwrap_or_else(|e| e.into_inner());
            let _ = regs.insert(ip, reg_rx.borrow().clone().services);
        }

        let mut disc_rx = device.discovery_state_rx();
        {
            let mut discs = self.discoveries.lock().unwrap_or_else(|e| e.into_inner());
            let _ = discs.insert(ip, disc_rx.borrow().clone().discoveries);
        }

        // 4. Watch registration state
        {
            let self_weak_clone = self_weak.clone();
            let handle = tokio::spawn(async move {
                while reg_rx.changed().await.is_ok() {
                    let state = reg_rx.borrow().clone();
                    if let Some(hub) = self_weak_clone.upgrade() {
                        hub.handle_registration_state_change(ip, state);
                    } else {
                        break;
                    }
                }
            });
            tasks.push(handle);
        }

        // 5. Watch discovery state
        {
            let self_weak_clone = self_weak.clone();
            let handle = tokio::spawn(async move {
                while disc_rx.changed().await.is_ok() {
                    let state = disc_rx.borrow().clone();
                    if let Some(hub) = self_weak_clone.upgrade() {
                        hub.handle_discovery_state_change(ip, state);
                    } else {
                        break;
                    }
                }
            });
            tasks.push(handle);
        }

        let _ = self.device_tasks.lock().unwrap_or_else(|e| e.into_inner()).insert(ip, tasks);

        // 6. Trigger reactive updates (Equivalent to connect_to_wifi_ap logic)
        let other_ips = self.get_ips_on_ssid(&ssid);
        let (my_discoveries, other_discoveries) = {
            let discoveries = self.discoveries.lock().unwrap_or_else(|e| e.into_inner());
            let my_disc = discoveries.get(&ip).cloned();
            let mut other_disc = HashMap::new();
            for &other_ip in &other_ips {
                if other_ip != ip {
                    if let Some(disc) = discoveries.get(&other_ip) {
                        let _ = other_disc.insert(other_ip, disc.clone());
                    }
                }
            }
            (my_disc, other_disc)
        };
        let regs = self.registrations.lock().unwrap_or_else(|e| e.into_inner());

        // 6a. Send matching services from others to the newly connected device `ip`
        if let Some(my_discoveries) = my_discoveries {
            for &other_ip in &other_ips {
                if other_ip == ip {
                    continue;
                }
                if let Some(other_services) = regs.get(&other_ip) {
                    for (key, &(port, ref attrs)) in other_services {
                        if let Some(sender) = my_discoveries.get(&key.service_type) {
                            let mut attributes_bytes = HashMap::new();
                            for (k, v) in attrs {
                                let _ = attributes_bytes.insert(k.clone(), v.as_bytes().to_vec());
                            }
                            let event = MdnsDiscoveryEvent::Discovered {
                                key: key.clone(),
                                result: MdnsResult {
                                    host_name: key.service_name.clone(),
                                    host_address: vec![other_ip.to_string()],
                                    port,
                                    attributes: attributes_bytes,
                                },
                            };
                            let _ = sender.send(event);
                        }
                    }
                }
            }
        }

        // 6b. Send `ip`'s services (if any) to other devices on `ssid` that are discovering
        if let Some(my_services) = regs.get(&ip) {
            for &other_ip in &other_ips {
                if other_ip == ip {
                    continue;
                }
                if let Some(other_disc_map) = other_discoveries.get(&other_ip) {
                    for (key, &(port, ref attrs)) in my_services {
                        if let Some(sender) = other_disc_map.get(&key.service_type) {
                            let mut attributes_bytes = HashMap::new();
                            for (k, v) in attrs {
                                let _ = attributes_bytes.insert(k.clone(), v.as_bytes().to_vec());
                            }
                            let event = MdnsDiscoveryEvent::Discovered {
                                key: key.clone(),
                                result: MdnsResult {
                                    host_name: key.service_name.clone(),
                                    host_address: vec![ip.to_string()],
                                    port,
                                    attributes: attributes_bytes,
                                },
                            };
                            let _ = sender.send(event);
                        }
                    }
                }
            }
        }

        ip
    }

    fn unregister_device(&self, ip: IpAddr) {
        // 1. Trigger reactive updates before removing association (Equivalent to disconnect_from_wifi_ap logic)
        if let Some(ssid) = self.get_ssid(&ip) {
            let other_ips = self.get_ips_on_ssid(&ssid);
            let (my_discoveries, other_discoveries) = {
                let discoveries = self.discoveries.lock().unwrap_or_else(|e| e.into_inner());
                let my_disc = discoveries.get(&ip).cloned();
                let mut other_disc = HashMap::new();
                for &other_ip in &other_ips {
                    if other_ip != ip {
                        if let Some(disc) = discoveries.get(&other_ip) {
                            let _ = other_disc.insert(other_ip, disc.clone());
                        }
                    }
                }
                (my_disc, other_disc)
            };
            let regs = self.registrations.lock().unwrap_or_else(|e| e.into_inner());

            // Send `Lost` events to `ip` for all services registered by others on `ssid`
            if let Some(my_discoveries) = my_discoveries {
                for &other_ip in &other_ips {
                    if other_ip == ip {
                        continue;
                    }
                    if let Some(other_services) = regs.get(&other_ip) {
                        for key in other_services.keys() {
                            if let Some(sender) = my_discoveries.get(&key.service_type) {
                                let event = MdnsDiscoveryEvent::Lost { key: key.clone() };
                                let _ = sender.send(event);
                            }
                        }
                    }
                }
            }

            // Send `Lost` events to others on `ssid` for services registered by `ip`
            if let Some(my_services) = regs.get(&ip) {
                for &other_ip in &other_ips {
                    if other_ip == ip {
                        continue;
                    }
                    if let Some(other_disc_map) = other_discoveries.get(&other_ip) {
                        for key in my_services.keys() {
                            if let Some(sender) = other_disc_map.get(&key.service_type) {
                                let event = MdnsDiscoveryEvent::Lost { key: key.clone() };
                                let _ = sender.send(event);
                            }
                        }
                    }
                }
            }
        }

        // 2. Remove watchers
        if let Some(tasks) = self.device_tasks.lock().unwrap_or_else(|e| e.into_inner()).remove(&ip)
        {
            for task in tasks {
                task.abort();
            }
        }

        // 3. Remove tracking structures
        let _ = self.devices.lock().unwrap_or_else(|e| e.into_inner()).remove(&ip);
        let _ = self.wifi_associations.lock().unwrap_or_else(|e| e.into_inner()).remove(&ip);
        let _ = self.registrations.lock().unwrap_or_else(|e| e.into_inner()).remove(&ip);
        let _ = self.discoveries.lock().unwrap_or_else(|e| e.into_inner()).remove(&ip);
    }

    fn routing(&self) -> Arc<VirtualNetworkRouting> {
        self.routing.clone()
    }
}
