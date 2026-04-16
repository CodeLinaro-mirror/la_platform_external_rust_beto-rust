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

use crate::fused_discovery_engine::discovery_engine_request::{
    DiscoveryCondition, DiscoveryEngineRequest, DistanceMeasurementAccuracy, PresenceAction,
    PresenceIdentity, Priority,
};
use rstest::*;

struct TestEnv {
    presence_identity: PresenceIdentity,
    coarse_action: PresenceAction,
    coarse_condition: DiscoveryCondition,
    best_available_action: PresenceAction,
    best_available_condition: DiscoveryCondition,
}

impl TestEnv {
    fn new() -> Self {
        Self {
            presence_identity: Default::default(),
            coarse_action: PresenceAction::Action(1),
            // Default to coarse condition.
            coarse_condition: Default::default(),
            best_available_condition: DiscoveryCondition {
                measurement_accuracy: DistanceMeasurementAccuracy::BestAvailable,
                ..Default::default()
            },
            best_available_action: PresenceAction::Action(2),
        }
    }
}

#[fixture]
fn test_env() -> TestEnv {
    TestEnv::new()
}
#[test]
fn get_discovery_condition_none() {
    let mut engine_request = DiscoveryEngineRequest::default();
    engine_request.set_priority(Priority::LowLatency);
    let condition = engine_request
        .get_discovery_condition(&PresenceIdentity::Public("".to_string()), &Vec::new());
    assert!(condition.is_none());
}

#[rstest]
fn get_discovery_condition(test_env: TestEnv) {
    let mut engine_request = DiscoveryEngineRequest::default();
    engine_request.add_condition(
        test_env.coarse_action,
        test_env.presence_identity.clone(),
        test_env.coarse_condition.clone(),
    );
    let retrieved_condition = engine_request
        .get_discovery_condition(&test_env.presence_identity, &Vec::from([test_env.coarse_action]));
    assert_eq!(retrieved_condition.unwrap(), test_env.coarse_condition);
}

#[rstest]
fn get_discovery_condition_merged(test_env: TestEnv) {
    let mut engine_request = DiscoveryEngineRequest::default();
    engine_request.add_condition(
        test_env.coarse_action,
        test_env.presence_identity.clone(),
        test_env.coarse_condition.clone(),
    );
    engine_request.add_condition(
        test_env.best_available_action,
        test_env.presence_identity.clone(),
        test_env.best_available_condition.clone(),
    );

    let retrieved_condition = engine_request.get_discovery_condition(
        &test_env.presence_identity,
        &Vec::from([test_env.coarse_action, test_env.best_available_action]),
    );
    assert_eq!(retrieved_condition.unwrap(), test_env.best_available_condition);
}

#[rstest]
fn get_discovery_condition_match_all(test_env: TestEnv) {
    let mut engine_request = DiscoveryEngineRequest::default();
    engine_request.add_condition(
        test_env.coarse_action,
        test_env.presence_identity.clone(),
        test_env.coarse_condition.clone(),
    );
    engine_request.add_condition(
        PresenceAction::MatchAll,
        test_env.presence_identity.clone(),
        test_env.best_available_condition.clone(),
    );

    let retrieved_condition = engine_request
        .get_discovery_condition(&test_env.presence_identity, &Vec::from([test_env.coarse_action]));
    assert_eq!(retrieved_condition.unwrap(), test_env.best_available_condition);
}
