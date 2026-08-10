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

use crate::discovery_engine::{DiscoveryEngine, DiscoveryEngineCallback};
use crate::fused_discovery_engine::discovery_engine_request::PresenceAction::Action;
use crate::fused_discovery_engine::discovery_engine_request::{
    DiscoveryCondition, DiscoveryEngineRequest, DistanceMeasurementAccuracy, Medium,
    PresenceIdentity,
};
use crate::fused_discovery_engine::discovery_engine_result::DiscoveryEngineResult;
use crate::get_discovery_engine;
use crate::network_availability::MockNetworkAvailability;
use crate::presence_feature::MockPresenceFeature;
use ble::api::identifier::Identifier;
use ble::api::uuids::{BleUuid, BleUuidType, TypedBleUuid};
use ble::api::{
    BleApi, BleResult, ScanFilter, ScanPriority, ScanRequest, DEFAULT_BLE_REQUEST_TIMEOUT,
};
use ble::{get_ble_from_fake, Ble, FakeBle};
use std::collections::HashMap;
use tokio::sync::mpsc::{channel, Sender};

const PRESENCE_UUID: BleUuid = BleUuid::Uuid16([0x18, 0x1c]);

struct TestEngineCallback {
    sender: Sender<DiscoveryEngineResult>,
}

impl DiscoveryEngineCallback for TestEngineCallback {
    fn on_update(&self, result: DiscoveryEngineResult) {
        self.sender.try_send(result).unwrap();
    }

    fn on_lost(&self, _result: DiscoveryEngineResult) {}
}

fn get_test_engine(
    ble: Ble,
    engine_callback: TestEngineCallback,
) -> Box<dyn DiscoveryEngine<MockPresenceFeature, MockNetworkAvailability>> {
    let mut feature = MockPresenceFeature::default();
    let _ = feature.expect_enable_screen_off_scanning().return_const(true);

    get_discovery_engine(
        Box::new(engine_callback),
        ble,
        feature,
        MockNetworkAvailability::default(),
    )
}

#[tokio::test]
async fn on_discovery() {
    let mut fake_ble = FakeBle::get(DEFAULT_BLE_REQUEST_TIMEOUT).unwrap();

    let scan_filter = ScanFilter {
        uuid: TypedBleUuid { uuid: PRESENCE_UUID, uuid_type: BleUuidType::ServiceDataUuid },
        allow_extended_adv: true,
        ..ScanFilter::default()
    };
    let request = ScanRequest { scan_filter, scan_priority: ScanPriority::Passive };
    fake_ble.set_expected_request(request);

    #[rustfmt::skip]
    let expected_adv_contents = vec![
        0x00, // version header
        0x26, 0, 0x40, // Length 2 Action DE with value 9 (index 9th bit set)
        0x24, 0, 0x03, // Length 2 PSM DE with value 3.
    ];
    let mut result = BleResult::get_default();
    let uuid = PRESENCE_UUID.to_uuid().unwrap();
    result.identifier = Identifier::new(uuid);
    result.data = HashMap::from([(PRESENCE_UUID, expected_adv_contents.clone())]);

    let action = Action(9);
    let (sender, mut result_receiver) = channel(10);
    let engine_callback = TestEngineCallback { sender };

    let engine = get_test_engine(get_ble_from_fake(fake_ble.clone()).unwrap(), engine_callback);

    let mut engine_request = DiscoveryEngineRequest::default();
    let _ = engine_request.add_medium(Medium::Ble);
    engine_request.add_condition(
        action,
        PresenceIdentity::default(),
        DiscoveryCondition {
            measurement_accuracy: DistanceMeasurementAccuracy::BestAvailable,
            ..Default::default()
        },
    );
    engine.set_request(engine_request);
    fake_ble.set_scan_result(result);

    let result = result_receiver.recv().await.unwrap();
    println!("test received result: {result:?}");
    // From the hard-coded "device name".
    assert_eq!(result.presence_device.endpoint_id.as_u32(), 1346852663);
    assert_eq!(result.presence_device.endpoint_info.psm.unwrap(), 3);
    // From Identifier UUID.
    assert_eq!(
        result.presence_device.endpoint_info.peripheral_id,
        [0, 0, 24, 28, 0, 0, 16, 0, 128, 0, 0, 128, 95, 155, 52, 251]
    );
    assert_eq!(result.presence_device.actions, [action]);
}
