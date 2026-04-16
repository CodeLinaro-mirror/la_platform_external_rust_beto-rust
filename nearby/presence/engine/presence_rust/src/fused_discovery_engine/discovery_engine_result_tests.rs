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

use crate::fused_discovery_engine::device_state::DiscoveredDeviceInfo;
use crate::fused_discovery_engine::discovery_engine_request::{Medium, NearbyMedium};
use crate::fused_discovery_engine::discovery_engine_result::PresenceDevice;

use rstest::*;

// #[case(discovery_device_info_medium, presence_device_medium)]
#[rstest]
#[case(NearbyMedium::Ble, Medium::Ble)]
#[case(NearbyMedium::Lan, Medium::WiFiLan)]
fn presence_device_from_discovered_device_info(
    #[case] medium: NearbyMedium,
    #[case] expected_medium: Medium,
) {
    let discovered_device_info =
        DiscoveredDeviceInfo { presence_medium: medium, ..Default::default() };
    let presence_device = PresenceDevice::from((1, discovered_device_info));
    assert_eq!(presence_device.discovery_medium, expected_medium);
}
