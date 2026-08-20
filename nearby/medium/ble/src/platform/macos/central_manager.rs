#![allow(unsafe_code)]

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

use crate::api::identifier::Identifier;
use crate::api::uuids::BleUuid;
use crate::api::{BleLibError, L2capConnectionError};
use crate::platform::macos::central_manager_delegate::{
    CentralManagerDelegate, CentralManagerDelegateEvent,
};
use crate::platform::macos::l2cap_channel::L2CAPChannel;
use crate::platform::macos::peripheral_delegate::{PeripheralDelegate, PeripheralDelegateEvent};
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use log::{debug, info, warn};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{msg_send, AnyThread};
use objc2_core_bluetooth::{
    CBCentralManager, CBCentralManagerDelegate, CBCentralManagerFeature,
    CBCentralManagerScanOptionAllowDuplicatesKey, CBManagerState, CBPeripheral, CBUUID,
};
use objc2_foundation::{NSArray, NSMutableDictionary, NSNumber, NSUUID};
use std::sync::Arc;
use std::sync::RwLock;
use std::thread;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::sync::mpsc::{channel, Receiver};

const CHANNEL_SIZE: usize = 100;

struct RetainedCBCentralManager(Retained<CBCentralManager>);

unsafe impl Send for RetainedCBCentralManager {}
unsafe impl Sync for RetainedCBCentralManager {}

#[allow(unused)]
struct RetainedCentralManagerDelegate(Retained<CentralManagerDelegate>);

unsafe impl Send for RetainedCentralManagerDelegate {}
unsafe impl Sync for RetainedCentralManagerDelegate {}

#[allow(dead_code)]
#[derive(Clone, Debug)]
struct RetainedPeripheralDelegate(Retained<PeripheralDelegate>);

unsafe impl Send for RetainedPeripheralDelegate {}
unsafe impl Sync for RetainedPeripheralDelegate {}

#[allow(unused)]
#[derive(Clone, Debug)]
pub(crate) struct RetainedCBPeripheral {
    pub(crate) peripheral: Retained<CBPeripheral>,
    event_rx: Arc<RwLock<Option<Receiver<PeripheralDelegateEvent>>>>,
    delegate: RetainedPeripheralDelegate,
    dispatch_queue: DispatchRetained<DispatchQueue>,
}

impl RetainedCBPeripheral {
    pub(crate) fn new(peripheral: Retained<CBPeripheral>) -> Self {
        let (tx, rx) = channel(CHANNEL_SIZE);
        let delegate = PeripheralDelegate::new(tx);
        let queue = DispatchQueue::new("central_queue", DispatchQueueAttr::SERIAL);
        let dyn_delegate: &ProtocolObject<dyn objc2_core_bluetooth::CBPeripheralDelegate> =
            ProtocolObject::from_ref(&*delegate);

        unsafe {
            let _: () = msg_send![
                &*peripheral,
                setDelegate: dyn_delegate
            ];
        }

        let retained_delegate = RetainedPeripheralDelegate(delegate);
        Self {
            peripheral,
            event_rx: Arc::new(RwLock::new(Some(rx))),
            delegate: retained_delegate,
            dispatch_queue: queue,
        }
    }

    pub(crate) fn subscribe_to_events(
        &self,
    ) -> Result<Receiver<PeripheralDelegateEvent>, L2capConnectionError> {
        self.event_rx.write().map_err(|_| L2capConnectionError::FailedToConnect)?.take().ok_or_else(
            || {
                warn!("Subscribe should only be called once");
                L2capConnectionError::FailedToConnect
            },
        )
    }
}

unsafe impl Send for RetainedCBPeripheral {}
unsafe impl Sync for RetainedCBPeripheral {}

/// Manages a BLE Central device.
pub(crate) struct CentralManager {
    /// The underlying Core Bluetooth central manager object to communicate with system Bluetooth.
    /// This object is retained by the `CentralManager` to ensure it lives as long as the Rust object.
    manager: RetainedCBCentralManager,
    /// A broadcast sender to distribute events from the Core Bluetooth delegate.
    event_tx: broadcast::Sender<CentralManagerDelegateEvent>,
    /// The Core Bluetooth delegate object handles events from the `manager`.
    /// It's retained by the `CentralManager` for the duration of the manager's lifetime.
    /// This delegate is responsible for sending events to the `event_tx` receiver.
    #[allow(unused)]
    delegate: RetainedCentralManagerDelegate,
    /// The dispatch queue on which Core Bluetooth operations are performed.
    /// It is created and retained by the `CentralManager` during `CentralManager::new()` for the duration of its lifetime.
    #[allow(unused)]
    dispatch_queue: DispatchRetained<DispatchQueue>,
}

