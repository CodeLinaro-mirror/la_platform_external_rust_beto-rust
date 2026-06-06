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

use crate::medium::MediumError;
use ::wifi_direct::{WifiDirectError, WifiDirectGroupToken, WifiDirectMedium};
use ::wifi_utilities::{WifiMediumUtilities, WifiUtilityError};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;

#[cfg(test)]
mod tests;

#[derive(Debug)]
pub(super) struct WifiMediumApi {
    /// The Wi-Fi Direct API interface.
    #[allow(unused)]
    pub(super) wifi_direct_api: Arc<AsyncMutex<dyn WifiDirectMedium>>,
    /// The Wi-Fi Utilities API interface.
    #[allow(unused)]
    pub(super) wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>>,
}

/// WifiMediumApi
impl WifiMediumApi {
    const BAND_24_GHZ_START_FREQ_MHZ: u32 = 2412;
    const BAND_24_GHZ_END_FREQ_MHZ: u32 = 2484;
    const BAND_5_GHZ_START_FREQ_MHZ: u32 = 5160;
    const BAND_5_GHZ_END_FREQ_MHZ: u32 = 5885;
    const DFS_START_FREQ_MHZ: u32 = 5260;
    const DFS_END_FREQ_MHZ: u32 = 5720;

    pub(super) fn new(
        wifi_direct_api: Arc<AsyncMutex<dyn WifiDirectMedium>>,
        wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>>,
    ) -> Self {
        Self { wifi_direct_api, wifi_utilities_api }
    }

    #[cfg_attr(not(any(test, feature = "test-util")), allow(dead_code))]
    pub fn validate_ssid_and_passphrase(ssid: &str, passphrase: &str) -> bool {
        !ssid.is_empty() && !passphrase.is_empty()
    }

    #[allow(unused)]
    pub async fn remove_wifi_direct_connection(
        &self,
        group_token: WifiDirectGroupToken,
    ) -> Result<(), MediumError> {
        self.wifi_direct_api.lock().await.remove_group(group_token).await.map_err(MediumError::from)
    }

    fn is_2ghz_frequency(frequency: u32) -> bool {
        (Self::BAND_24_GHZ_START_FREQ_MHZ..=Self::BAND_24_GHZ_END_FREQ_MHZ).contains(&frequency)
    }

    fn is_5ghz_frequency(frequency: u32) -> bool {
        (Self::BAND_5_GHZ_START_FREQ_MHZ..=Self::BAND_5_GHZ_END_FREQ_MHZ).contains(&frequency)
    }

    fn is_dfs_frequency(frequency: u32) -> bool {
        (Self::DFS_START_FREQ_MHZ..=Self::DFS_END_FREQ_MHZ).contains(&frequency)
    }

    /// Given a list of frequencies and a map of scan results, sort the frequencies in increasing
    /// order by how often they appear in the scan results.
    fn sort_frequencies_by_busyness(
        frequencies: &[u32],
        scan_results: &HashMap<u32, u32>,
    ) -> Vec<u32> {
        let mut sorted_freqs = Vec::new();
        let mut busy_freqs = Vec::new();
        for &freq in frequencies {
            if let Some(num_results) = scan_results.get(&freq) {
                // If this frequency appears in the scan results, store a pair
                // representing (frequency, number of instances in the scan results)
                busy_freqs.push((freq, *num_results));
            } else {
                // If it's not in the scan results, then push it to the front of the return list
                sorted_freqs.push(freq);
            }
        }

        // Sort the busy frequencies in increasing order by the second element in the tuple
        busy_freqs.sort_by(|left, right| left.1.cmp(&right.1));

        // Append the sorted busy frequencies to the result
        sorted_freqs.extend(busy_freqs.into_iter().map(|(key, _value)| key));
        sorted_freqs
    }

