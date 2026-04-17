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

use crate::discovery::DeviceUniqueId;
use crate::medium::Rssi;
use crate::ranging::{RangingHandle, RangingManager};
use crate::RangingAccuracyRequirement;
use tokio::sync::mpsc::Receiver;

pub(crate) struct RangingManagerImpl {}

impl RangingManager for RangingManagerImpl {
    fn new_handle(
        &self,
        _device_unique_id: DeviceUniqueId,
        _ranging_accuracy_requirement: RangingAccuracyRequirement,
        _coarse_ranging_source: Option<Receiver<Rssi>>,
    ) -> Box<dyn RangingHandle> {
        todo!()
    }
}

impl RangingManagerImpl {
    pub(crate) fn new() -> Self {
        Self {}
    }
}
