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

//! Tests for the Android Wi-Fi Utilities implementation.

use crate::platform::android::ffi::{
    WifiInfraInfoFfi, WifiInfraInfoListenerFfi, WifiOperationModeFfi, WifiUtilitiesFfi,
    WifiUtilityErrorFfi,
};
use crate::platform::android::setup_wifi;
use crate::{WifiOperationMode, WifiUtilityError};
use async_trait::async_trait;
use serial_test::serial;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

struct MockWifiUtilitiesState {
    wifi_enabled: bool,
    p2p_supported: bool,
    aware_supported: bool,
    available_frequencies: HashMap<WifiOperationModeFfi, Result<Vec<u32>, WifiUtilityErrorFfi>>,
    connected_ap_frequency: Result<Option<u32>, WifiUtilityErrorFfi>,
    connected_ap_ssid: Result<Option<String>, WifiUtilityErrorFfi>,
    scan_frequencies: Result<HashMap<u32, u32>, WifiUtilityErrorFfi>,
    listener: Option<Arc<dyn WifiInfraInfoListenerFfi>>,
}

impl std::fmt::Debug for MockWifiUtilitiesState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MockWifiUtilitiesState")
            .field("wifi_enabled", &self.wifi_enabled)
            .field("p2p_supported", &self.p2p_supported)
            .field("aware_supported", &self.aware_supported)
            .field("available_frequencies", &self.available_frequencies)
            .field("connected_ap_frequency", &self.connected_ap_frequency)
            .field("connected_ap_ssid", &self.connected_ap_ssid)
            .field("scan_frequencies", &self.scan_frequencies)
            .field("listener", &self.listener.as_ref().map(|_| "WifiInfraInfoListenerFfi"))
            .finish()
    }
}

impl Default for MockWifiUtilitiesState {
    fn default() -> Self {
        Self {
            wifi_enabled: false,
            p2p_supported: false,
            aware_supported: false,
            available_frequencies: HashMap::new(),
            connected_ap_frequency: Ok(None),
            connected_ap_ssid: Ok(None),
            scan_frequencies: Ok(HashMap::new()),
            listener: None,
        }
    }
}

#[derive(Debug, Default)]
struct MockWifiUtilities {
    state: Mutex<MockWifiUtilitiesState>,
}

#[async_trait]
impl WifiUtilitiesFfi for MockWifiUtilities {
    fn is_wifi_enabled(&self) -> bool {
        self.state.lock().unwrap().wifi_enabled
    }

    async fn is_p2p_supported(&self) -> bool {
        self.state.lock().unwrap().p2p_supported
    }

    async fn is_aware_supported(&self) -> bool {
        self.state.lock().unwrap().aware_supported
    }

    fn get_available_frequencies(
        &self,
        operation_mode: WifiOperationModeFfi,
    ) -> Result<Vec<u32>, WifiUtilityErrorFfi> {
        self.state
            .lock()
            .unwrap()
            .available_frequencies
            .get(&operation_mode)
            .cloned()
            .unwrap_or(Err(WifiUtilityErrorFfi::NotAvailable))
    }

    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, WifiUtilityErrorFfi> {
        self.state.lock().unwrap().connected_ap_frequency.clone()
    }

    fn get_connected_ap_ssid(&self) -> Result<Option<String>, WifiUtilityErrorFfi> {
        self.state.lock().unwrap().connected_ap_ssid.clone()
    }

    fn subscribe_wifi_infra_info(
        &self,
        listener: Arc<dyn WifiInfraInfoListenerFfi>,
    ) -> Result<(), WifiUtilityErrorFfi> {
        self.state.lock().unwrap().listener = Some(listener);
        Ok(())
    }

    fn get_scan_frequencies(&self) -> Result<HashMap<u32, u32>, WifiUtilityErrorFfi> {
        self.state.lock().unwrap().scan_frequencies.clone()
    }
}

static MOCK: OnceLock<Arc<MockWifiUtilities>> = OnceLock::new();

fn get_mock() -> Arc<MockWifiUtilities> {
    MOCK.get_or_init(|| {
        let mock = Arc::new(MockWifiUtilities::default());
        setup_wifi(mock.clone());
        mock
    })
    .clone()
}

#[tokio::test]
#[serial]
async fn test_is_wifi_enabled() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        state.wifi_enabled = true;
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert!(wifi_utils.is_wifi_enabled());

    {
        let mut state = mock.state.lock().unwrap();
        state.wifi_enabled = false;
    }
    assert!(!wifi_utils.is_wifi_enabled());
}

#[tokio::test]
#[serial]
async fn test_is_p2p_supported() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        state.p2p_supported = true;
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert!(wifi_utils.is_p2p_supported().await);

    {
        let mut state = mock.state.lock().unwrap();
        state.p2p_supported = false;
    }
    assert!(!wifi_utils.is_p2p_supported().await);
}

#[tokio::test]
#[serial]
async fn test_is_aware_supported() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        state.aware_supported = true;
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert!(wifi_utils.is_aware_supported().await);

    {
        let mut state = mock.state.lock().unwrap();
        state.aware_supported = false;
    }
    assert!(!wifi_utils.is_aware_supported().await);
}

