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

#![allow(unsafe_code)]

use crate::api::uuids::BleUuid;
use crate::api::{AdvertiseError, AdvertiseRequest, BleLibError, EncodingType};
use crate::platform::macos::ascii85::encode;
use base64::Engine as _;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use log::warn;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DeclaredClass};
use objc2::{AnyThread, ClassType};
use objc2_core_bluetooth::{
    CBATTRequest, CBAdvertisementDataLocalNameKey, CBAdvertisementDataServiceUUIDsKey, CBCentral,
    CBCharacteristic, CBL2CAPChannel, CBManagerState, CBPeripheralManager,
    CBPeripheralManagerDelegate, CBService, CBL2CAPPSM, CBUUID,
};
use objc2_foundation::{NSArray, NSError, NSMutableDictionary, NSString};
use std::sync::RwLock;
use tokio::sync::mpsc::{channel, Receiver, Sender};

pub struct RetainedCBPeripheralManager(Retained<CBPeripheralManager>);
unsafe impl Send for PeripheralManager {}
unsafe impl Sync for PeripheralManager {}

const CHANNEL_SIZE: usize = 100;

// Unused code: this powers the event stream via the use of a tokio sender.
#[allow(dead_code)]
struct RetainedPeripheralManagerDelegate(Retained<PeripheralManagerDelegate>);

#[allow(dead_code)]
pub(crate) struct PeripheralManager {
    pub(crate) manager: RetainedCBPeripheralManager,
    event_rx: RwLock<Option<Receiver<PeripheralManagerDelegateEvent>>>,
    delegate: RetainedPeripheralManagerDelegate,
    dispatch_queue: DispatchRetained<DispatchQueue>,
}

unsafe impl Send for PeripheralManagerDelegate {}
unsafe impl Sync for PeripheralManagerDelegate {}

impl PeripheralManager {
    pub(crate) fn new() -> Result<Self, BleLibError> {
        let (tx, rx) = channel(CHANNEL_SIZE);
        let delegate = PeripheralManagerDelegate::new(tx);
        let dyn_delegate: &ProtocolObject<dyn CBPeripheralManagerDelegate> =
            ProtocolObject::from_ref(&*delegate);
        let queue = DispatchQueue::new("peripheral_queue", DispatchQueueAttr::SERIAL);
        // SAFETY: We are not setting any attributes that changes how `msg_send_id` handles memory management.
        let manager = RetainedCBPeripheralManager({
            unsafe {
                CBPeripheralManager::initWithDelegate_queue(
                    CBPeripheralManager::alloc(),
                    Some(dyn_delegate),
                    Some(queue.as_ref()),
                )
            }
        });
        let retained_delegate = RetainedPeripheralManagerDelegate(delegate);
        Ok(Self {
            manager,
            event_rx: RwLock::new(Some(rx)),
            delegate: retained_delegate,
            dispatch_queue: queue,
        })
    }

    pub(crate) fn get_state(&self) -> CBManagerState {
        // SAFETY:
        // - `self.manager.0` is a valid pointer to a `CBPeripheralManager` instance.
        // - The `state()` method on `CBPeripheralManager` is a valid Objective-C method call.
        // - `self.manager` is assumed to be initialized and valid for the lifetime of `self`.
        unsafe { self.manager.0.state() }
    }

