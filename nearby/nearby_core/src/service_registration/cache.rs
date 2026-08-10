// Copyright 2026 Google LLC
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

use std::collections::{HashMap, HashSet};
use std::sync::RwLock;
use unified_protocol_common::ServiceId;

// TODO: Consider making this configurable or throttle the cache size.
/// Maximum number of recent Service IDs persisted in the LRU cache.
pub const MAX_CACHED_RECENT_SERVICE_IDS: usize = 32;

/// Dynamic non-generic interface for accessing the Service ID LRU Cache.
#[cfg_attr(test, mockall::automock)]
pub trait ServiceIdCache: Send + Sync {
    /// Records that a service ID was used.
    fn record_use(&self, service_id: ServiceId);
    /// Sorts registered service IDs by recency.
    fn sort_by_recency(&self, registered_ids: &HashSet<ServiceId>) -> Vec<ServiceId>;
}

/// In-memory LRU cache tracking recently connected or registered `ServiceId`s.
pub struct RecentServiceIdsCache {
    service_ids: RwLock<Vec<ServiceId>>, // Index 0 is MRU
    max_size: usize,
}

impl Default for RecentServiceIdsCache {
    fn default() -> Self {
        Self::new(MAX_CACHED_RECENT_SERVICE_IDS)
    }
}

impl RecentServiceIdsCache {
    /// Creates a new in-memory LRU cache with the specified capacity limit.
    pub fn new(max_size: usize) -> Self {
        Self { service_ids: RwLock::new(Vec::new()), max_size }
    }
}

impl ServiceIdCache for RecentServiceIdsCache {
    fn record_use(&self, service_id: ServiceId) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut ids = self.service_ids.write().expect("Poisoned service_ids RwLock");
        if let Some(index) = ids.iter().position(|&id| id == service_id) {
            let _ = ids.remove(index);
        }
        ids.insert(0, service_id);
        if ids.len() > self.max_size {
            let _ = ids.pop();
        }
    }

    fn sort_by_recency(&self, registered_ids: &HashSet<ServiceId>) -> Vec<ServiceId> {
        let mut sorted_ids: Vec<ServiceId> = registered_ids.iter().copied().collect();
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let ids = self.service_ids.read().expect("Poisoned service_ids RwLock");
        let lookup: HashMap<ServiceId, usize> =
            ids.iter().enumerate().map(|(idx, &id)| (id, idx)).collect();

        sorted_ids.sort_by(|a, b| {
            let pos_a = lookup.get(a);
            let pos_b = lookup.get(b);
            match (pos_a, pos_b) {
                (Some(idx_a), Some(idx_b)) => idx_a.cmp(idx_b),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a.as_u128().cmp(&b.as_u128()),
            }
        });
        sorted_ids
    }
}