#[tokio::test]
#[serial]
async fn test_get_available_frequencies_success() {
    let mock = get_mock();
    let frequencies = vec![2412, 2437, 2462];
    {
        let mut state = mock.state.lock().unwrap();
        let _ = state
            .available_frequencies
            .insert(WifiOperationModeFfi::WifiDirectGroupOwner, Ok(frequencies.clone()));
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert_eq!(
        wifi_utils.get_available_frequencies(WifiOperationMode::WifiDirectGroupOwner).unwrap(),
        frequencies
    );
}

#[tokio::test]
#[serial]
async fn test_get_available_frequencies_error() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        let _ = state
            .available_frequencies
            .insert(WifiOperationModeFfi::WifiAware, Err(WifiUtilityErrorFfi::NotAvailable));
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert_eq!(
        wifi_utils.get_available_frequencies(WifiOperationMode::WifiAware).unwrap_err(),
        WifiUtilityError::NotAvailable
    );
}

#[tokio::test]
#[serial]
async fn test_get_connected_ap_frequency_active_connection() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        // STA is connected on frequency 5180.
        state.connected_ap_frequency = Ok(Some(5180));
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert_eq!(wifi_utils.get_connected_ap_frequency().unwrap(), Some(5180));
}

#[tokio::test]
#[serial]
async fn test_get_connected_ap_frequency_no_connection() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        // STA is not connected to any AP.
        state.connected_ap_frequency = Ok(None);
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert_eq!(wifi_utils.get_connected_ap_frequency().unwrap(), None);
}

#[tokio::test]
#[serial]
async fn test_get_connected_ap_frequency_error() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        state.connected_ap_frequency = Err(WifiUtilityErrorFfi::NotAvailable);
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert_eq!(
        wifi_utils.get_connected_ap_frequency().unwrap_err(),
        WifiUtilityError::NotAvailable
    );
}

#[tokio::test]
#[serial]
async fn test_get_connected_ap_ssid_active_connection() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        // STA is connected with SSID "MyAwesomeWifi".
        state.connected_ap_ssid = Ok(Some("MyAwesomeWifi".to_string()));
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert_eq!(wifi_utils.get_connected_ap_ssid().unwrap(), Some("MyAwesomeWifi".to_string()));
}

#[tokio::test]
#[serial]
async fn test_get_connected_ap_ssid_no_connection() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        // STA is not connected to any AP.
        state.connected_ap_ssid = Ok(None);
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert_eq!(wifi_utils.get_connected_ap_ssid().unwrap(), None);
}

#[tokio::test]
#[serial]
async fn test_get_connected_ap_ssid_error() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        state.connected_ap_ssid = Err(WifiUtilityErrorFfi::NotAvailable);
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert_eq!(wifi_utils.get_connected_ap_ssid().unwrap_err(), WifiUtilityError::NotAvailable);
}

#[tokio::test]
#[serial]
async fn test_get_wifi_infra_info_receiver() {
    let mock = get_mock();
    let wifi_utils = crate::get().expect("Should be initialized");

    // Subscribe to get the receiver
    let mut rx = wifi_utils.get_wifi_infra_info_receiver();

    // Initial state should be None
    assert_eq!(*rx.borrow(), None);

    // Retrieve the registered mock listener
    let listener = {
        let state = mock.state.lock().unwrap();
        state.listener.clone().expect("Listener should be registered")
    };

    // Trigger on_wifi_infra_info_changed with Some(WifiInfraInfoFfi)
    listener.on_wifi_infra_info_changed(Some(WifiInfraInfoFfi {
        ssid: "MyAwesomeWifi".to_string(),
        connected_ap_frequency: 5180,
        local_address: "192.168.1.100".to_string(),
    }));

    // Check that receiver got the update
    assert!(rx.changed().await.is_ok());
    assert_eq!(
        *rx.borrow(),
        Some(crate::WifiInfraInfo {
            ssid: "MyAwesomeWifi".to_string(),
            connected_ap_frequency: 5180,
            local_address: "192.168.1.100".parse().unwrap(),
        })
    );

    // Trigger with None
    listener.on_wifi_infra_info_changed(None);
    assert!(rx.changed().await.is_ok());
    assert_eq!(*rx.borrow(), None);
}

#[tokio::test]
#[serial]
async fn test_get_scan_frequencies_success() {
    let mock = get_mock();
    let mut scan_results = HashMap::new();
    let _ = scan_results.insert(2412, 1);
    let _ = scan_results.insert(5180, 2);
    {
        let mut state = mock.state.lock().unwrap();
        state.scan_frequencies = Ok(scan_results.clone());
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert_eq!(wifi_utils.get_scan_frequencies().unwrap(), scan_results);
}

#[tokio::test]
#[serial]
async fn test_get_scan_frequencies_error() {
    let mock = get_mock();
    {
        let mut state = mock.state.lock().unwrap();
        state.scan_frequencies = Err(WifiUtilityErrorFfi::NotAvailable);
    }
    let wifi_utils = crate::get().expect("Should be initialized");
    assert_eq!(wifi_utils.get_scan_frequencies().unwrap_err(), WifiUtilityError::NotAvailable);
}

#[test]
fn test_operation_mode_conversion() {
    assert_eq!(
        WifiOperationModeFfi::from(WifiOperationMode::WifiDirectGroupClient),
        WifiOperationModeFfi::WifiDirectGroupClient
    );
    assert_eq!(
        WifiOperationModeFfi::from(WifiOperationMode::WifiDirectGroupOwner),
        WifiOperationModeFfi::WifiDirectGroupOwner
    );
    assert_eq!(
        WifiOperationModeFfi::from(WifiOperationMode::WifiAware),
        WifiOperationModeFfi::WifiAware
    );
}

#[test]
fn test_error_conversion() {
    assert_eq!(
        WifiUtilityError::from(WifiUtilityErrorFfi::NotAvailable),
        WifiUtilityError::NotAvailable
    );
    assert_eq!(
        WifiUtilityError::from(WifiUtilityErrorFfi::InvalidArgument),
        WifiUtilityError::InvalidArgument
    );
}