    pub(crate) fn start_advertise(&self, request: AdvertiseRequest) {
        // Both service UUIDs and GATT UUIDs are set under CBAdvertisementDataServiceUUIDsKey.
        // Service data is encoded as a string using ascii85 and placed under CBAdvertisementDataLocalNameKey.
        // See more details: go/overloaded_uuid
        let adv_uuid_map = NSMutableDictionary::new();
        let advertising_data = request.data;
        let mut keys_vec: Vec<BleUuid> = Vec::new();
        // We can only set 1 string as local name, so we only find the first non-empty value
        if let Some(data) = advertising_data.values().find(|x| !x.is_empty()) {
            let local_name_value = Retained::into_super(NSString::from_str(
                match request.encoding_type {
                    EncodingType::Base64 => {
                        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data.as_slice())
                    }
                    EncodingType::Base85 => encode(data.as_slice()),
                }
                .as_str(),
            ));
            // SAFETY: Underlying implementation will have the ownership of the value we insert in the `adv_uuid_map`
            unsafe {
                // If the dictionary did not have this key present, None is returned. We do not need to use this result.
                adv_uuid_map.insert(CBAdvertisementDataLocalNameKey, local_name_value.as_ref());
            }
        }

        for ble_uuid in advertising_data.keys() {
            keys_vec.push(*ble_uuid);
        }
        let uuid_vec: Vec<Retained<CBUUID>> = keys_vec.iter().map(|x| x.into()).collect();
        let uuids = Retained::into_super(NSArray::from_retained_slice(&uuid_vec));
        // SAFETY: Underlying implementation will have the ownership of the value we insert in the `adv_uuid_map`
        unsafe {
            // If the dictionary did not have this key present, None is returned. We do not need to use this result.
            adv_uuid_map.insert(CBAdvertisementDataServiceUUIDsKey, uuids.as_ref());
        }
        // SAFETY:
        // - `self.manager.0` is a valid pointer to a `CBPeripheralManager` instance.
        // - The `startAdvertising()` method on `CBPeripheralManager` is a valid Objective-C method call.
        // - `self.manager` is assumed to be initialized and valid for the lifetime of `self`.
        unsafe {
            self.manager.0.startAdvertising(Some(adv_uuid_map.as_super()));
        }
    }

    pub(crate) fn stop_advertise(&self) {
        // SAFETY:
        // - `self.manager.0` is a valid pointer to a `CBPeripheralManager` instance.
        // - The `stopAdvertising()` method on `CBPeripheralManager` is a valid Objective-C method call.
        // - `self.manager` is assumed to be initialized and valid for the lifetime of `self`.
        unsafe {
            self.manager.0.stopAdvertising();
        }
    }

    // TODO: plumb this.
    #[allow(dead_code)]
    pub(crate) fn is_advertising(&self) -> bool {
        // SAFETY:
        // - `self.manager.0` is a valid pointer to a `CBPeripheralManager` instance.
        // - The `isAdvertising()` method on `CBPeripheralManager` is a valid Objective-C method call.
        // - `self.manager` is assumed to be initialized and valid for the lifetime of `self`.
        unsafe { self.manager.0.isAdvertising() }
    }

    pub(crate) fn subscribe_to_events(
        &self,
    ) -> Result<Receiver<PeripheralManagerDelegateEvent>, AdvertiseError> {
        self.event_rx.write().map_err(|_| AdvertiseError::FailedToStart)?.take().ok_or_else(|| {
            warn!("Subscribe should only be called once");
            AdvertiseError::FailedToStart
        })
    }
}

