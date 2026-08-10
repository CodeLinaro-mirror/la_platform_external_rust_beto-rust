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

use crate::api::{ServiceId, VisibilityScope};
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use tokio::sync::watch;

/// The state of the wake up scan, which aggregates the visibility scope for each service ID.
#[derive(Debug, Clone, Eq, PartialEq, Default)]
#[allow(dead_code)]
pub(crate) struct WakeupScanState {
    /// Maps service IDs to the set of active visibility scopes detected for that service.
    pub(crate) service_id_visibility_mapping: HashMap<ServiceId, HashSet<VisibilityScope>>,
}

impl WakeupScanState {
    /// Returns true if no wakeup signals are currently detected.
    #[allow(dead_code)]
    pub(crate) fn is_none(&self) -> bool {
        self.service_id_visibility_mapping.is_empty()
    }
}

/// A trait for scanning for wake up signals from other devices.
#[cfg_attr(test, mockall::automock)]
#[async_trait]
#[allow(dead_code)]
pub(crate) trait WakeupScan: Send + Sync {
    /// Returns a receiver for the current state of detected wakeup signals.
    fn wakeup_scan_state(&self) -> watch::Receiver<WakeupScanState>;

    /// Enables scanning for wakeup signals.
    async fn enable_wakeup_scan(&self);

    /// Disables scanning for wakeup signals.
    async fn disable_wakeup_scan(&self);
}
