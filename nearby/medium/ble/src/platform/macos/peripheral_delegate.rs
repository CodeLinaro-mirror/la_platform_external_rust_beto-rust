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

use log::{info, warn};
use objc2::rc::Retained;
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_core_bluetooth::{CBL2CAPChannel, CBPeripheral, CBPeripheralDelegate};
use objc2_foundation::NSError;
use objc2_foundation::{NSObject, NSObjectProtocol};
use tokio::sync::mpsc::Sender;

use crate::api::L2capConnectionError;
use crate::platform::macos::l2cap_channel::L2CAPChannel;

define_class!(
     #[derive(Debug)]
     #[unsafe(super = NSObject)]
     #[ivars = Sender<PeripheralDelegateEvent>]
     #[name = "PeripheralDelegate"]
     pub(crate) struct PeripheralDelegate;

    unsafe impl NSObjectProtocol for PeripheralDelegate {}

    unsafe impl CBPeripheralDelegate for PeripheralDelegate {
        #[unsafe(method(peripheral:didOpenL2CAPChannel:error:))]
        unsafe fn peripheral_did_open_l2_capchannel_error(
            &self,
            _peripheral: &CBPeripheral,
            channel: Option<&CBL2CAPChannel>,
            error: Option<&NSError>,
        ){
            if error.is_none() {
                info!("did open l2cap channel successfully.");
                if let Some(chan) = channel {
                    let retained_channel = Retained::<CBL2CAPChannel>::from(chan);

                    if self.ivars().try_send(PeripheralDelegateEvent::DidOpenL2CAPChannel {
                        l2cap_channel: Some(L2CAPChannel::new(retained_channel)),
                        error: None
                    }).is_err() {
                        warn!("Failed to send did connect peripheral event through channel");
                    }
                } else {
                    warn!("didOpenL2CAPChannel: error is nil but channel is also nil!");
                    if self.ivars().try_send(PeripheralDelegateEvent::DidOpenL2CAPChannel {
                        l2cap_channel: None,
                        error: Some(L2capConnectionError::FailedToConnect)
                    }).is_err() {
                        warn!("Failed to send did connect peripheral event through channel");
                    }
                }
            } else {
                info!("failed to open l2cap channel for incoming.");
                if self.ivars().try_send(PeripheralDelegateEvent::DidOpenL2CAPChannel {
                    l2cap_channel: None,
                    error: Some(L2capConnectionError::FailedToConnect) }).is_err() {
                    warn!("Failed to send did connect peripheral event through channel");
                }
            }

        }
    }
);

impl PeripheralDelegate {
    pub(crate) fn new(sender: Sender<PeripheralDelegateEvent>) -> Retained<Self> {
        let this = PeripheralDelegate::alloc().set_ivars(sender);
        // SAFETY:
        // 1. `init` is a valid method on `NSObject`.
        // 2. `init` takes no arguments.
        // 3. `this` is a valid pointer to an allocated instance.
        unsafe { msg_send![super(this), init] }
    }
}

#[allow(unused)]
#[derive(Debug)]
pub(crate) enum PeripheralDelegateEvent {
    DidOpenL2CAPChannel { l2cap_channel: Option<L2CAPChannel>, error: Option<L2capConnectionError> },
}
