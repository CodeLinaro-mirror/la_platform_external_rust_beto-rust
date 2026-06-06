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

use crate::DeviceCapability;
use async_trait::async_trait;
use common::data_elements::ServiceId;
#[cfg(test)]
use mockall::automock;
use std::collections::HashSet;

pub(crate) type DiscoveryType = common::data_elements::DiscoveryType;

#[cfg_attr(test, automock)]
#[async_trait]
pub(crate) trait FastInitAdv: Send + Sync {
    async fn set_fast_init_adv(
        &self,
        service_ids: HashSet<ServiceId>,
        discovery_type: DiscoveryType,
        required_capabilities: HashSet<DeviceCapability>,
    );

    async fn disable_fast_init_adv(&self);
}
