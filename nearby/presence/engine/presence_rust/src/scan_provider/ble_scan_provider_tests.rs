// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::fused_discovery_engine::discovery_engine_request::Priority;
use crate::scan_provider::ble_scan_provider::BleScanProvider;
use crate::scan_provider::{ScanCallback, ScanEvent, ScanProvider};
use ble::api::identifier::Identifier;
use ble::api::uuids::{BleUuid, BleUuidType, TypedBleUuid};
use ble::api::{
    BleApi, BleResult, ScanFilter, ScanPriority, ScanRequest, DEFAULT_BLE_REQUEST_TIMEOUT,
};
use ble::FakeBle;
use std::collections::HashMap;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

const PRESENCE_UUID: BleUuid = BleUuid::Uuid16([0x18, 0x1c]);

pub struct ScanCallbackImpl {
    scan_event_tx: UnboundedSender<ScanEvent>,
}

impl ScanCallback for ScanCallbackImpl {
    fn on_scan_event(&self, event: ScanEvent) {
        self.scan_event_tx.send(event).unwrap();
    }
}

#[tokio::test]
async fn test_update() {
    let (scan_event_tx, mut scan_event_rx) = unbounded_channel();
    let scan_callback = ScanCallbackImpl { scan_event_tx };
    let mut fake_ble = FakeBle::get(DEFAULT_BLE_REQUEST_TIMEOUT).unwrap();
    let scan_filter = ScanFilter {
        uuid: TypedBleUuid { uuid: PRESENCE_UUID, uuid_type: BleUuidType::ServiceDataUuid },
        allow_extended_adv: true,
        ..ScanFilter::default()
    };
    let request = ScanRequest { scan_filter, scan_priority: ScanPriority::LowPower };
    fake_ble.set_expected_request(request);

    let ble_scan_provider =
        BleScanProvider::new(ble::get_ble_from_fake(fake_ble.clone()).unwrap(), scan_callback);
    // The same priority by the set_expected_request().
    ble_scan_provider.update(Priority::LowPower);

    let expected_adv_contents = vec![1, 2, 3];
    let mut result = BleResult::get_default();
    let uuid = PRESENCE_UUID.to_uuid().unwrap();
    result.identifier = Identifier::new(uuid);
    result.data = HashMap::from([(PRESENCE_UUID, expected_adv_contents.clone())]);
    fake_ble.set_scan_result(result);

    let expected_event = scan_event_rx.recv().await.unwrap();
    assert!(matches!(expected_event, ScanEvent::Discovered(discovered)
        if discovered.advertisement_contents == expected_adv_contents ));
}
