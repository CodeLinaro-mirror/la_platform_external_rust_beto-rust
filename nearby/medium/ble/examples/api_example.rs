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

//! example to show BLE async API with handle.
//!     RUST_LOG=info cargo run --example api_example --features="fake_ble"

/// [`BleUuid`] is only defined for iOS.
#[cfg(target_vendor = "apple")]
mod ios_example {
    use ble::api::identifier::Identifier;
    use ble::api::uuids::BleUuid;
    use ble::api::{BleApi, BleResult, ScanRequest, DEFAULT_BLE_REQUEST_TIMEOUT};
    use ble::FakeBle;
    use log::{error, info};

    const MAX_ADVERTISEMENTS_TO_RECEIVE: i16 = 5;
    /// UUID reserved for Nearby Presence.
    const PRESENCE_UUID: BleUuid = BleUuid::Uuid16([0x18, 0x1c]);

    #[allow(clippy::unwrap_used)]
    pub(crate) async fn show_api_usage() {
        println!("BLE example start. Run with `RUST_LOG=info` to see received BLE packets.");
        env_logger::init();
        let fake_ble = FakeBle::get(DEFAULT_BLE_REQUEST_TIMEOUT).unwrap();
        // Production codes should call ble::get() to return the Ble instance.
        if let Ok(ble) = ble::get_ble_from_fake(fake_ble.clone()) {
            let result = ble.start_scan(ScanRequest::default()).await;
            match result {
                Err(e) => {
                    error! {"Failed to start BLE scan: {e}"}
                }
                Ok(mut scanner) => {
                    if let Ok(mut receiver) = scanner.events() {
                        for i in 0..MAX_ADVERTISEMENTS_TO_RECEIVE {
                            let mut result = BleResult::get_default();
                            let uuid = PRESENCE_UUID.to_uuid().unwrap();
                            result.identifier = Identifier::new(uuid);
                            result.tx_power_level = Some(i);
                            fake_ble.set_scan_result(result);

                            match receiver.recv().await {
                                None => info!("BLE stopped scanning. "),
                                Some(result) => info!("Test received scan result: {result:?}"),
                            }
                        }
                        if scanner.stop_scanning().await.is_err() {
                            error!("Failed to topped scanning.");
                        }
                    } else {
                        error!("Can't get a scan handle.");
                    }
                }
            }
        } else {
            error!("Failed to get a BLE instance.");
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    #[cfg(target_vendor = "apple")]
    ios_example::show_api_usage().await;
}
