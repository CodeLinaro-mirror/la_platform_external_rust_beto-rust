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

//! A monitor for connection information changes.
//!
//! This module provides a `ConnectionInfoMonitor` that listens for global connection info changes

#![allow(dead_code, unused)]

//! and dispatches them to subscribers interested in specific devices. This simplifies the
//! `SessionManager` by moving the responsibility of monitoring connection info changes to a
//! dedicated component.

use crate::discovery::DeviceUniqueId;
use crate::medium::ConnectionInfo;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Monitors connection information changes for all devices and notifies subscribers.
#[allow(dead_code)]
pub(super) struct ConnectionInfoMonitor {
    /// A receiver for the global map of connection information.
    connection_info_listener: watch::Receiver<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
    /// A map of device unique IDs to senders for connection information updates.
    connection_info_sender_map:
        Arc<Mutex<HashMap<DeviceUniqueId, watch::Sender<Vec<ConnectionInfo>>>>>,
    /// The handle to the background task that monitors connection info changes.
    connection_info_monitor_job: JoinHandle<()>,
}

impl Drop for ConnectionInfoMonitor {
    fn drop(&mut self) {
        self.connection_info_monitor_job.abort();
    }
}

impl ConnectionInfoMonitor {
    /// Creates a new `ConnectionInfoMonitor`.
    pub(super) fn new(
        connection_info_listener: watch::Receiver<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
    ) -> Self {
        let connection_info_sender_map = Arc::new(Mutex::new(HashMap::new()));
        let connection_info_monitor_job = Self::monitor_connection_info_change(
            connection_info_listener.clone(),
            connection_info_sender_map.clone(),
        );

        Self { connection_info_listener, connection_info_sender_map, connection_info_monitor_job }
    }

    /// Subscribes to connection information updates for a specific device.
    ///
    /// Returns a `watch::Receiver` that will receive updates for the given device.
    #[allow(dead_code)]
    pub(super) fn subscribe(
        &self,
        device_dedupe_id: &DeviceUniqueId,
    ) -> watch::Receiver<Vec<ConnectionInfo>> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut connection_info_sender_map = self
            .connection_info_sender_map
            .lock()
            .expect("Connection Info Sender Map Lock poisoned");
        let connection_info_list = self
            .connection_info_listener
            .borrow()
            .get(device_dedupe_id)
            .cloned()
            .unwrap_or_default();
        let sender_entry = connection_info_sender_map.entry(device_dedupe_id.clone());
        match sender_entry {
            Entry::Occupied(sender_entry) => sender_entry.get().subscribe(),
            Entry::Vacant(entry) => {
                let (sender, receiver) = watch::channel(connection_info_list);
                let _ = entry.insert(sender);
                receiver
            }
        }
    }

    /// Returns the number of devices currently being tracked (for testing).
    #[cfg(test)]
    pub(super) fn tracked_devices_count(&self) -> usize {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        self.connection_info_sender_map
            .lock()
            .expect("Connection Info Sender Map Lock poisoned")
            .len()
    }

    /// Monitors the global connection information map for changes and notifies subscribers.
    fn monitor_connection_info_change(
        mut connection_info_listener: watch::Receiver<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
        connection_info_sender_map: Arc<
            Mutex<HashMap<DeviceUniqueId, watch::Sender<Vec<ConnectionInfo>>>>,
        >,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                {
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::expect_used)]
                    let mut connection_info_sender_map = connection_info_sender_map
                        .lock()
                        .expect("Connection Info Sender Map Lock poisoned");
                    let connection_info_map = connection_info_listener.borrow_and_update();

                    // Automatically garbage collect disconnected senders whose watch::Receivers
                    // have been dropped by subscribers. This eliminates the need for an explicit
                    // unsubscribe() method and prevents memory leaks if subscribers exit early.
                    connection_info_sender_map.retain(|_, sender| !sender.is_closed());

                    for (device_unique_id, connection_info_sender) in
                        connection_info_sender_map.iter_mut()
                    {
                        let connection_info =
                            connection_info_map.get(device_unique_id).cloned().unwrap_or_default();
                        let _ = connection_info_sender.send_if_modified(|m| {
                            if *m != connection_info {
                                *m = connection_info;
                                true
                            } else {
                                false
                            }
                        });
                    }
                }
                if connection_info_listener.changed().await.is_err() {
                    break;
                }
            }
        })
    }
}