    fn prioritize_element_if_exists(target_elem: &u32, list: &mut [u32]) -> bool {
        if let Some(pos) = list.iter().position(|x| x == target_elem) {
            // For the sublist from the start of the list until the target position,
            // rotate right by 1 element. For example, if the list is [0, 1, 2, 3] and the target
            // is at position 2, we take the sublist [0, 1, 2] and it rotate once to [2, 0, 1].
            // The final list would be [2, 0, 1, 3].
            if let Some(sub_list) = list.get_mut(..=pos) {
                sub_list.rotate_right(1);
            }
            return true;
        }
        false
    }

    fn prioritize_scc_frequency_if_exists(
        scc_freq_optional: &Option<u32>,
        freqs_2g: &mut [u32],
        freqs_5g: &mut [u32],
    ) {
        let Some(frequency) = scc_freq_optional else { return };
        if !Self::prioritize_element_if_exists(frequency, freqs_2g) {
            let _ = Self::prioritize_element_if_exists(frequency, freqs_5g);
        }
    }

    pub fn select_optimal_wifi_frequency(
        local_frequencies: &[u32],
        remote_frequencies: &[u32],
        local_ap_frequency: Option<u32>,
        remote_ap_frequency: Option<u32>,
        scan_frequencies: Option<HashMap<u32, u32>>,
    ) -> Result<u32, MediumError> {
        log::info!("Local AP frequency:  {local_ap_frequency:?}");
        log::info!("Remote AP frequency: {remote_ap_frequency:?}");

        let local_set: HashSet<_> = local_frequencies.iter().copied().collect();
        let remote_set: HashSet<_> = remote_frequencies.iter().copied().collect();
        let shared_frequencies: HashSet<_> = local_set.intersection(&remote_set).copied().collect();
        if shared_frequencies.is_empty() {
            log::info!("No shared frequencies are available");
            return Err(MediumError::InvalidState);
        }

        let mut freqs_2g = Vec::new();
        let mut freqs_5g = Vec::new();
        for freq in shared_frequencies {
            if Self::is_2ghz_frequency(freq) {
                freqs_2g.push(freq);
            }
            if Self::is_5ghz_frequency(freq) || Self::is_dfs_frequency(freq) {
                freqs_5g.push(freq);
            }
        }

        // Sort the frequencies by busyness if scan results are available
        if let Some(scan_map) = scan_frequencies {
            freqs_2g = Self::sort_frequencies_by_busyness(&freqs_2g, &scan_map);
            freqs_5g = Self::sort_frequencies_by_busyness(&freqs_5g, &scan_map);
        }

        Self::prioritize_scc_frequency_if_exists(
            &remote_ap_frequency,
            &mut freqs_2g,
            &mut freqs_5g,
        );
        Self::prioritize_scc_frequency_if_exists(&local_ap_frequency, &mut freqs_2g, &mut freqs_5g);

        log::info!("Available 2GHz frequencies: {freqs_2g:?}");
        log::info!("Available 5GHz frequencies: {freqs_5g:?}");

        // Select a frequency, prioritizing 5G if possible
        if let Some(&freq) = freqs_5g.first() {
            log::info!("Selecting 5GHz frequency {freq}");
            return Ok(freq);
        }
        if let Some(&freq) = freqs_2g.first() {
            log::info!("Selecting 2GHz frequency {freq}");
            return Ok(freq);
        }

        log::error!("No 2GHz or 5GHz frequencies are available");
        Err(MediumError::InvalidState)
    }
}

impl From<WifiDirectError> for MediumError {
    fn from(error: WifiDirectError) -> Self {
        match error {
            WifiDirectError::InvalidArgument => MediumError::InvalidArgument,
            WifiDirectError::NotAvailable => MediumError::InvalidState,
            WifiDirectError::OperationCancelled => MediumError::OperationCancelled,
            WifiDirectError::OperationFailed => {
                MediumError::ConnectionFailed("Wi-Fi Direct connection failed".to_string())
            }
        }
    }
}

impl From<WifiUtilityError> for MediumError {
    fn from(error: WifiUtilityError) -> Self {
        match error {
            WifiUtilityError::InvalidArgument => MediumError::InvalidArgument,
            WifiUtilityError::NotAvailable => MediumError::InvalidState,
        }
    }
}