impl CentralManager {
    pub(crate) fn new() -> Result<Self, BleLibError> {
        let (tx, _rx) = broadcast::channel(CHANNEL_SIZE);
        let delegate = CentralManagerDelegate::new(tx.clone());
        let queue = DispatchQueue::new("central_queue", DispatchQueueAttr::SERIAL);
        let dyn_delegate: &ProtocolObject<dyn CBCentralManagerDelegate> =
            ProtocolObject::from_ref(&*delegate);

        let manager = RetainedCBCentralManager({
            // SAFETY:
            // 1. `CBCentralManager::alloc()` and `initWithDelegate:queue:` are valid methods on `CBCentralManager`.
            // 2. `delegate` is a valid pointer to a `CentralManagerDelegate` object, which implements the `CBCentralManagerDelegate` protocol, matching the expected delegate type.
            // 3. `queue_ptr` is a valid pointer to a `DispatchQueue`, matching the expected queue type.
            // 4. The receiver (CBCentralManager) is a valid object pointer.
            // 5. This call is made on the correct thread as specified by the dispatch queue.
            // 6. RetainedCBCentralManager wrapper ensures lifetime of the object.
            unsafe {
                CBCentralManager::initWithDelegate_queue(
                    CBCentralManager::alloc(),
                    Some(dyn_delegate),
                    Some(queue.as_ref()),
                )
            }
        });
        let retained_delegate = RetainedCentralManagerDelegate(delegate);
        Ok(Self { manager, event_tx: tx, delegate: retained_delegate, dispatch_queue: queue })
    }

    pub(crate) fn get_state(&self) -> CBManagerState {
        // SAFETY: The method call `state` is inherently unsafe. Now it is safe because:
        // - `self.manager.0` is a valid pointer to a `CBCentralManager` instance.
        // - The `state()` method on `CBCentralManager` is a valid Objective-C method call.
        // - `self.manager` is assumed to be initialized and valid for the lifetime of `self`.
        unsafe { self.manager.0.state() }
    }

    pub(crate) fn start_scan(&self, ble_uuid: BleUuid) {
        debug!("CentralManager::start_scan: Invoking CoreBluetooth scanForPeripheralsWithServices for CBUUID 0x{ble_uuid}");
        let uuids: Vec<Retained<CBUUID>> = [ble_uuid].iter().map(|x| x.into()).collect();
        let options = NSMutableDictionary::new();
        let allow_duplicates = Retained::into_super(Retained::into_super(NSNumber::new_bool(true)));
        options.insert(
            // SAFETY: `CBCentralManagerScanOptionAllowDuplicatesKey` is a defined key in
            // `CBCentralManagerConstants` within `objc2_core_bluetooth` crate.
            unsafe { CBCentralManagerScanOptionAllowDuplicatesKey },
            allow_duplicates.as_ref(),
        );
        // SAFETY:
        // 1. `self.manager.0` is a valid pointer to a `CBCentralManager` instance.
        // 2. `scanForPeripheralsWithServices_options` is a valid method on `CBCentralManager`.
        // 3. `uuids` is a valid `Vec<CBUUID>` that is converted into a valid `NSArray` of `CBUUID` objects.
        // 4. The lifetime of the temporary `NSArray` is managed such that it lives long enough for the method call, as it is a copy of the values within the passed in the `ble_uuid`.
        unsafe {
            self.manager.0.scanForPeripheralsWithServices_options(
                Some(NSArray::from_retained_slice(&uuids)).as_deref(),
                Some(&options),
            );
        }
    }

    pub(crate) fn stop_scan(&self) {
        // SAFETY: The method call `stopScan` is inherently unsafe. Now it is safe because:
        // - `self.manager.0` is a valid pointer to a `CBCentralManager` instance.
        // - The `stop_scan()` method on `CBCentralManager` is a valid Objective-C method call.
        // - `self.manager` is assumed to be initialized and valid for the lifetime of `self`.
        unsafe {
            self.manager.0.stopScan();
        }
    }

