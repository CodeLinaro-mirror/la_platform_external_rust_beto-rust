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

use crate::api::{BleResult, BleState, ScanError, ScanFilter, ScanHandle, ScanningState};
use crate::platform::macos::central_manager::CentralManager;
use crate::platform::macos::central_manager_delegate::CentralManagerDelegateEvent::{
    DidDiscoverPeripheral, StateUpdated,
};
use crate::platform::macos::utils::peripheral_to_ble_result;
use crate::platform::macos::Scanner;
use async_trait::async_trait;
use log::warn;
use std::time::Duration;
use tokio::spawn;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::sync::watch::Sender;
use tokio::time::timeout;

#[async_trait]
impl ScanHandle for Scanner {
    fn events(&mut self) -> Result<UnboundedReceiver<BleResult>, ScanError> {
        match self.scan_event_receiver.take() {
            Some(event_receiver) => Ok(event_receiver),
            None => Err(ScanError::ShouldBeCalledOnlyOnce),
        }
    }

    async fn stop_scanning(self: Box<Self>) -> Result<(), ScanError> {
        self.central_manager.stop_scan();
        if !self.central_manager.is_scanning() {
            return Ok(());
        }
        Err(ScanError::FailedToStop)
    }
}

impl Scanner {
    pub fn new(
        request_timeout: Duration,
        ble_state_sender: Sender<BleState>,
        scan_filter: ScanFilter,
    ) -> Result<Self, ScanError> {
        let (scan_event_sender, scan_event_receiver) = unbounded_channel();
        Ok(Scanner {
            request_timeout,
            central_manager: CentralManager::new().map_err(|_| ScanError::FailedToStart)?,
            scan_filter,
            ble_state_sender,
            scan_event_sender,
            scan_event_receiver: Some(scan_event_receiver),
        })
    }

    pub async fn start_scan(&mut self) -> Result<(), ScanError> {
        self.observe_central_events()?;
        let state = ScanningState::from(self.central_manager.get_state());
        match state {
            ScanningState::Unknown => {
                let mut receiver = self.ble_state_sender.subscribe();
                let mut ble_scan_turned_on = false;
                let _ = timeout(self.request_timeout, async {
                    loop {
                        if receiver.changed().await.is_err() {
                            warn!("The BLE is in a bad state.");
                            break;
                        }

                        let state = receiver.borrow().scan;
                        if state == ScanningState::On {
                            ble_scan_turned_on = true;
                            break;
                        }
                    }
                })
                .await;
                if !ble_scan_turned_on {
                    return Err(ScanError::BluetoothDisabled);
                }
            }
            ScanningState::On => {}
            ScanningState::Off => return Err(ScanError::BluetoothDisabled),
        }

        self.central_manager.start_scan(self.scan_filter.uuid.uuid);
        if self.central_manager.is_scanning() {
            Ok(())
        } else {
            Err(ScanError::FailedToStart)
        }
    }

    /// Starts listening for `CentralManagerDelegateEvent` events.
    ///
    /// This function subscribes to events and spawns a Tokio task to handle them.
    /// This function listens general BLE state changes too, actual scanning starts only after `start_scan` is called.
    fn observe_central_events(&self) -> Result<(), ScanError> {
        let sender = self.ble_state_sender.clone();
        let discover_sender = self.scan_event_sender.clone();
        let filter = self.scan_filter.clone();
        let mut rx = self.central_manager.subscribe_to_events()?;
        // Tokio task does not need to be polled to do work.
        #[allow(clippy::let_underscore_future)]
        let _ = spawn(async move {
            // The loop will be broken when tx is dropped together with the CentralManager.
            // The CentralManager is owned by the Scanner, which is consumed by stop_scan().
            while let Some(event) = rx.recv().await {
                match event {
                    DidDiscoverPeripheral { peripheral } => {
                        if let Ok(result) = peripheral_to_ble_result(peripheral, &filter) {
                            let res = discover_sender.send(result);
                            if res.is_err() {
                                warn!("Failed to send discover peripheral, there should not be DidDiscoverPeripheral event before any client registers.");
                            }
                        } else {
                            warn!("Error converting peripheral to ble result");
                            continue;
                        }
                    }
                    StateUpdated { state } => {
                        let val = sender.borrow().advertise;
                        let scan_state = ScanningState::from(state);
                        let updated_state = BleState { advertise: val, scan: scan_state };
                        if sender.send(updated_state).is_err() {
                            warn!("Failed to send BLE status.");
                        }
                    }
                }
            }
        });
        Ok(())
    }
}
