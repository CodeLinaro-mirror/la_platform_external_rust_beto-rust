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
use crate::api::L2capConnectionError;
use crate::platform::macos::central_manager::RetainedCBPeripheral;
use log::{info, warn};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_core_bluetooth::{
    CBAdvertisementDataLocalNameKey, CBAdvertisementDataServiceDataKey,
    CBAdvertisementDataServiceUUIDsKey, CBAdvertisementDataTxPowerLevelKey, CBCentralManager,
    CBCentralManagerDelegate, CBManagerState, CBPeripheral, CBUUID,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSNumber, NSString};
use objc2_foundation::{NSObject, NSObjectProtocol};
use std::collections::HashMap;
use tokio::sync::broadcast;
use uuid::Uuid;

define_class!(
     #[derive(Debug)]
     #[unsafe(super = NSObject)]
     #[ivars = broadcast::Sender<CentralManagerDelegateEvent>]
     #[name = "CentralManagerDelegate"]
     pub(crate) struct CentralManagerDelegate;

    unsafe impl NSObjectProtocol for CentralManagerDelegate {}

    unsafe impl CBCentralManagerDelegate for CentralManagerDelegate {
        #[unsafe(method(centralManagerDidUpdateState:))]
        fn delegate_centralmanagerdidupdatestate(&self, central: &CBCentralManager) {
            // SAFETY: Calling `central.state()` is safe as it is a method provided by the `CBCentralManager` object,
            // which is guaranteed to be valid in this context.
            let state = unsafe { central.state() };
            let _ = self.ivars().send(CentralManagerDelegateEvent::StateUpdated {state});
        }

        #[unsafe(method(centralManager:didDiscoverPeripheral:advertisementData:RSSI:))]
        fn delegate_centralmanager_diddiscoverperipheral_advertisementdata_rssi(
            &self,
            _central: &CBCentralManager,
            peripheral: &CBPeripheral,
            adv_data: &NSDictionary<NSString, AnyObject>,
            rssi_val: &NSNumber,
        ) {
            // SAFETY: Calling `peripheral.identifier()` is safe as it is a method provided by
            // the `CBPeripheral` object, which is guaranteed to be valid in this context.
            let peripheral_identifier = unsafe { peripheral.identifier() };
            let uuid_str = peripheral_identifier.UUIDString().to_string();
            let uuid_result = Uuid::parse_str(&uuid_str);
            let uuid = match uuid_result {
                Ok(paresed_uuid) => {paresed_uuid}
                Err(e) => {
                    warn!("Error parsing UUID: {e}");
                    return;
                }
            };

            // SAFETY: Calling `CBAdvertisementDataServiceDataKey` is safe because it is a constant,
            // and it is used to retrieve a value from a valid `NSDictionary`.
            let service_data_ptr_option = adv_data.objectForKey(unsafe { CBAdvertisementDataServiceDataKey });
            let mut data = HashMap::new();
            if let Some(service_data_obj) = service_data_ptr_option {
                // Service data should always be a dictionary. AnyObject fits any Objective-C type,
                // so this cast is safe.
                #[allow(clippy::expect_used)]
                let service_data_dict: Retained<NSDictionary<AnyObject, AnyObject>> = Retained::downcast(service_data_obj).expect("Should always be a UUID -> Data dictionary!");

                for service_uuid_key in service_data_dict.keys() {
                    let ns_data = service_data_dict.objectForKey(&service_uuid_key);
                    if ns_data.is_none() { continue; }
                    let cbuuid = service_uuid_key.downcast_ref::<CBUUID>();
                    if cbuuid.is_none() { continue; }
                    // The documentation for `CBAdvertisementDataServiceDataKey` mentions that the
                    // map is always going to be CBUUID -> NSData. Therefore, expect()ing here is
                    // safe.
                    // https://developer.apple.com/documentation/corebluetooth/cbadvertisementdataservicedatakey?language=objc
                    #[allow(clippy::expect_used)]
                    let id = BleUuid::try_from(cbuuid.expect("Should have a CBUUID!"));
                    if let (Ok(id_val), Some(ns_data_val)) = (id, ns_data.and_then(|data| Retained::downcast::<NSData>(data.clone()).ok()).map(|data| data.to_vec())) {
                         let _ = data.insert(id_val, ns_data_val);
                    }
                }
            }

            // SAFETY: Calling `CBAdvertisementDataServiceUUIDsKey` is safe because it is a constant
            // provided by the `objc2-core-bluetooth` crate, and it is used to retrieve a value from a valid `NSDictionary`.
            let service_uuids_ptr_option = adv_data.objectForKey(unsafe { CBAdvertisementDataServiceUUIDsKey });
            let service_uuids: Vec<BleUuid> = if let Some(service_uuids_value) = service_uuids_ptr_option {
                // SAFETY: Casting and dereferencing `service_uuids_array` is safe
                // `NSDictionary` is expected to have a valid pointer to a `NSArray<CBUUID>`,
                // according to the documentation for CBAdvertisementDataServiceUUIDsKey
                #[allow(clippy::expect_used)]
                let services: Retained<NSArray<AnyObject>> = Retained::downcast(service_uuids_value).expect("Should be an array of AnyObject!");

                services
                    .iter()
                    .filter_map(|uuid_obj| {
                        let uuid = Retained::downcast::<CBUUID>(uuid_obj).ok()?;
                        BleUuid::try_from(uuid.as_ref()).ok()
                    })
                    .collect()
            } else {
                Vec::new()
            };

            // SAFETY: Calling `CBAdvertisementDataLocalNameKey` is safe because it is a constant
            // provided by the `objc2-core-bluetooth` crate, and it is used to retrieve a value from a valid `NSDictionary`.
            let local_name_ns = adv_data
                .objectForKey(unsafe { CBAdvertisementDataLocalNameKey })
                .and_then(|name| {
                    Retained::downcast::<NSString>(name).ok()
                });
            let local_name = local_name_ns
                .map(|ns| ns.to_string());

            // SAFETY: Calling `CBAdvertisementDataTxPowerLevelKey` is safe because it is a constant
            // provided by the `objc2-core-bluetooth` crate, and it is used to retrieve a value from a valid `NSDictionary`.
            let tx_power_level_ns = adv_data
                .objectForKey(unsafe { CBAdvertisementDataTxPowerLevelKey })
                .and_then(|value| {
                    Retained::downcast::<NSNumber>(value).ok()
                });
            let tx_power_level = tx_power_level_ns
                .map(|ns| ns.as_i16());

            let rssi = Some(rssi_val.as_i16());

            let peripheral = Peripheral {
                identifier: Identifier::new(uuid),
                service_data: data,
                service_uuids,
                tx_power_level,
                rssi,
                local_name,
            };

            // If we fail to send, this points to a bug in our code.
            let _ = self.ivars().send(CentralManagerDelegateEvent::DidDiscoverPeripheral {peripheral});
        }

        #[unsafe(method(centralManager:didConnectPeripheral:))]
        fn delegate_central_manager_did_connect_peripheral(
            &self,
            _central: &CBCentralManager,
            peripheral: &CBPeripheral,
        ){
            info!("did connect peripheral is called.");
            let retained_peripheral = Retained::from(peripheral);
            let peripheral_wrapper = RetainedCBPeripheral::new(retained_peripheral);
            let _ = self.ivars().send(CentralManagerDelegateEvent::DidConnectPeripheral { peripheral: peripheral_wrapper });
        }

        #[unsafe(method(centralManager:didFailToConnectPeripheral:error:))]
        unsafe fn central_manager_did_fail_to_connect_peripheral_error(
            &self,
            _central: &CBCentralManager,
            _peripheral: &CBPeripheral,
            error: Option<&NSError>,
        ){
            info!("did connect peripheral error {error:?}.");
            let _ = self.ivars().send(CentralManagerDelegateEvent::DidConnectPeripheralError { error: L2capConnectionError::FailedToConnect });
        }
    }
);