    pub(crate) fn is_scanning(&self) -> bool {
        // SAFETY: The method call `isScanning` is inherently unsafe. Now it is safe because:
        // - `self.manager.0` is a valid pointer to a `CBCentralManager` instance.
        // - The `isScanning()` method on `CBCentralManager` is a valid Objective-C method call.
        // - `self.manager` is assumed to be initialized and valid for the lifetime of `self`.
        unsafe { self.manager.0.isScanning() }
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<CentralManagerDelegateEvent> {
        self.event_tx.subscribe()
    }

    pub(crate) fn supports_extended_scan() -> bool {
        // SAFETY: The method call `supportsFeatures` is inherently unsafe. Now it is safe because:
        // - The `supportsFeatures` method on `struct` is a valid Objective-C method call.
        // - `CBCentralManagerFeature::ExtendedScanAndConnect` is a valid provided by the `objc2-core-bluetooth` crate
        unsafe {
            CBCentralManager::supportsFeatures(CBCentralManagerFeature::ExtendedScanAndConnect)
        }
    }

    pub(crate) fn connect(&self, identifier: Identifier, psm: u16) -> Option<L2CAPChannel> {
        unsafe {
            debug!("L2CAP: Initiating CoC client connection to peer {identifier:?} on PSM {psm}");
            // Try to retrieve the peripheral first.
            let bytes = identifier.as_bytes();

            let uuid: Retained<NSUUID> = msg_send![
                NSUUID::alloc(),
                initWithUUIDBytes: bytes.as_ptr()
            ];

            let uuids = [uuid];
            let uuid_array = NSArray::from_retained_slice(&uuids);
            // wait for 500ms to ensure state is ready, otherwise retrieve call will fail
            thread::sleep(Duration::from_millis(500));
            let peripherals = self.manager.0.retrievePeripheralsWithIdentifiers(&uuid_array);

            let Some(peripheral_obj) = peripherals.firstObject() else {
                warn!("L2CAP: Peer peripheral {identifier:?} not found in CBCentralManager");
                return None;
            };

            debug!("L2CAP: Found peer peripheral {identifier:?}, connecting...");

            let mut rx = self.subscribe();

            self.manager.0.connectPeripheral_options(&peripheral_obj, None);

            // wait for connect event
            loop {
                let event = tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(rx.recv())
                });
                let Ok(event_val) = event else {
                    warn!("L2CAP: CentralManager event channel closed unexpectedly");
                    return None;
                };
                match event_val {
                    CentralManagerDelegateEvent::DidConnectPeripheral { peripheral } => {
                        debug!("L2CAP: Connected to peer peripheral, opening CoC channel on PSM {psm}...");

                        // Start to open L2CAP channel
                        let mut peripheral_rx = peripheral.subscribe_to_events().ok()?;
                        peripheral.peripheral.openL2CAPChannel(psm);

                        let mut elapsed_ms = 0;
                        loop {
                            match peripheral_rx.try_recv() {
                                Ok(PeripheralDelegateEvent::DidOpenL2CAPChannel {
                                    l2cap_channel,
                                    error,
                                }) => {
                                    if error.is_none() {
                                        info!("L2CAP: Successfully established CoC channel with peer on PSM {psm}");
                                        return l2cap_channel;
                                    } else {
                                        warn!("L2CAP: Failed to open CoC channel on PSM {psm}: {error:?}");
                                        return None;
                                    }
                                }
                                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                                    if elapsed_ms >= 10000 {
                                        warn!("L2CAP: Timed out waiting 10s for DidOpenL2CAPChannel on PSM {psm}");
                                        return None;
                                    }
                                    thread::sleep(Duration::from_millis(50));
                                    elapsed_ms += 50;
                                }
                                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                                    warn!("L2CAP: Delegate channel disconnected waiting for L2CAP CoC on PSM {psm}");
                                    return None;
                                }
                            }
                        }
                    }
                    CentralManagerDelegateEvent::DidConnectPeripheralError { error } => {
                        warn!("L2CAP: Failed to connect peripheral: {error:?}");
                        return None;
                    }
                    _ => {}
                }
            }
        }
    }
}
