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

//! Test BLE API with the faked implementation.
/// [`BleUuid`] is only defined for iOS.
#[cfg(target_vendor = "apple")]
#[cfg(feature = "fake_ble")]
#[allow(clippy::indexing_slicing, clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod tests {
    use ble::api::identifier::Identifier;
    use ble::api::uuids::{BleUuid, BleUuidType, TypedBleUuid};
    use ble::api::{
        BleApi, BleResult, ScanFilter, ScanPriority, ScanRequest, DEFAULT_BLE_REQUEST_TIMEOUT,
    };
    use ble::FakeBle;

    const PRESENCE_UUID: BleUuid = BleUuid::Uuid16([0x18, 0x1c]);
    const MAX_ADVERTISEMENTS_TO_RECEIVE: i16 = 5;
    #[tokio::test]
    async fn test_fake_ble_scan() {
        let scan_filter = ScanFilter {
            uuid: TypedBleUuid { uuid: PRESENCE_UUID, uuid_type: BleUuidType::ServiceDataUuid },
            allow_extended_adv: true,
            ..ScanFilter::default()
        };
        let request = ScanRequest { scan_filter, scan_priority: ScanPriority::LowPower };

        let mut ble = FakeBle::get(DEFAULT_BLE_REQUEST_TIMEOUT).unwrap();

        ble.set_expected_request(request.clone());
        let result = ble.start_scan(request).await;
        match result {
            Err(e) => {
                panic! {"Failed to start BLE scan: {e}"}
            }
            Ok(mut scanner) => {
                let mut num_msg_received = 0;
                let mut receiver = scanner.events().unwrap();
                for i in 0..MAX_ADVERTISEMENTS_TO_RECEIVE {
                    let mut result = BleResult::get_default();
                    let uuid = PRESENCE_UUID.to_uuid().unwrap();
                    result.identifier = Identifier::new(uuid);
                    result.tx_power_level = Some(i);
                    ble.set_scan_result(result);

                    if let Some(received_result) = receiver.recv().await {
                        assert_eq!(received_result.tx_power_level, Some(i));
                        num_msg_received += 1;
                    }
                }
                assert_eq!(num_msg_received, MAX_ADVERTISEMENTS_TO_RECEIVE);
                scanner.stop_scanning().await.unwrap();
                assert!(receiver.is_empty());
            }
        }
    }
}
