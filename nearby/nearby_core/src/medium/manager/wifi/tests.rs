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

use super::WifiMediumApi;
use std::collections::HashMap;

const LOCAL_FREQUENCIES: &[u32] = &[2412, 2437, 5180, 5200];
const REMOTE_FREQUENCIES: &[u32] = &[2412, 5180, 5240];
const FREQUENCIES_2G: &[u32] = &[2412, 2437];

#[test]
fn test_select_optimal_wifi_frequency_prefers_5ghz() {
    // Shared frequencies [2412, 5180]. Prefer 5GHz (5180).
    let result = WifiMediumApi::select_optimal_wifi_frequency(
        LOCAL_FREQUENCIES,
        REMOTE_FREQUENCIES,
        None,
        None,
        None,
    )
    .expect("Should find a frequency");
    assert_eq!(result, 5180);
}

#[test]
fn test_select_optimal_wifi_frequency_prefers_5ghz_over_2ghz_scc() {
    // Both devices are connected on 2412. 5GHz (5180) is still prioritized.
    let result = WifiMediumApi::select_optimal_wifi_frequency(
        LOCAL_FREQUENCIES,
        REMOTE_FREQUENCIES,
        Some(2412), // local AP frequency
        Some(2412), // remote AP frequency
        None,
    )
    .expect("Should find a frequency");
    assert_eq!(result, 5180);
}

#[test]
fn test_select_optimal_wifi_frequency_fails_when_no_shared_frequencies() {
    // No shared frequencies.
    let remote_frequencies_no_match = vec![5240, 5260];
    let result = WifiMediumApi::select_optimal_wifi_frequency(
        LOCAL_FREQUENCIES,
        &remote_frequencies_no_match,
        None,
        None,
        None,
    );
    assert!(result.is_err());
}

#[test]
fn test_select_optimal_wifi_frequency_prefers_less_busy_frequency() {
    // Shared: [2412, 2437].
    // More APs are operating on 2412 than on 2437.
    // Should pick 2437 (less busy).
    let mut scan_frequencies = HashMap::new();
    let _ = scan_frequencies.insert(2412, 4); // several APs operating
    let _ = scan_frequencies.insert(2437, 1);
    let result = WifiMediumApi::select_optimal_wifi_frequency(
        FREQUENCIES_2G,
        FREQUENCIES_2G,
        None,
        None,
        Some(scan_frequencies),
    )
    .expect("Should find a frequency");
    assert_eq!(result, 2437);
}

#[test]
fn test_select_optimal_wifi_frequency_prefers_scc_on_host_device() {
    // Shared: [2412, 2437].
    // Both devices are connected to different frequencies.
    // Expect that the host device's SCC frequency is selected.
    let result = WifiMediumApi::select_optimal_wifi_frequency(
        FREQUENCIES_2G,
        FREQUENCIES_2G,
        Some(2412), // client AP frequency
        Some(2437), // host AP frequency
        None,
    )
    .expect("Should find a frequency");
    assert_eq!(result, 2437);
}

#[test]
fn test_select_optimal_wifi_frequency_selects_5ghz_when_6ghz_connected() {
    // Both devices are connected to a 6GHz frequency.
    // Expect that a common 5GHz frequency (5180) is selected.
    let result = WifiMediumApi::select_optimal_wifi_frequency(
        LOCAL_FREQUENCIES,
        REMOTE_FREQUENCIES,
        Some(6055),
        Some(6055),
        None,
    )
    .expect("Should find a frequency");
    assert_eq!(result, 5180);
}
