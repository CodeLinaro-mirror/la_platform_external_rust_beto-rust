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
use crate::api::{AdvertiseRequest, BleLibError, EncodingType, L2capConnectionError};
use crate::platform::macos::ascii85::encode;
use crate::platform::macos::l2cap_channel::L2CAPChannel;
use base64::Engine as _;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use log::{info, warn};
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
use std::time::Duration;
use tokio::sync::broadcast;

#[derive(Clone, Debug)]
pub struct RetainedCBPeripheralManager(pub Retained<CBPeripheralManager>);
unsafe impl Send for RetainedCBPeripheralManager {}
unsafe impl Sync for RetainedCBPeripheralManager {}
unsafe impl Send for PeripheralManager {}
unsafe impl Sync for PeripheralManager {}

const CHANNEL_SIZE: usize = 100;

/// Maximum duration to wait for CoreBluetooth XPC daemon state transitions (e.g., PoweredOn or PSM publication).
const XPC_STATE_TIMEOUT: Duration = Duration::from_millis(100);

// Unused code: this powers the event stream via the use of a tokio sender.
#[allow(dead_code)]
struct RetainedPeripheralManagerDelegate(Retained<PeripheralManagerDelegate>);

#[allow(dead_code)]
pub(crate) struct PeripheralManager {
    pub(crate) manager: RetainedCBPeripheralManager,
    event_tx: broadcast::Sender<PeripheralManagerDelegateEvent>,
    delegate: RetainedPeripheralManagerDelegate,
    dispatch_queue: DispatchRetained<DispatchQueue>,
}

unsafe impl Send for PeripheralManagerDelegate {}
unsafe impl Sync for PeripheralManagerDelegate {}

impl PeripheralManager {
    pub(crate) fn new() -> Result<Self, BleLibError> {
        let (tx, _rx) = broadcast::channel(CHANNEL_SIZE);
        let delegate = PeripheralManagerDelegate::new(tx.clone());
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
        Ok(Self { manager, event_tx: tx, delegate: retained_delegate, dispatch_queue: queue })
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
                        // Align with Unified Protocol spec: encode using standard Base64 instead of URL-safe
                        // unpadded Base64 to reconcile broadcaster and scanner behavior.
                        base64::engine::general_purpose::STANDARD.encode(data.as_slice())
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

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<PeripheralManagerDelegateEvent> {
        self.event_tx.subscribe()
    }

    #[allow(clippy::expect_used)]
    pub(crate) fn start_l2cap_server(&self) -> u16 {
        let mut rx = self.subscribe();
        let mut psm = 0;
        // Reliable approach based on system state: poll the active CBManagerState directly from CoreBluetooth.
        let mut is_powered_on = self.get_state() == CBManagerState::PoweredOn;
        if !is_powered_on {
            info!("start_l2cap_server: waiting for CBManagerState::PoweredOn...");
            // 1. Wait for `bluetoothd` to initialize `CBPeripheralManager` and transition its state to `PoweredOn`.
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(async {
                    let _ = tokio::time::timeout(XPC_STATE_TIMEOUT, async {
                        while let Ok(event) = rx.recv().await {
                            if let PeripheralManagerDelegateEvent::StateUpdated { state } = event {
                                if state == CBManagerState::PoweredOn {
                                    is_powered_on = true;
                                    break;
                                }
                            }
                        }
                    })
                    .await;
                });
            });
            // Fallback check directly against the system state in case the delegate event was missed
            if !is_powered_on && self.get_state() == CBManagerState::PoweredOn {
                is_powered_on = true;
            }
        }

        if is_powered_on {
            info!("start_l2cap_server: CBManagerState::PoweredOn confirmed. Publishing L2CAP channel...");
            unsafe {
                self.manager.0.publishL2CAPChannelWithEncryption(false);
            }
            // 2. Wait for CoreBluetooth to publish the L2CAP channel and return the assigned PSM.
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(async {
                    let _ = tokio::time::timeout(XPC_STATE_TIMEOUT, async {
                        while let Ok(event) = rx.recv().await {
                            if let PeripheralManagerDelegateEvent::DidPublishL2capChannel {
                                psm: published_psm,
                                error,
                            } = event
                            {
                                if let Some(err) = error {
                                    info!("didpublishl2capchannel failed with error {err}");
                                } else {
                                    info!("didpublishl2capchannel is called successfully");
                                    psm = published_psm;
                                }
                                break;
                            }
                        }
                    })
                    .await;
                });
            });
        } else {
            warn!("start_l2cap_server: CBManagerState::PoweredOn timeout!");
        }
        info!("start_l2cap_server finished with PSM {psm}");
        psm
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
     #[ivars = broadcast::Sender<PeripheralManagerDelegateEvent>]
     pub(crate) struct PeripheralManagerDelegate;

    unsafe impl NSObjectProtocol for PeripheralManagerDelegate {}

     unsafe impl CBPeripheralManagerDelegate for PeripheralManagerDelegate {
        #[unsafe(method(peripheralManagerDidUpdateState:))]
        fn delegate_peripheralmanagerdidupdatestate(&self, peripheral: &CBPeripheralManager) {
            let state = unsafe { peripheral.state() };
            let _ = self.ivars().send(PeripheralManagerDelegateEvent::StateUpdated {state});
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
                    let _ = self.ivars().send(PeripheralManagerDelegateEvent::AdvertisingStartFailed(error_string));
                }
                None => {
                    let _ = self.ivars().send(PeripheralManagerDelegateEvent::AdvertisingStarted);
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
            psm: CBL2CAPPSM,
            error: Option<&NSError>,
        ) {
            let err_str = error.map(|e| e.localizedDescription().to_string());
            let _ = self.ivars().send(PeripheralManagerDelegateEvent::DidPublishL2capChannel { psm, error: err_str });
        }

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
            peripheral: &CBPeripheralManager,
            channel: &CBL2CAPChannel,
            error: Option<&NSError>,
        ) {
            info!("l2cap channel is opened. error: {error:?}");
            let retained_peripheral = Retained::from(peripheral);
            let retained_channel = Retained::from(channel);

            if error.is_none() {
                info!("l2cap channel is opened OK");
            }

            let _ = self.ivars().send(
                PeripheralManagerDelegateEvent::L2CAPChannelOpened(
                    RetainedCBPeripheralManager(retained_peripheral),
                    L2CAPChannel::new(retained_channel),
                    error.map(|_| L2capConnectionError::FailedToConnect)));
        }
    }
);

#[derive(Clone, Debug)]
pub(crate) enum PeripheralManagerDelegateEvent {
    StateUpdated { state: CBManagerState },
    AdvertisingStarted,
    AdvertisingStartFailed(String),
    L2CAPChannelOpened(RetainedCBPeripheralManager, L2CAPChannel, Option<L2capConnectionError>),
    DidPublishL2capChannel { psm: u16, error: Option<String> },
}

impl PeripheralManagerDelegate {
    pub(crate) fn new(sender: broadcast::Sender<PeripheralManagerDelegateEvent>) -> Retained<Self> {
        let this = PeripheralManagerDelegate::alloc().set_ivars(sender);
        // SAFETY: We are not setting any attributes that changes how `msg_send_id` handles memory management.
        unsafe { msg_send![super(this), init] }
    }
}
