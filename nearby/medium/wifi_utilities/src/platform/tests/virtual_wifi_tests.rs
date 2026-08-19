// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// limitations under the License.

use crate::virtual_wifi::VirtualWifiUtilitiesApi;
use crate::{WifiInfraInfo, WifiMediumUtilities, WifiOperationMode};
use std::collections::HashMap;
use std::net::IpAddr;

#[tokio::test]
async fn test_virtual_wifi_basic_properties() {
    let api = VirtualWifiUtilitiesApi::new();

    // Initial properties
    assert!(api.is_wifi_enabled());
    assert!(api.is_p2p_supported().await);
    assert!(api.is_aware_supported().await);

    // Set properties
    api.set_wifi_enabled(false);
    api.set_p2p_supported(false);
    api.set_aware_supported(false);

    assert!(!api.is_wifi_enabled());
    assert!(!api.is_p2p_supported().await);
    assert!(!api.is_aware_supported().await);
}

#[tokio::test]
async fn test_virtual_wifi_frequencies() {
    let api = VirtualWifiUtilitiesApi::new();

    // Default frequencies
    let freqs = api.get_available_frequencies(WifiOperationMode::WifiDirectGroupClient).unwrap();
    assert!(freqs.contains(&2412));
    assert!(freqs.contains(&5180));

    // Custom frequencies
    api.set_available_frequencies(WifiOperationMode::WifiDirectGroupClient, vec![2437]);
    let freqs = api.get_available_frequencies(WifiOperationMode::WifiDirectGroupClient).unwrap();
    assert_eq!(freqs, vec![2437]);

    // Scan frequencies
    let scan_freqs = api.get_scan_frequencies().unwrap();
    assert!(scan_freqs.is_empty());

    let mut new_scan_freqs = HashMap::new();
    let _ = new_scan_freqs.insert(2412, 2);
    api.set_scan_frequencies(new_scan_freqs.clone());
    assert_eq!(api.get_scan_frequencies().unwrap(), new_scan_freqs);
}

#[tokio::test]
async fn test_virtual_wifi_infra_connection() {
    let api = VirtualWifiUtilitiesApi::new();

    let mut rx = api.get_wifi_infra_info_receiver();
    assert!(rx.borrow().is_none());

    // Connect to AP
    let ip = IpAddr::from([192, 168, 1, 1]);
    api.set_wifi_infra_info(Some(WifiInfraInfo {
        ssid: "TestSSID".to_string(),
        connected_ap_frequency: 5180,
        local_address: ip,
    }));

    // Watch channel should receive connection info
    assert!(rx.changed().await.is_ok());
    let info = rx.borrow().clone().unwrap();
    assert_eq!(info.ssid, "TestSSID");
    assert_eq!(info.connected_ap_frequency, 5180);
    assert_eq!(info.local_address, ip);

    // Check direct getters
    assert_eq!(api.get_connected_ap_ssid().unwrap(), Some("TestSSID".to_string()));
    assert_eq!(api.get_connected_ap_frequency().unwrap(), Some(5180));

    // Disconnect
    api.set_wifi_infra_info(None);
    assert!(rx.changed().await.is_ok());
    assert!(rx.borrow().is_none());
    assert_eq!(api.get_connected_ap_ssid().unwrap(), None);
    assert_eq!(api.get_connected_ap_frequency().unwrap(), None);
}
