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

use crate::api::uuids::BleUuid;
use crate::api::{BleLibError, ScanError};
use crate::platform::macos::central_manager_delegate::{
    CentralManagerDelegate, CentralManagerDelegateEvent,
};
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use log::warn;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::AnyThread;
use objc2_core_bluetooth::{
    CBCentralManager, CBCentralManagerDelegate, CBCentralManagerFeature,
    CBCentralManagerScanOptionAllowDuplicatesKey, CBManagerState, CBUUID,
};
use objc2_foundation::{NSArray, NSMutableDictionary, NSNumber};
use std::sync::RwLock;
use tokio::sync::mpsc::{channel, Receiver};

const CHANNEL_SIZE: usize = 100;

struct RetainedCBCentralManager(Retained<CBCentralManager>);

unsafe impl Send for RetainedCBCentralManager {}
unsafe impl Sync for RetainedCBCentralManager {}

#[allow(unused)]
struct RetainedCentralManagerDelegate(Retained<CentralManagerDelegate>);

unsafe impl Send for RetainedCentralManagerDelegate {}
unsafe impl Sync for RetainedCentralManagerDelegate {}

/// Manages a BLE Central device.
pub(crate) struct CentralManager {
    /// The underlying Core Bluetooth central manager object to communicate with system Bluetooth.
    /// This object is retained by the `CentralManager` to ensure it lives as long as the Rust object.
    manager: RetainedCBCentralManager,
    /// A receiver for events from the Core Bluetooth delegate. Events can be Bluetooth updates
    /// or scan results.
    /// The receiver's lifetime is tied to the `delegate` field.
    event_rx: RwLock<Option<Receiver<CentralManagerDelegateEvent>>>,
    /// The Core Bluetooth delegate object handles events from the `manager`.
    /// It's retained by the `CentralManager` for the duration of the manager's lifetime.
    /// This delegate is responsible for sending events to the `event_rx` receiver.
    #[allow(unused)]
    delegate: RetainedCentralManagerDelegate,
    /// The dispatch queue on which Core Bluetooth operations are performed.
    /// It is created and retained by the `CentralManager` during `CentralManager::new()` for the duration of its lifetime.
    #[allow(unused)]
    dispatch_queue: DispatchRetained<DispatchQueue>,
}

impl CentralManager {
    pub(crate) fn new() -> Result<Self, BleLibError> {
        let (tx, rx) = channel(CHANNEL_SIZE);
        let delegate = CentralManagerDelegate::new(tx);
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
        Ok(Self {
            manager,
            event_rx: RwLock::new(Some(rx)),
            delegate: retained_delegate,
            dispatch_queue: queue,
        })
    }

    pub(crate) fn get_state(&self) -> CBManagerState {
        // SAFETY: The method call `state` is inherently unsafe. Now it is safe because:
        // - `self.manager.0` is a valid pointer to a `CBCentralManager` instance.
        // - The `state()` method on `CBCentralManager` is a valid Objective-C method call.
        // - `self.manager` is assumed to be initialized and valid for the lifetime of `self`.
        unsafe { self.manager.0.state() }
    }

    pub(crate) fn start_scan(&self, ble_uuid: BleUuid) {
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

    pub(crate) fn subscribe_to_events(
        &self,
    ) -> Result<Receiver<CentralManagerDelegateEvent>, ScanError> {
        self.event_rx.write().map_err(|_| ScanError::FailedToStart)?.take().ok_or_else(|| {
            warn!("Subscribe should only be called once");
            ScanError::FailedToStart
        })
    }

    pub(crate) fn supports_extended_scan() -> bool {
        // SAFETY: The method call `supportsFeatures` is inherently unsafe. Now it is safe because:
        // - The `supportsFeatures` method on `struct` is a valid Objective-C method call.
        // - `CBCentralManagerFeature::ExtendedScanAndConnect` is a valid provided by the `objc2-core-bluetooth` crate
        unsafe {
            CBCentralManager::supportsFeatures(CBCentralManagerFeature::ExtendedScanAndConnect)
        }
    }
}
