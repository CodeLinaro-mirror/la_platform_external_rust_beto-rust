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

use super::*;
use crate::discovery_engine::MockDiscoveryEngineCallback;
use crate::fused_discovery_engine::discovery_engine_request::PresenceAction;
use crate::fused_discovery_engine::discovery_engine_request::Priority::{LowLatency, Passive};
use crate::fused_discovery_engine::discovery_engine_request::{
    DiscoveryCondition, DistanceMeasurementAccuracy, PresenceIdentity,
};
use crate::fused_discovery_engine::endpoint_id::EndpointId;
use crate::scan_controller::{MockScanController, ScanOptions};
use crypto_provider_default::CryptoProviderImpl;
use mockall::predicate::{always, eq};
use rstest::*;
use std::net::IpAddr;

struct FakeNetworkAvailability;

impl NetworkAvailability for FakeNetworkAvailability {
    fn is_network_available(&self) -> bool {
        true
    }

    fn contains_ip_address(&self, _ip_addr: IpAddr) -> bool {
        true
    }
}

struct FakePresenceFeature;

impl PresenceFeature for FakePresenceFeature {}

struct TestEnv {
    engine: FusedDiscoveryEngine<FakePresenceFeature, FakeNetworkAvailability>,
    engine_request: DiscoveryEngineRequest,
    discovered_device_info: DiscoveredDeviceInfo,
    action_1: PresenceAction,
    device_id: DeviceId,
    dedup_id: DedupId,
}

impl TestEnv {
    fn new(controller: MockScanController) -> TestEnv {
        let action_1 = PresenceAction::Action(15);
        let action_2 = PresenceAction::Action(14);

        let best_available_condition = DiscoveryCondition {
            measurement_accuracy: DistanceMeasurementAccuracy::BestAvailable,
            ..Default::default()
        };
        let coarse_condition = DiscoveryCondition {
            measurement_accuracy: DistanceMeasurementAccuracy::CoarseAccuracy,
            ..Default::default()
        };
        let mut engine_request = DiscoveryEngineRequest::default();
        let _ = engine_request.add_medium(Medium::Ble);
        let _ = engine_request.add_medium(Medium::WiFiLan);
        engine_request.add_condition(
            action_1,
            PresenceIdentity::default(),
            best_available_condition,
        );
        engine_request.add_condition(action_2, PresenceIdentity::default(), coarse_condition);
        engine_request.set_priority(Priority::LowLatency);

        let discovered_device_info = DiscoveredDeviceInfo {
            endpoint_id: EndpointId::try_from((
                vec![0x01],
                "device",
                std::marker::PhantomData::<CryptoProviderImpl>,
            ))
            .unwrap(),
            presence_medium: NearbyMedium::Ble,
            actions: Vec::from([action_1]),
            ..Default::default()
        };

        let mut engine_callback = MockDiscoveryEngineCallback::default();
        let _ = engine_callback.expect_on_update().with(always()).return_const(());
        let mut engine = FusedDiscoveryEngine::new(
            Box::new(engine_callback),
            FakePresenceFeature {},
            FakeNetworkAvailability {},
        );
        engine.add_scan_controller(Box::new(controller));

        let mut test_env = TestEnv {
            engine,
            engine_request,
            discovered_device_info,
            action_1,
            device_id: 1,
            dedup_id: 2,
        };
        test_env.setup_settings(BleState::On, true, true);
        test_env
    }
    fn setup_settings(&mut self, ble_state: BleState, screen_on: bool, _wifi_on: bool) {
        self.engine.on_ble_states_changed(ble_state);
        self.engine.on_screen_on_off(screen_on);
        // TODO: set network availability if necessary.
    }
}

#[rstest]
fn on_request_changed_to_empty() {
    let mut controller = MockScanController::default();
    // Triggered by BLE state changes from setup_settings().
    let _ = controller.expect_update_scan().with(always()).times(2).return_const(());
    // Verify the first on_request_change().
    let expected_scan_options =
        ScanOptions::new(Priority::LowLatency, [NearbyMedium::Ble, NearbyMedium::Lan].to_vec());
    let _ = controller.expect_update_scan().with(eq(expected_scan_options)).return_const(());
    // Verify the second on_request_change() with an empty request.
    let empty_options = ScanOptions::new(Passive, Vec::new());
    let _ = controller.expect_update_scan().with(eq(empty_options)).return_const(());

    let test_env = TestEnv::new(controller);
    let mut engine = test_env.engine;

    engine.on_request_changed(test_env.engine_request);
    engine.on_request_changed(DiscoveryEngineRequest::default());
}

#[rstest]
fn on_request_changed_different_request_states() {
    let mut controller = MockScanController::default();
    // Triggered by BLE state changes from setup_settings() and the first on_request_change().
    let _ = controller.expect_update_scan().with(always()).times(3).return_const(());
    // Verify the last on_request_change().
    let expected_scan_options =
        ScanOptions::new(Priority::LowLatency, [NearbyMedium::Ble, NearbyMedium::Lan].to_vec());
    let _ = controller.expect_update_scan().with(eq(expected_scan_options)).return_const(());

    let test_env = TestEnv::new(controller);
    let mut engine = test_env.engine;

    // Device matched by an empty request has the `DeviceRequestState::NotRequested` state.
    engine.on_request_changed(DiscoveryEngineRequest::default());
    engine.on_discovered(test_env.device_id, test_env.discovered_device_info, test_env.dedup_id);
    let first_request_state =
        engine.device_states.get(&test_env.device_id).unwrap().device_request_state;

    // Device matched by the updated request changed to `DeviceRequestState::RequestedNoUwb` state.
    engine.on_request_changed(test_env.engine_request);
    let second_request_state =
        engine.device_states.get(&test_env.device_id).unwrap().device_request_state;
    assert_ne!(first_request_state, second_request_state);
}

