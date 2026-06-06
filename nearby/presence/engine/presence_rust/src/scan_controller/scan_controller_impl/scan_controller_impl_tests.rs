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
use crate::fused_discovery_engine::discovery_engine_request::NearbyMedium;
use crate::scan_controller::scan_controller_impl::ScanControllerProcessor;
use crate::scan_controller::{DiscoveryEvent, MockScanControllerCallback};
use crate::scan_provider::{Connectable, Discovered, ScanId};
use std::panic;

#[test]
fn on_decoded() {
    let mut controller =
        ScanControllerProcessor::new(Box::new(MockScanControllerCallback::default()));
    let info = DiscoveredDeviceInfo::default();
    let discovered = Discovered {
        scan_id: ScanId { id: 1 },
        medium: NearbyMedium::Ble,
        connectable: Connectable::BleConnectable,
        ..Default::default()
    };
    let discovery_event = controller.on_decoded(&discovered, info.clone());
    match discovery_event {
        Some(DiscoveryEvent::Discovered(_device_id, matched_info)) => {
            assert_eq!(matched_info.presence_medium, NearbyMedium::Ble)
        }
        _ => {
            panic!("Should be discovered event.")
        }
    }
    let decoded_device_ids = controller.decoded_device_ids.clone();
    assert_eq!(decoded_device_ids.len(), 1);
    assert_eq!(
        decoded_device_ids.into_values().collect::<Vec<(ScanId, NearbyMedium)>>()[0],
        (ScanId { id: 1 }, NearbyMedium::Ble)
    );
}

#[test]
fn on_lost() {
    let mut callback = MockScanControllerCallback::default();
    let _ = callback
        .expect_on_scan_controller_event()
        .times(1)
        .withf(|event| matches!(event, DiscoveryEvent::Lost(_)))
        .return_const(());
    let mut controller = ScanControllerProcessor::new(Box::new(callback));
    let info = DiscoveredDeviceInfo::default();
    let discovered = Discovered {
        scan_id: ScanId { id: 1 },
        medium: NearbyMedium::Ble,
        connectable: Connectable::BleConnectable,
        ..Default::default()
    };
    let _discovery_event = controller.on_decoded(&discovered, info.clone());
    assert_eq!(controller.decoded_device_ids.len(), 1);
    controller.on_lost(ScanId { id: 1 });
    assert_eq!(controller.decoded_device_ids.len(), 0);
}