#[derive(Clone, Debug)]
pub(crate) enum CentralManagerDelegateEvent {
    StateUpdated { state: CBManagerState },
    DidDiscoverPeripheral { peripheral: Peripheral },
    DidConnectPeripheral { peripheral: RetainedCBPeripheral },
    DidConnectPeripheralError { error: L2capConnectionError },
}

impl CentralManagerDelegate {
    pub(crate) fn new(sender: broadcast::Sender<CentralManagerDelegateEvent>) -> Retained<Self> {
        let this = CentralManagerDelegate::alloc().set_ivars(sender);
        // SAFETY:
        // 1. `init` is a valid method on `NSObject` (the superclass of `CentralManagerDelegate`).
        // 2. `init` takes no arguments.
        // 3. `this` is a valid pointer to an allocated `CentralManagerDelegate` instance.
        unsafe { msg_send![super(this), init] }
    }
}

/// The structure represents a Bluetooth Low Energy scan result obtained from an Apple device.
/// Combines data from CBPeripheral, advertisement data (NSDictionary), and RSSI (NSNumber).
/// Values are sourced from the centralManager:didDiscoverPeripheral delegate callback.
#[derive(Clone, Debug)]
pub(crate) struct Peripheral {
    /// A unique identifier for the BLE device.
    pub(crate) identifier: Identifier,
    /// A hash map containing service data.
    pub(crate) service_data: HashMap<BleUuid, Vec<u8>>,
    /// A collection containing service UUIDs.
    pub(crate) service_uuids: Vec<BleUuid>,
    /// An optional signed 16-bit integer representing the transmit power level in dBm, if available.
    pub(crate) tx_power_level: Option<i16>,
    /// An optional signed 16-bit integer representing the received signal strength indicator (RSSI) in dBm, if available.
    pub(crate) rssi: Option<i16>,
    /// For Android advertiser, it means the Android device's local name.
    /// However, this field handles a special case for Apple advertising devices.
    /// Due to limitations on advertising service data, some advertisers (like us) encode bytes format data as an ascii85 string within CBAdvertisementDataLocalNameKey.
    /// We will pass this value to upper layer to determine how to handle the data depending on the filter value.
    pub(crate) local_name: Option<String>,
}
