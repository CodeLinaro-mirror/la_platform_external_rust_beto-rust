// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! This module defines the analytics flow manager.

use crate::analytics::{phase_builder::PhaseId, ConnectionDirection, ServiceId};
use log::{error, info};
use rand::Rng;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::hash::Hash;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum FlowKey {
    BroadcastRole { service_id: ServiceId },
    DiscoveryRole { service_id: ServiceId },
}

/// The manager store the flow ids for the flows.
pub(super) struct AnalyticsFlowManager {
    flow_ids: HashMap<FlowKey, i64>,
}

impl AnalyticsFlowManager {
    pub fn new() -> Self {
        Self { flow_ids: HashMap::new() }
    }

    /// Gets the flow id for the phase.
    pub fn get_flow_id(&mut self, phase_id: PhaseId) -> i64 {
        let flow_key = phase_id.clone().into();
        let is_new_flow = is_new_flow(&phase_id);
        match self.flow_ids.entry(flow_key) {
            Entry::Occupied(mut entry) => {
                if !is_new_flow {
                    return *entry.get();
                }
                let new_flow_id = generate_flow_id();
                let old_flow_id = entry.insert(new_flow_id);
                info!("New flow started for phase id {phase_id:?}, flow id is replaced from {old_flow_id} to {new_flow_id}");
                new_flow_id
            }
            Entry::Vacant(entry) => {
                if !is_new_flow {
                    error!("No existing flow for phase id {phase_id:?}");
                }
                let new_flow_id = generate_flow_id();
                info!("New flow started for phase id {phase_id:?} with new flow id: {new_flow_id}");
                let _ = entry.insert(new_flow_id);
                new_flow_id
            }
        }
    }
}

impl From<PhaseId> for FlowKey {
    fn from(phase_id: PhaseId) -> Self {
        match phase_id {
            PhaseId::Broadcast { service_id } => FlowKey::BroadcastRole { service_id },
            PhaseId::Discovery { service_id } => FlowKey::DiscoveryRole { service_id },
            PhaseId::Connection { service_id, direction, .. } => {
                if direction == ConnectionDirection::Outgoing {
                    FlowKey::DiscoveryRole { service_id }
                } else {
                    FlowKey::BroadcastRole { service_id }
                }
            }
            PhaseId::Transfer { .. } => {
                unreachable!("PhaseId::Transfer should not be converted to flow key.")
            }
        }
    }
}

fn generate_flow_id() -> i64 {
    let mut rng = rand::thread_rng();
    rng.gen_range(1..i64::MAX)
}

fn is_new_flow(phase_id: &PhaseId) -> bool {
    matches!(phase_id, PhaseId::Discovery { .. } | PhaseId::Broadcast { .. })
}
