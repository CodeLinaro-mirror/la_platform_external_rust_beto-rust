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

use crate::api::{AdvertiseError, AdvertiseHandle, AdvertiseRequest, AdvertisingState, BleState};
use crate::platform::macos::peripheral_manager::{
    PeripheralManager, PeripheralManagerDelegateEvent,
};
use crate::platform::macos::{Advertiser, AdvertisingEvent};
use async_trait::async_trait;
use log::warn;
use std::sync::Arc;
use std::time::Duration;
use tokio::spawn;
use tokio::sync::watch;
use tokio::sync::watch::Sender;
use tokio::time::timeout;

#[async_trait]
impl AdvertiseHandle for Advertiser {
    async fn stop_advertising(self: Box<Self>) -> Result<(), AdvertiseError> {
        self.peripheral_manager.stop_advertise();
        Ok(())
    }
}

impl Advertiser {
    pub(crate) fn new(
        request_timeout: Duration,
        peripheral_manager: Arc<PeripheralManager>,
        ble_state_sender: Sender<BleState>,
    ) -> Result<Self, AdvertiseError> {
        let (advertise_event_sender, _advertiser_receiver) =
            watch::channel(AdvertisingEvent::default());
        Ok(Self { request_timeout, peripheral_manager, ble_state_sender, advertise_event_sender })
    }

    pub(crate) async fn start_advertise(
        &mut self,
        request: AdvertiseRequest,
    ) -> Result<(), AdvertiseError> {
        let mut receiver = self.ble_state_sender.subscribe();
        self.observe_peripheral_events()?;
        let state = AdvertisingState::from(self.peripheral_manager.get_state());
        match state {
            AdvertisingState::Unknown => {
                let mut ble_advertise_turned_on = false;
                if receiver.borrow_and_update().advertise == AdvertisingState::On {
                    ble_advertise_turned_on = true;
                } else {
                    let _ = timeout(self.request_timeout, async {
                        loop {
                            if receiver.changed().await.is_err() {
                                warn!("The BLE is in a bad state.");
                                break;
                            }

                            let state = receiver.borrow().advertise;
                            if state == AdvertisingState::On {
                                ble_advertise_turned_on = true;
                                break;
                            }
                        }
                    })
                    .await;
                }
                if !ble_advertise_turned_on {
                    return Err(AdvertiseError::BluetoothDisabled);
                }
            }
            AdvertisingState::On => {}
            AdvertisingState::Off => return Err(AdvertiseError::BluetoothDisabled),
        };

        if *self.advertise_event_sender.borrow() != AdvertisingEvent::Started {
            let mut receiver = self.advertise_event_sender.subscribe();
            self.peripheral_manager.start_advertise(request);
            if *receiver.borrow_and_update() != AdvertisingEvent::Started {
                if timeout(self.request_timeout, receiver.changed()).await.is_err() {
                    warn!(
                        "Failed to start advertise request after timeout {:?}",
                        self.request_timeout
                    );
                    return Err(AdvertiseError::FailedToStart);
                }
                if *receiver.borrow_and_update() != AdvertisingEvent::Started {
                    return Err(AdvertiseError::FailedToStart);
                }
            }
        }

        Ok(())
    }

    /// Starts listening for `PeripheralManagerDelegateEvent` events.
    ///
    /// This function subscribes to events and spawns a Tokio task to handle them.
    /// This function listens general BLE state changes too, actual advertising starts only after `start_advertise` is called.
    fn observe_peripheral_events(&self) -> Result<(), AdvertiseError> {
        let sender = self.ble_state_sender.clone();
        let advertise_sender = self.advertise_event_sender.clone();
        let mut rx = self.peripheral_manager.subscribe();
        // Tokio task does not need to be polled to do work.
        #[allow(clippy::let_underscore_future)]
        let _ = spawn(async move {
            while let Ok(event) = rx.recv().await {
                match event {
                    PeripheralManagerDelegateEvent::StateUpdated { state } => {
                        let val = sender.borrow().scan;
                        let advertise_state = AdvertisingState::from(state);
                        let updated_state = BleState { advertise: advertise_state, scan: val };
                        if sender.send(updated_state).is_err() {
                            warn!("Failed to send BLE status.");
                        }
                    }
                    PeripheralManagerDelegateEvent::AdvertisingStarted => {
                        let res = advertise_sender.send(AdvertisingEvent::Started);
                        if res.is_err() {
                            warn!("Failed to send start advertising event.");
                        }
                    }
                    PeripheralManagerDelegateEvent::AdvertisingStartFailed(e) => {
                        let res = advertise_sender.send(AdvertisingEvent::StartFailed(e));
                        if res.is_err() {
                            warn!("Failed to send fail to start advertising event.");
                        }
                    }
                    _ => {}
                }
            }
        });
        Ok(())
    }
}
