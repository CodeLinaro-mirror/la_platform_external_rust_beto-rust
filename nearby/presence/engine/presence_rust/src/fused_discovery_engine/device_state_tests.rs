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

use crate::fused_discovery_engine::device_state::{
    ConnectionInfo, DeviceRequestState, DiscoveredDeviceInfo,
};
use crate::fused_discovery_engine::discovery_engine_request::{
    DiscoveryCondition, DiscoveryEngineRequest, DistanceMeasurementAccuracy, Medium, NearbyMedium,
    PresenceAction, PresenceIdentity,
};
use rstest::*;
use DeviceRequestState::NotRequested;
use DeviceRequestState::RequestedNoUwb;
use DeviceRequestState::RequestedUwb;
use DistanceMeasurementAccuracy::BestAvailable;
use DistanceMeasurementAccuracy::CoarseAccuracy;

#[rstest]
//#[case(measurement_accuracy, support_uwb, device_connectable, has_medium, expected_request_state)]
#[case(None, true, true, true, NotRequested)]
#[case(Some(BestAvailable), false, true, true, RequestedNoUwb)]
#[case(Some(BestAvailable), true, false, true, RequestedNoUwb)]
#[case(Some(BestAvailable), true, true, false, RequestedNoUwb)]
#[case(Some(CoarseAccuracy), true, true, true, RequestedNoUwb)]
#[case(Some(BestAvailable), true, true, true, RequestedUwb)]
fn device_request_state_new_uwb(
    #[case] measurement_accuracy: Option<DistanceMeasurementAccuracy>,
    #[case] support_uwb: bool,
    #[case] device_connectable: bool,
    #[case] has_medium: bool,
    #[case] expected_device_request_state: DeviceRequestState,
) {
    let action = PresenceAction::Action(15);

    let mut engine_request = DiscoveryEngineRequest::default();
    let _ = engine_request.add_medium(Medium::WiFiLan);
    if let Some(measurement_accuracy) = measurement_accuracy {
        engine_request.add_condition(
            action,
            PresenceIdentity::default(),
            DiscoveryCondition { measurement_accuracy, ..Default::default() },
        );
    }

    let mut discovered_device_info = DiscoveredDeviceInfo::default();
    discovered_device_info.add_action(action);
    if has_medium {
        discovered_device_info.presence_medium = NearbyMedium::Lan;
    }
    if device_connectable {
        discovered_device_info.connection_info = Some(ConnectionInfo::default());
    }
    let device_request_state =
        DeviceRequestState::new(&engine_request, &discovered_device_info, support_uwb);
    assert_eq!(device_request_state, expected_device_request_state);
}
