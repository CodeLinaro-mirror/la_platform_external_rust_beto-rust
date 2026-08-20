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
    device::InMemoryL2capConnection, make_identifier, AdvState, BleEnvironment, ScanState,
    VirtualBleAdvertisement, VirtualBleDevice,
};
use crate::api::identifier::Identifier;
use crate::api::{
    BleResult, GattClientEvent, GattError, GattServerEvent, GattService, L2capConnection,
    L2capConnectionError, ScanFilter, ScanPriority,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

// -----------------------------------------------------------------------------
// Virtual BLE Hub (Concrete Implementation of BleEnvironment)
// -----------------------------------------------------------------------------

/// Concrete implementation of `BleEnvironment` that coordinates BLE simulation in-memory.
pub struct VirtualBleHub {
    active_advertisements: Mutex<HashMap<Identifier, VirtualBleAdvertisement>>,
    adv_to_device: Mutex<HashMap<Identifier, u64>>, // maps slot_id -> device_id (u64)
    devices: Mutex<HashMap<u64, Arc<dyn VirtualBleDevice>>>, // maps device_id (u64) -> Device
    scanners: Mutex<HashMap<u64, (ScanFilter, mpsc::UnboundedSender<BleResult>)>>, // maps device_id (u64) -> scanner
    device_tasks: Mutex<HashMap<u64, Vec<JoinHandle<()>>>>, // maps device_id (u64) -> tasks
    scan_tasks: Mutex<HashMap<u64, JoinHandle<()>>>,        // maps device_id (u64) -> scan_task
    self_weak: Mutex<Weak<VirtualBleHub>>,
}

impl Default for VirtualBleHub {
    fn default() -> Self {
        Self {
            active_advertisements: Mutex::new(HashMap::new()),
            adv_to_device: Mutex::new(HashMap::new()),
            devices: Mutex::new(HashMap::new()),
            scanners: Mutex::new(HashMap::new()),
            device_tasks: Mutex::new(HashMap::new()),
            scan_tasks: Mutex::new(HashMap::new()),
            self_weak: Mutex::new(Weak::new()),
        }
    }
}

impl VirtualBleHub {
    /// Creates a new `VirtualBleHub` wrapped in an `Arc`.
    pub fn new() -> Arc<Self> {
        let hub = Arc::new(Self::default());
        *hub.self_weak.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(&hub);
        hub
    }

    #[allow(clippy::map_entry)]
    fn handle_adv_state_change(&self, device_id: u64, state: AdvState) {
        let mut ads = self.active_advertisements.lock().unwrap_or_else(|e| e.into_inner());
        let mut adv_to_dev = self.adv_to_device.lock().unwrap_or_else(|e| e.into_inner());

        // 1. Unregister any advertisements that were previously active for this device but are NOT in the new state
        let previous_slot_ids: Vec<Identifier> = adv_to_dev
            .iter()
            .filter(|&(_, &dev_id)| dev_id == device_id)
            .map(|(&adv_id, _)| adv_id)
            .collect();

        for adv_id in previous_slot_ids {
            if !state.advertisements.contains_key(&adv_id) {
                let _ = adv_to_dev.remove(&adv_id);
                let _ = ads.remove(&adv_id);
            }
        }

        // 2. Register new/updated advertisements from the state
        for (adv_id, advertisement) in state.advertisements {
            if !ads.contains_key(&adv_id) {
                // Register new
                let _ = ads.insert(adv_id, advertisement.clone());
                let _ = adv_to_dev.insert(adv_id, device_id);

                // Route to matching scanners
                let scanners = self.scanners.lock().unwrap_or_else(|e| e.into_inner());
                for (&scanner_id, (filter, sender)) in scanners.iter() {
                    if scanner_id == device_id {
                        continue;
                    }
                    if let Some(_data) = advertisement.data.get(&filter.uuid.uuid) {
                        let res = BleResult {
                            identifier: adv_id,
                            data: advertisement.data.clone(),
                            tx_power_level: Some(-10),
                            rssi: Some(-50),
                        };
                        let _ = sender.send(res);
                    }
                }
            }
        }
    }

    fn send_matching_advertisements(
        &self,
        scanner_id: u64,
        filter: &ScanFilter,
        sender: &mpsc::UnboundedSender<BleResult>,
    ) {
        let ads = self.active_advertisements.lock().unwrap_or_else(|e| e.into_inner());
        let adv_to_dev = self.adv_to_device.lock().unwrap_or_else(|e| e.into_inner());
        for (&adv_id, adv) in ads.iter() {
            let advertiser_device_id = adv_to_dev.get(&adv_id).copied().unwrap_or(0);
            if advertiser_device_id == scanner_id {
                continue;
            }
            if let Some(_data) = adv.data.get(&filter.uuid.uuid) {
                let res = BleResult {
                    identifier: adv_id,
                    data: adv.data.clone(),
                    tx_power_level: Some(-10),
                    rssi: Some(-50),
                };
                let _ = sender.send(res);
            }
        }
    }

    fn handle_scan_state_change(&self, scanner_id: u64, state: ScanState) {
        match state {
            ScanState::Scanning { filter, priority, sender } => {
                // 1. Insert into scanners for immediate routing
                let _ = self
                    .scanners
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(scanner_id, (filter.clone(), sender.clone()));

                // 2. Immediately send all currently active matching advertisements!
                self.send_matching_advertisements(scanner_id, &filter, &sender);

                // 3. Spawn periodic feeding task
                let self_weak = self.self_weak.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let filter_clone = filter.clone();
                let sender_clone = sender.clone();

                let interval = match priority {
                    ScanPriority::LowLatency => Duration::from_millis(200),
                    _ => Duration::from_secs(1),
                };

                let handle = tokio::spawn(async move {
                    let mut interval_ticker = tokio::time::interval(interval);
                    // Skip the first tick since we already sent immediately
                    let _ = interval_ticker.tick().await;

                    loop {
                        let _ = interval_ticker.tick().await;
                        if let Some(hub) = self_weak.upgrade() {
                            hub.send_matching_advertisements(
                                scanner_id,
                                &filter_clone,
                                &sender_clone,
                            );
                        } else {
                            break;
                        }
                    }
                });

                // Store the scan task
                if let Some(old_task) = self
                    .scan_tasks
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(scanner_id, handle)
                {
                    old_task.abort();
                }
            }
            ScanState::Stopped => {
                let _ = self.scanners.lock().unwrap_or_else(|e| e.into_inner()).remove(&scanner_id);
                if let Some(task) =
                    self.scan_tasks.lock().unwrap_or_else(|e| e.into_inner()).remove(&scanner_id)
                {
                    task.abort();
                }
            }
        }
    }

    /// Hooks up an L2CAP connection between two virtual BLE devices using crossbeam channels.
    pub fn connect_l2cap(
        &self,
        from_id: u64,
        target_id: Identifier,
        psm: u16,
    ) -> Result<Box<dyn L2capConnection>, L2capConnectionError> {
        // Find target device ID from target slot or primary ID
        let target_dev_id = {
            let adv_to_dev = self.adv_to_device.lock().unwrap_or_else(|e| e.into_inner());
            let primary_id = make_identifier(from_id, 0);
            adv_to_dev.get(&target_id).copied().or_else(|| {
                // Try looking up direct match if they are connecting to primary ID
                if target_id == primary_id {
                    Some(from_id)
                } else {
                    None
                }
            })
        }
        .or_else(|| {
            // Check if target_id is actually another device's primary ID directly
            let adv_to_dev = self.adv_to_device.lock().unwrap_or_else(|e| e.into_inner());
            adv_to_dev.get(&target_id).copied()
        })
        .ok_or(L2capConnectionError::FailedToConnect)?;

        // Find target VirtualBleDevice from registered devices
        let target_dev = {
            let devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
            devices.get(&target_dev_id).cloned()
        }
        .ok_or(L2capConnectionError::FailedToConnect)?;

        // Get target's open L2CAP servers and find the one listening on psm
        let servers = target_dev.open_l2cap_servers();
        let server_tx = servers.get(&psm).ok_or(L2capConnectionError::FailedToConnect)?;

        // Create bidirectional in-memory crossbeam channels
        let (tx1, rx1) = crossbeam::channel::unbounded::<Vec<u8>>();
        let (tx2, rx2) = crossbeam::channel::unbounded::<Vec<u8>>();

        let server_conn = Box::new(InMemoryL2capConnection {
            sender: tx2,
            receiver: rx1,
            reader_taken: false,
            writer_taken: false,
        });

        let client_conn = Box::new(InMemoryL2capConnection {
            sender: tx1,
            receiver: rx2,
            reader_taken: false,
            writer_taken: false,
        });

        // Push server-side connection to the target device's L2CAP server incoming queue
        server_tx.send(server_conn).map_err(|_| L2capConnectionError::FailedToConnect)?;

        Ok(client_conn)
    }

    /// Hooks up a GATT connection between a client and a server device.
    pub fn connect_gatt(
        &self,
        from_id: u64,
        target_id: Identifier,
        client_tx: mpsc::UnboundedSender<Result<GattClientEvent, GattError>>,
    ) -> Result<
        (
            mpsc::UnboundedSender<Result<GattServerEvent, GattError>>,
            Arc<Mutex<HashMap<i32, oneshot::Sender<Result<Vec<u8>, GattError>>>>>,
            Vec<GattService>,
        ),
        GattError,
    > {
        // Resolve target device ID
        let target_dev_id = {
            let adv_to_dev = self.adv_to_device.lock().unwrap_or_else(|e| e.into_inner());
            let primary_id = make_identifier(from_id, 0);
            adv_to_dev.get(&target_id).copied().or_else(|| {
                if target_id == primary_id {
                    Some(from_id)
                } else {
                    None
                }
            })
        }
        .or_else(|| {
            let adv_to_dev = self.adv_to_device.lock().unwrap_or_else(|e| e.into_inner());
            adv_to_dev.get(&target_id).copied()
        })
        .ok_or(GattError::DeviceNotFound)?;

        // Find target VirtualBleDevice
        let target_dev = {
            let devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
            devices.get(&target_dev_id).cloned()
        }
        .ok_or(GattError::DeviceNotFound)?;

        // Query target device for open GATT server
        let (server_tx, pending_responses, services) =
            target_dev.open_gatt_server().ok_or(GattError::ServiceNotFound)?;

        // Register the client on the target server device so it can send notifications
        let client_primary_id = make_identifier(from_id, 0);
        target_dev.register_gatt_client(client_primary_id, client_tx);

        Ok((server_tx, pending_responses, services))
    }

    fn cleanup_device(&self, device_id: u64) {
        let _ = self.scanners.lock().unwrap_or_else(|e| e.into_inner()).remove(&device_id);
        if let Some(task) =
            self.scan_tasks.lock().unwrap_or_else(|e| e.into_inner()).remove(&device_id)
        {
            task.abort();
        }

        let mut adv_to_dev = self.adv_to_device.lock().unwrap_or_else(|e| e.into_inner());
        let mut ads = self.active_advertisements.lock().unwrap_or_else(|e| e.into_inner());

        let slot_ids: Vec<Identifier> = adv_to_dev
            .iter()
            .filter(|&(_, &dev_id)| dev_id == device_id)
            .map(|(&adv_id, _)| adv_id)
            .collect();

        for adv_id in slot_ids {
            let _ = adv_to_dev.remove(&adv_id);
            let _ = ads.remove(&adv_id);
        }

        let primary_id = make_identifier(device_id, 0);
        let _ = adv_to_dev.remove(&primary_id);

        let mut devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
        let _ = devices.remove(&device_id);
    }
}

impl BleEnvironment for VirtualBleHub {
    fn register_device(&self, device: Arc<dyn VirtualBleDevice>) {
        let id = device.id();
        println!("[VirtualBleHub] Registering device {id:?}");

        // Store device in the devices map
        {
            let mut devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
            let _ = devices.insert(id, device.clone());
        }

        // Register its primary ID
        {
            let mut adv_to_dev = self.adv_to_device.lock().unwrap_or_else(|e| e.into_inner());
            let primary_id = make_identifier(id, 0);
            let _ = adv_to_dev.insert(primary_id, id);
        }

        let self_weak = self.self_weak.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let l2cap_connector = move |target_id, psm| {
            if let Some(hub) = self_weak.upgrade() {
                hub.connect_l2cap(id, target_id, psm)
            } else {
                Err(L2capConnectionError::FailedToConnect)
            }
        };
        device.set_l2cap_connector(Arc::new(l2cap_connector));

        let self_weak_gatt = self.self_weak.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let gatt_connector = move |target_id, client_tx| {
            if let Some(hub) = self_weak_gatt.upgrade() {
                hub.connect_gatt(id, target_id, client_tx)
            } else {
                Err(GattError::PlatformError)
            }
        };
        device.set_gatt_connector(Arc::new(gatt_connector));

        let mut tasks = Vec::new();

        // Watch advertising state
        {
            let mut adv_rx = device.adv_state_rx();
            let self_weak_clone = self.self_weak.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let handle = tokio::spawn(async move {
                while adv_rx.changed().await.is_ok() {
                    let state = adv_rx.borrow().clone();
                    if let Some(hub) = self_weak_clone.upgrade() {
                        hub.handle_adv_state_change(id, state);
                    } else {
                        break;
                    }
                }
            });
            tasks.push(handle);
        }

        // Watch scanning state
        {
            let mut scan_rx = device.scan_state_rx();
            let self_weak_clone = self.self_weak.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let handle = tokio::spawn(async move {
                while scan_rx.changed().await.is_ok() {
                    let state = scan_rx.borrow().clone();
                    if let Some(hub) = self_weak_clone.upgrade() {
                        hub.handle_scan_state_change(id, state);
                    } else {
                        break;
                    }
                }
            });
            tasks.push(handle);
        }

        let _ = self.device_tasks.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tasks);
    }

    fn unregister_device(&self, id: u64) {
        println!("[VirtualBleHub] Unregistering device {id:?}");
        if let Some(tasks) = self.device_tasks.lock().unwrap_or_else(|e| e.into_inner()).remove(&id)
        {
            for task in tasks {
                task.abort();
            }
        }
        self.cleanup_device(id);
    }
}
