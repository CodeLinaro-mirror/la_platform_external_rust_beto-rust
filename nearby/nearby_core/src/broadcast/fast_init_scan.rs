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

use crate::discovery::fast_init_adv::DiscoveryType;
use crate::{DeviceCapability, ProximityInfo, ServiceId};
use async_trait::async_trait;
#[cfg(test)]
use mockall::automock;
use std::collections::{HashMap, HashSet};
use tokio::sync::watch;

#[cfg_attr(test, automock)]
#[async_trait]
pub(crate) trait FastInitScan: Send + Sync {
    fn fast_init_scan_state(&self) -> watch::Receiver<FastInitScanState>;
    async fn enable_fast_init_scan(&self);
    async fn disable_fast_init_scan(&self);
}

#[derive(Debug, Clone, Eq, PartialEq, Default)]
pub(crate) enum FastInitScanState {
    /// No Fast Init detected.
    #[default]
    None,
    /// Fast Init detected.
    Detected {
        /// The highest discovery priority of aggregated fast init scan result.
        discovery_type: DiscoveryType,
        /// The services the discovery devices try to find. It associates with optional capabilities and proximity info.
        active_services: HashMap<ServiceId, (HashSet<DeviceCapability>, Option<ProximityInfo>)>,
    },
}
