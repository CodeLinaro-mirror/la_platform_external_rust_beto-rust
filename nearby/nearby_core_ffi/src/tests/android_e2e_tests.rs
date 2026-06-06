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

use crate::android::setup_dependencies;
use crate::tests::android_fakes::{
    FakeBleFfi, FakeNetworkFfi, FakeWifiAwareFfi, FakeWifiDirectFfi, FakeWifiUtilitiesFfi,
};
use crate::types::{
    BroadcastProtocolFfi, BroadcastRequestFfi, PresenceFfi, ServiceIdFfi, VisibilityScopeFfi,
};
use crate::{BetoCoreClient, RUNTIME};
use std::sync::Arc;
use tokio::runtime::Builder;

struct TestFixture {
    ble_ffi: Arc<FakeBleFfi>,
    network_ffi: Arc<FakeNetworkFfi>,
}

fn init() -> TestFixture {
    let runtime = Builder::new_multi_thread().build().unwrap();
    _ = RUNTIME.set(runtime);
    let ble_ffi = Arc::new(FakeBleFfi::new());
    let network_ffi = Arc::new(FakeNetworkFfi::default());
    let wifi_aware_ffi = Arc::new(FakeWifiAwareFfi::default());
    let wifi_direct_ffi = Arc::new(FakeWifiDirectFfi::default());
    let wifi_utilities_ffi = Arc::new(FakeWifiUtilitiesFfi::default());

    setup_dependencies(
        ble_ffi.clone(),
        None, // mdns
        network_ffi.clone(),
        wifi_direct_ffi.clone(),
        wifi_aware_ffi.clone(),
        wifi_utilities_ffi.clone(),
        "/data/user/0/com.google.android.nearby.betocore.demo/downloads".to_string(),
        "/data/user/0/com.google.android.nearby.betocore.demo".to_string(),
    );
    TestFixture { ble_ffi, network_ffi }
}

#[test]
fn test_discovery_side_e2e() {
    let fixture = init();
    let client = BetoCoreClient::default();
    RUNTIME.get().unwrap().block_on(async {
        let handle = client
            .start_broadcast(BroadcastRequestFfi {
                protocol: BroadcastProtocolFfi::Presence(PresenceFfi {
                    service_id: ServiceIdFfi { id: vec![9] }, // QuickShare
                    data_elements: vec![],
                    visibility_scope: VisibilityScopeFfi::Everyone,
                    device_capabilities: None,
                }),
                environment: None,
                shared_secret: None,
            })
            .await
            .unwrap();
    });
}