#[rstest]
fn on_request_changed_same_request_states() {
    let mut controller = MockScanController::default();
    // Triggered by BLE state changes from setup_settings(), and the first on_request_change().
    let _ = controller.expect_update_scan().with(always()).times(3).return_const(());
    // Verify the last on_request_change().
    let expected_scan_options = ScanOptions::new(Priority::Balanced, [NearbyMedium::Ble].to_vec());
    let _ = controller.expect_update_scan().with(eq(expected_scan_options)).return_const(());

    let test_env = TestEnv::new(controller);
    let mut engine = test_env.engine;

    engine.on_request_changed(test_env.engine_request.clone());
    engine.on_discovered(test_env.device_id, test_env.discovered_device_info, test_env.dedup_id);
    let first_request_state =
        engine.device_states.get(&test_env.device_id).unwrap().device_request_state;

    // update the request with a different priority and mediums.
    let mut other_engine_request = test_env.engine_request.clone();
    other_engine_request.priority = Priority::Balanced;
    other_engine_request.discovery_mediums.clear();
    let _ = other_engine_request.add_medium(Medium::Ble);
    engine.on_request_changed(other_engine_request);
    let second_request_state =
        engine.device_states.get(&test_env.device_id).unwrap().device_request_state;

    assert_eq!(first_request_state, second_request_state);
}

// Test on_requested_change() for different bluetooth and screen setting combinations.
// #[case(ble_state, screen_on, expected_priority, expected_mediums)]
#[rstest]
#[case(BleState::Off, false, Priority::Passive, [NearbyMedium::Lan].to_vec())]
#[case(BleState::On, false, Priority::Passive, [NearbyMedium::Ble, NearbyMedium::Lan].to_vec())]
#[case(BleState::Off, true, Priority::LowLatency, [NearbyMedium::Lan].to_vec())]
#[case(BleState::On, true, Priority::LowLatency, [NearbyMedium::Ble, NearbyMedium::Lan].to_vec())]
fn on_request_changed_screen_bluetooth(
    #[case] ble_state: BleState,
    #[case] screen_on: bool,
    #[case] expected_priority: Priority,
    #[case] expected_mediums: Vec<NearbyMedium>,
) {
    let mut controller = MockScanController::default();
    // Triggered by BLE state changes from setup_settings(), each will call update_scan() twice.
    let _ = controller.expect_update_scan().with(always()).times(4).return_const(());
    // Verify the last on_request_change().
    let expected_scan_options = ScanOptions::new(expected_priority, expected_mediums.to_vec());
    let _ = controller.expect_update_scan().with(eq(expected_scan_options)).return_const(());

    let mut test_env = TestEnv::new(controller);

    test_env.setup_settings(ble_state, screen_on, true);
    test_env.engine.on_request_changed(test_env.engine_request);
    // TODO: verify update_sensor().
}

#[rstest]
fn same_request() {
    let mut controller = MockScanController::default();
    // Should be called only 3 times: two by setup_settings(), one by on_set_request().
    // The last on_set_request() will not call update_scan().
    let _ = controller.expect_update_scan().with(always()).times(3).return_const(());

    let mut test_env = TestEnv::new(controller);

    test_env.engine.on_set_request(test_env.engine_request.clone());
    test_env.engine.on_set_request(test_env.engine_request.clone());
}

#[rstest]
fn empty_request() {
    let mut controller = MockScanController::default();
    let _ = controller.expect_update_scan().with(always()).times(2).return_const(());
    // Empty request is ignored.
    let _ = controller.expect_update_scan().with(always()).times(0).return_const(());

    let mut test_env = TestEnv::new(controller);

    test_env.engine.on_set_request(DiscoveryEngineRequest::default());
}

// Test set_request() for different mediums.
// #[case(medium, expected_mediums)]
#[rstest]
#[case(Medium::Ble, [NearbyMedium::Ble].to_vec())]
#[case(Medium::WiFiLan, [NearbyMedium::Lan].to_vec())]
fn set_request_by_medium(#[case] medium: Medium, #[case] expected_mediums: Vec<NearbyMedium>) {
    let mut controller = MockScanController::default();
    // Triggered by BLE state changes from setup_settings(), each will call update_scan() twice.
    let _ = controller.expect_update_scan().with(always()).times(2).return_const(());
    // Verify the last on_request_change().
    let expected_scan_options = ScanOptions::new(LowLatency, expected_mediums.to_vec());
    let _ = controller.expect_update_scan().with(eq(expected_scan_options)).return_const(());

    let mut test_env = TestEnv::new(controller);

    let mut engine_request = DiscoveryEngineRequest::default();
    engine_request.set_priority(Priority::LowLatency);
    assert!(engine_request.add_medium(medium));
    test_env.engine.on_request_changed(engine_request);
}
