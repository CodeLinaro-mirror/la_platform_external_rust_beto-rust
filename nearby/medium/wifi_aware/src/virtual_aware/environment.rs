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

use super::{
    device::VirtualWifiAwareConnection, VirtualWifiAwareDevice, VirtualWifiAwareDeviceState,
    WifiAwareEnvironment,
};
use crate::{WifiAwareConnectionConfig, WifiAwareError, WifiAwareNetworkInfo, WifiAwarePeer};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, Weak};
use tokio::task::JoinHandle;
use unified_protocol_common_virtual_network::VirtualNetworkRouting;

type ServicePeers = HashMap<String, HashMap<u64, WifiAwarePeer>>;
type DiscoveredPeers = HashMap<u64, ServicePeers>;

/// Simulated hub environment coordinating Wi-Fi Aware peer-to-peer discovery and data paths.
pub struct VirtualWifiAwareHub {
    devices: Mutex<HashMap<u64, Arc<dyn VirtualWifiAwareDevice>>>,
    device_tasks: Mutex<HashMap<u64, JoinHandle<()>>>,
    self_weak: Mutex<Weak<VirtualWifiAwareHub>>,
    routing: Arc<VirtualNetworkRouting>,
    // Tracks which publishers have been discovered by each subscriber for each service.
    // sub_id -> (service_name -> (pub_id -> WifiAwarePeer))
    discovered_peers: Mutex<DiscoveredPeers>,
    auto_setup: Mutex<bool>,
}

impl Default for VirtualWifiAwareHub {
    fn default() -> Self {
        Self {
            devices: Mutex::new(HashMap::new()),
            device_tasks: Mutex::new(HashMap::new()),
            self_weak: Mutex::new(Weak::new()),
            routing: VirtualNetworkRouting::new(),
            discovered_peers: Mutex::new(HashMap::new()),
            auto_setup: Mutex::new(true),
        }
    }
}

impl VirtualWifiAwareHub {
    /// Creates a new `VirtualWifiAwareHub` wrapped in an `Arc`.
    pub fn new() -> Arc<Self> {
        let hub = Arc::new(Self::default());
        *hub.self_weak.lock().unwrap() = Arc::downgrade(&hub);
        hub
    }

    fn handle_device_state_change(&self, id: u64, state: VirtualWifiAwareDeviceState) {
        let auto_setup = *self.auto_setup.lock().unwrap();
        if !auto_setup {
            return;
        }
        // 1. Process connection requests
        if !state.connection_requests.is_empty() {
            for req in &state.connection_requests {
                let devices = self.devices.lock().unwrap();
                if let Some(pub_device) = devices.get(&(req.peer_handle_id as u64)) {
                    let rx = pub_device.state_rx();
                    let pub_state = rx.borrow();
                    let active_publish = pub_state
                        .publishes
                        .values()
                        .find(|p| p.port == Some(req.port) || (p.port.is_none() && req.port == 0));

                    if let Some(publish) = active_publish {
                        let sub_ip = devices
                            .get(&id)
                            .map(|d| d.local_ip())
                            .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 1)));
                        let pub_ip = pub_device.local_ip();

                        let pub_port =
                            publish.connection_config.as_ref().map(|c| c.port).unwrap_or(req.port);

                        let conn_pub = Box::new(VirtualWifiAwareConnection {
                            config: publish.connection_config.clone().unwrap_or({
                                WifiAwareConnectionConfig {
                                    password: None,
                                    port: req.port,
                                    pairing_config: None,
                                }
                            }),
                            network_info: WifiAwareNetworkInfo {
                                local_ip_address: pub_ip,
                                peer_ip_address: sub_ip,
                                interface_name: "aware_n0".to_string(),
                                interface_index: 1,
                                port: pub_port,
                            },
                        });

                        let conn_sub = Box::new(VirtualWifiAwareConnection {
                            config: req.config.clone(),
                            network_info: WifiAwareNetworkInfo {
                                local_ip_address: sub_ip,
                                peer_ip_address: pub_ip,
                                interface_name: "aware_n0".to_string(),
                                interface_index: 1,
                                port: pub_port,
                            },
                        });

                        let _ = publish.connection_tx.try_send(conn_pub);
                        let _ = req.response_tx.try_send(Ok(conn_sub));
                    } else {
                        let _ = req.response_tx.try_send(Err(WifiAwareError::OperationFailed));
                    }
                } else {
                    let _ = req.response_tx.try_send(Err(WifiAwareError::NotAvailable));
                }
            }

            if let Some(device) = self.devices.lock().unwrap().get(&id) {
                device.clear_connection_requests();
            }
        }

        // 2. Perform matches
        self.match_and_discover();
    }

    fn match_and_discover(&self) {
        let devices = self.devices.lock().unwrap();
        let mut discovered_peers_lock = self.discovered_peers.lock().unwrap();

        for (&sub_id, sub_device) in devices.iter() {
            let sub_rx = sub_device.state_rx();
            let sub_state = sub_rx.borrow();
            let sub_discovered = discovered_peers_lock.entry(sub_id).or_default();

            for (service_name, subscribe) in sub_state.subscribes.iter() {
                let discovered_for_service =
                    sub_discovered.entry(service_name.clone()).or_default();

                for (&pub_id, pub_device) in devices.iter() {
                    if pub_id == sub_id {
                        continue;
                    }
                    let pub_rx = pub_device.state_rx();
                    let pub_state = pub_rx.borrow();
                    if let Some(publish) = pub_state.publishes.get(service_name) {
                        let peer = WifiAwarePeer {
                            service_info: publish.service_info.clone(),
                            port: publish.port.unwrap_or(0),
                            discovery_session_id: pub_id as i64,
                            peer_handle_id: pub_id as i64,
                            session_id_bytes: vec![1, 2, 3, 4],
                        };

                        let need_update = match discovered_for_service.get(&pub_id) {
                            Some(existing_peer) => existing_peer != &peer,
                            None => true,
                        };

                        if need_update && subscribe.peer_tx.try_send(peer.clone()).is_ok() {
                            let _ = discovered_for_service.insert(pub_id, peer);
                        }
                    }
                }
            }
        }
    }
}

