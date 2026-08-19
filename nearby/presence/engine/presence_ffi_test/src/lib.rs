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

#[cfg(test)]
#[cfg(target_vendor = "apple")]
mod tests {
    use ble::api::identifier::Identifier;
    use ble::api::uuids::BleUuid;
    use ble::api::uuids::{BleUuidType, TypedBleUuid};
    use ble::api::{
        BleApi, BleResult, ScanFilter, ScanPriority, ScanRequest, DEFAULT_BLE_REQUEST_TIMEOUT,
    };
    use ble::Ble;
    use ble::{get_ble_from_fake, FakeBle};
    use np_discovery::discovery_engine::{DiscoveryEngine, DiscoveryEngineCallback};
    use np_discovery::endpoint_info_ffi::{
        endpoint_info_insert, EndpointInfoFfi, PERIPHERAL_ID_MAX_SIZE, PERIPHERAL_ID_TYPE_UUID,
    };
    use np_discovery::fused_discovery_engine::discovery_engine_request::PresenceAction::Action;
    use np_discovery::fused_discovery_engine::discovery_engine_request::{
        DiscoveryCondition, DiscoveryEngineRequest, DistanceMeasurementAccuracy, Medium,
        PresenceIdentity,
    };
    use np_discovery::fused_discovery_engine::discovery_engine_result::DiscoveryEngineResult;
    use np_discovery::fused_discovery_engine::endpoint_id::EndpointId;
    use np_discovery::fused_discovery_engine::endpoint_info::EndpointInfo;
    use np_discovery::get_discovery_engine;
    use np_discovery::network_availability::MockNetworkAvailability;
    use np_discovery::presence_feature::MockPresenceFeature;
    use std::collections::HashMap;
    use tokio::sync::mpsc::channel;
    use tokio::sync::mpsc::Sender;

    extern crate libc;
    extern "C" {
        fn retrieve_endpoint_info_in_c(endpoint_id: libc::c_uint) -> EndpointInfoFfi;
    }

    const PRESENCE_UUID: BleUuid = BleUuid::Uuid16([0x18, 0x1c]);
    const PERIPHERAL_ID_SIZE: usize = 16;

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

    #[test]
    fn verify_endpoint_info() {
        unsafe {
            let endpoint_id = EndpointId::from_u32(1);
            let info =
                EndpointInfo { peripheral_id: [2u8; PERIPHERAL_ID_SIZE].into(), psm: Some(3) };
            endpoint_info_insert(endpoint_id, info);

            let info_ffi = retrieve_endpoint_info_in_c(1);
            assert!(info_ffi.valid);
            assert_eq!(info_ffi.endpoint_id, 1);
            let expected_peripheral_id: [u8; PERIPHERAL_ID_MAX_SIZE] =
                [[2u8; PERIPHERAL_ID_SIZE], [0; PERIPHERAL_ID_MAX_SIZE - PERIPHERAL_ID_SIZE]]
                    .concat()
                    .try_into()
                    .unwrap();
            assert_eq!(info_ffi.peripheral_id, expected_peripheral_id);
            assert_eq!(info_ffi.psm, 3);
        }
    }

    #[tokio::test]
    async fn verify_np_discovery_ffi_api() {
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
        assert_eq!(result.presence_device.actions, [action]);
        // From the hard-coded "device name".
        assert_eq!(result.presence_device.endpoint_id.as_u32(), 1346852663);
        assert_eq!(result.presence_device.endpoint_info.psm.unwrap(), 3);
        // From Identifier UUID.
        assert_eq!(
            result.presence_device.endpoint_info.peripheral_id,
            [0, 0, 24, 28, 0, 0, 16, 0, 128, 0, 0, 128, 95, 155, 52, 251]
        );

        unsafe {
            let info_ffi = retrieve_endpoint_info_in_c(1346852663);
            assert!(info_ffi.valid);
            assert_eq!(info_ffi.endpoint_id, 1346852663);
            assert_eq!(info_ffi.peripheral_id_size, PERIPHERAL_ID_SIZE as u32);
            assert_eq!(info_ffi.peripheral_id_type, PERIPHERAL_ID_TYPE_UUID);
            assert_eq!(
                info_ffi.peripheral_id,
                [
                    0, 0, 24, 28, 0, 0, 16, 0, 128, 0, 0, 128, 95, 155, 52, 251, 0, 0, 0, 0, 0, 0,
                    0, 0, 0, 0, 0, 0, 0, 0, 0, 0
                ]
            );
            assert_eq!(info_ffi.psm, 3);
        }
    }
}