// # Safety
//
// According to the doc, using `define_class` macro requires writing a few unsafe markers, and we meet all the requirements
// * We are not touching any invariants that superclass ClassType::Super have.
// * No Drop implementation.
define_class!(
     #[derive(Debug)]
     #[unsafe(super = NSObject)]
     #[name = "PeripheralManagerDelegate"]
     #[ivars = Sender<PeripheralManagerDelegateEvent>]
     pub(crate) struct PeripheralManagerDelegate;

    unsafe impl NSObjectProtocol for PeripheralManagerDelegate {}

     unsafe impl CBPeripheralManagerDelegate for PeripheralManagerDelegate {
        #[unsafe(method(peripheralManagerDidUpdateState:))]
        fn delegate_peripheralmanagerdidupdatestate(&self, peripheral: &CBPeripheralManager) {
            let state = unsafe { peripheral.state() };
            if self.ivars()
                    .try_send(PeripheralManagerDelegateEvent::StateUpdated {state}).is_err() {
                        warn!("Failed to send StateUpdated event through channel");
                    }
        }

        #[unsafe(method(peripheralManagerDidStartAdvertising:error:))]
        fn delegate_peripheralmanagerdidstartadvertising_error(
            &self,
            _: &CBPeripheralManager,
            error: Option<&NSError>,
        ) {
            match error {
                Some(error) => {
                    let error_string = error.localizedDescription().to_string();
                    if self.ivars()
                    .try_send(PeripheralManagerDelegateEvent::AdvertisingStartFailed(error_string)).is_err() {
                        warn!("Failed to send AdvertisingStartFailed event through channel");
                    }
                }
                None => {
                    if self.ivars().try_send(PeripheralManagerDelegateEvent::AdvertisingStarted).is_err() {
                        warn!("Failed to send AdvertisingStarted event through channel");
                    }
                }
            }
        }

        #[unsafe(method(peripheralManager:didAddService:error:))]
        fn delegate_peripheralmanager_didaddservice_error(
            &self,
            _: &CBPeripheralManager ,
            _service: &CBService,
            _error: Option<&NSError>,
        ) {}

        #[unsafe(method(peripheralManager:central:didSubscribeToCharacteristic:))]
        fn delegate_peripheralmanager_central_didsubscribetocharateristic(
            &self,
            _peripheral: &CBPeripheralManager,
            _central: &CBCentral,
            _characteristic: &CBCharacteristic,
        ) {}

        #[unsafe(method(peripheralManager:central:didUnsubscribeFromCharacteristic:))]
        fn delegate_peripheralmanager_central_didunsubscribetocharateristic(
            &self,
            _peripheral: &CBPeripheralManager,
            _central: &CBCentral,
            _characteristic: &CBCharacteristic,
        ) {}

         #[unsafe(method(peripheralManager:didReceiveReadRequest:))]
         fn delegate_peripheralmanager_didreceivereadrequest(
            &self,
            _manager: &CBPeripheralManager,
            _request: &CBATTRequest,
        ) {}

        #[unsafe(method(peripheralManager:didReceiveWriteRequests:))]
         fn delegate_peripheralmanager_didreceivewriterequests(
            &self,
            _peripheral: &CBPeripheralManager,
            _requests: &NSArray<CBATTRequest>,
        ) {}

        #[unsafe(method(peripheralManager:didPublishL2CAPChannel:error:))]
        fn delegate_peripheralmanager_didpublishl2capchannel_error(
            &self,
            _peripheral: &CBPeripheralManager,
            _psm: CBL2CAPPSM,
            _error: Option<&NSError>,
        ) {}

        #[unsafe(method(peripheralManager:didUnpublishL2CAPChannel:error:))]
        fn delegate_peripheralmanager_didunpublishl2capchannel_error(
            &self,
            _peripheral: &CBPeripheralManager,
            _psm: CBL2CAPPSM,
            _error: Option<&NSError>,
        ) {}

        #[unsafe(method(peripheralManager:didOpenL2CAPChannel:error:))]
        fn delegate_peripheralmanager_didopenl2capchannel_error(
            &self,
            _peripheral: &CBPeripheralManager,
            _channel: &CBL2CAPChannel,
            _error: Option<&NSError>,
        ) {}
    }
);

#[derive(Debug)]
pub(crate) enum PeripheralManagerDelegateEvent {
    StateUpdated { state: CBManagerState },
    AdvertisingStarted,
    AdvertisingStartFailed(String),
}

impl PeripheralManagerDelegate {
    pub(crate) fn new(sender: Sender<PeripheralManagerDelegateEvent>) -> Retained<Self> {
        let this = PeripheralManagerDelegate::alloc().set_ivars(sender);
        // SAFETY: We are not setting any attributes that changes how `msg_send_id` handles memory management.
        unsafe { msg_send![super(this), init] }
    }
}