impl WifiAwareEnvironment for VirtualWifiAwareHub {
    fn set_auto_setup(&self, allow: bool) {
        let old = {
            let mut guard = self.auto_setup.lock().unwrap();
            let old = *guard;
            *guard = allow;
            old
        };

        if allow && !old {
            let devices_list: Vec<(u64, VirtualWifiAwareDeviceState)> = {
                let devices_guard = self.devices.lock().unwrap();
                devices_guard
                    .iter()
                    .map(|(id, device)| (*id, device.state_rx().borrow().clone()))
                    .collect()
            };

            for (id, state) in devices_list {
                self.handle_device_state_change(id, state);
            }
        }
    }

    /// Registers a Virtual Wi-Fi Aware device in this environment.
    fn register_device(&self, device: Arc<dyn VirtualWifiAwareDevice>) {
        let id = device.id();
        let ip = self.routing.allocate_ip(id);
        device.set_ip(ip);
        let _ = self.devices.lock().unwrap().insert(id, device.clone());

        // Notify new subscribers/publishers of matches
        self.match_and_discover();

        let mut state_rx = device.state_rx();
        let self_weak_clone = self.self_weak.lock().unwrap().clone();
        let handle = tokio::spawn(async move {
            while state_rx.changed().await.is_ok() {
                let state = state_rx.borrow().clone();
                if let Some(hub) = self_weak_clone.upgrade() {
                    hub.handle_device_state_change(id, state);
                } else {
                    break;
                }
            }
        });

        if let Some(old_task) = self.device_tasks.lock().unwrap().insert(id, handle) {
            old_task.abort();
        }
    }

    /// Unregisters a Virtual Wi-Fi Aware device.
    fn unregister_device(&self, id: u64) {
        if let Some(task) = self.device_tasks.lock().unwrap().remove(&id) {
            task.abort();
        }
        let _ = self.devices.lock().unwrap().remove(&id);

        let mut discovered_peers_lock = self.discovered_peers.lock().unwrap();
        // Remove entries where `id` was a subscriber.
        let _ = discovered_peers_lock.remove(&id);

        // Remove `id` from the discovered sets of other subscribers, as it's no longer a publisher.
        for service_map in discovered_peers_lock.values_mut() {
            for pub_ids in service_map.values_mut() {
                let _ = pub_ids.remove(&id);
            }
        }
    }

    fn routing(&self) -> Arc<VirtualNetworkRouting> {
        self.routing.clone()
    }
}
