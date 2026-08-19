// Copyright 2026 Google LLC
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

use crate::tests::android_fakes::{FakeBleFfi, FakeWifiAwareFfi};
use crate::RUNTIME;
use std::sync::Arc;
use tokio::runtime::Builder;

struct TestFixture {
    _ble_ffi: Arc<FakeBleFfi>,
    wifi_aware_ffi: Arc<FakeWifiAwareFfi>,
}

fn init() -> TestFixture {
    let runtime = Builder::new_multi_thread().build().unwrap();
    _ = RUNTIME.set(runtime);
    let ble_ffi = Arc::new(FakeBleFfi::new());
    let wifi_aware_ffi = Arc::new(FakeWifiAwareFfi::default());

    wifi_aware::platform::android::setup_wifi_aware(wifi_aware_ffi.clone());

    TestFixture { _ble_ffi: ble_ffi, wifi_aware_ffi }
}

#[test]
fn test_wifi_aware_multiple_peer_discovery() {
    let fixture = init();
    RUNTIME.get().unwrap().block_on(async {
        use tokio_util::sync::CancellationToken;
        use wifi_aware::platform::android::ffi::WifiAwarePeerFfi;
        use wifi_aware::WifiAwareSubscribeConfig;

        let medium = wifi_aware::get().unwrap();
        let mut medium_lock = medium.lock().await;
        let mut handle = medium_lock
            .start_subscribing(
                WifiAwareSubscribeConfig { service_name: "TestService".into(), service_info: None },
                CancellationToken::new(),
            )
            .await
            .unwrap();

        let mut peers_rx = handle.discovered_peers().unwrap();

        // Simulate peer 1
        let cb = fixture.wifi_aware_ffi.subscriber_callback.lock().unwrap().clone().unwrap();
        cb.on_peer_discovered(WifiAwarePeerFfi {
            service_info: vec![1],
            port: 1234,
            discovery_session_id: 1,
            peer_handle_id: 101,
            session_id_bytes: vec![],
        });

        let p1 = peers_rx.recv().await.unwrap();
        assert_eq!(p1.peer_handle_id, 101);

        // Simulate peer 2
        cb.on_peer_discovered(WifiAwarePeerFfi {
            service_info: vec![2],
            port: 5678,
            discovery_session_id: 1,
            peer_handle_id: 102,
            session_id_bytes: vec![],
        });

        let p2 = peers_rx.recv().await.unwrap();
        assert_eq!(p2.peer_handle_id, 102);
    });
}
