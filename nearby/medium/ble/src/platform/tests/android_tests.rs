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

use crate::api::identifier::{BleAddress, BleAddressType, Identifier};
use crate::api::uuids::{BleUuid, BleUuidType, TypedBleUuid};
use crate::api::{AdvertiseRequest, ScanFilter, ScanPriority, ScanRequest};
use crate::platform::android::ffi::{
    ScanDataType, ScanEventFfi, ScanPriorityFfi, ScanRequestFfi, ScanResultFfi,
};
use crate::platform::android::setup_ble;
use crate::platform::tests::android_fakes::{FakeBleFfi, FakeScanEventReceiver, FuncCall};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;

static FAKE_BLE: LazyLock<FakeBleFfi> = LazyLock::new(|| {
    let fake = FakeBleFfi::new();
    setup_ble(Arc::new(fake.clone()));
    fake
});

static GLOBAL_LOCK: LazyLock<AsyncMutex<()>> = LazyLock::new(|| AsyncMutex::new(()));

#[tokio::test(start_paused = true)]
async fn test_start_scan_discover_and_stop() {
    let _lock = GLOBAL_LOCK.lock().await;
    FAKE_BLE.reset();
    let scan_event_receiver = Arc::new(FakeScanEventReceiver::new());
    FAKE_BLE.set_start_scan_result(Ok(scan_event_receiver.clone()));
    let ble_uuid = BleUuid::Uuid16([0x12, 0x23]);
    let ble_api = crate::get(Duration::from_millis(10000)).unwrap();
    let mut scan_handle = ble_api
        .start_scan(ScanRequest {
            scan_filter: ScanFilter {
                uuid: TypedBleUuid { uuid: ble_uuid, uuid_type: BleUuidType::ServiceDataUuid },
                allow_extended_adv: false,
                ..ScanFilter::default()
            },
            scan_priority: ScanPriority::LowLatency,
        })
        .await
        .unwrap();

    let last_func_call = FAKE_BLE.last_func_call().unwrap();
    assert_eq!(
        last_func_call,
        FuncCall::StartScan {
            filter: ScanRequestFfi {
                filter_uuid: vec![0x12, 0x23],
                priority: ScanPriorityFfi::LowLatency,
            }
        }
    );

    let mut scan_events = scan_handle.events().unwrap();

    scan_event_receiver.send_scan_event(ScanEventFfi::Result(ScanResultFfi {
        ble_address: "11:22:33:44:55:66".to_string(),
        data: vec![1, 2, 3],
        data_type: ScanDataType::ServiceData,
        tx_power_level: -10,
        rssi: -60,
    }));

    let ble_event = scan_events.recv().await.unwrap();

    assert_eq!(
        ble_event.identifier,
        Identifier::new(BleAddress::new(
            [0x11, 0x22, 0x33, 0x44, 0x55, 0x66],
            BleAddressType::Random
        ))
    );
    assert_eq!(ble_event.data, HashMap::from([(ble_uuid, vec![1u8, 2u8, 3u8])]));
    assert_eq!(ble_event.tx_power_level, Some(-10));
    assert_eq!(ble_event.rssi, Some(-60));

    scan_handle.stop_scanning().await.unwrap();

    assert!(scan_event_receiver.is_stopped());
}

#[tokio::test(start_paused = true)]
async fn test_start_advertising() {
    let _lock = GLOBAL_LOCK.lock().await;
    FAKE_BLE.reset();
    let advertising_handle =
        Arc::new(crate::platform::tests::android_fakes::FakeAdvertisingHandleFfi::new());
    FAKE_BLE.set_start_advertising_result(Ok(advertising_handle.clone()));
    let ble_uuid = BleUuid::Uuid16([0x12, 0x23]);
    let ble_api = crate::get(Duration::from_millis(10000)).unwrap();

    let request = AdvertiseRequest {
        priority: crate::api::AdvertisePriority::Balanced,
        is_extended_adv: true,
        data: HashMap::from([(ble_uuid, vec![1, 2, 3])]),
        encoding_type: crate::api::EncodingType::Base64,
        is_connectable: true,
    };

    advertising_handle
        .send_result(crate::platform::android::ffi::AdvertisingEventFfi::StartSuccess);

    let handle = ble_api.start_advertise(request).await.unwrap();

    let last_func_call = FAKE_BLE.last_func_call().unwrap();
    if let FuncCall::StartAdvertising { request: ffi_request } = last_func_call {
        assert_eq!(ffi_request.service_uuid, vec![0x12, 0x23]);
        assert_eq!(ffi_request.data, vec![1, 2, 3]);
        assert_eq!(
            ffi_request.priority,
            crate::platform::android::ffi::AdvertisePriorityFfi::Balanced
        );
        assert!(!ffi_request.legacy);
        assert!(ffi_request.is_connectable);
    } else {
        panic!("Expected StartAdvertising call");
    }

    handle.stop_advertising().await.unwrap();
    assert!(advertising_handle.is_stopped());
}
