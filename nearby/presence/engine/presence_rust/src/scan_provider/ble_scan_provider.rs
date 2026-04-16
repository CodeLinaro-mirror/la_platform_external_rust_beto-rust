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

use crate::fused_discovery_engine::discovery_engine_request::Priority;
use crate::scan_provider::ble_scan_processor::{BleScanProcessor, ControlEvent};
use crate::scan_provider::{ScanCallback, ScanProvider};
use ble::Ble;
use event_loop::EventLoop;

pub(crate) struct BleScanProvider {
    event_processor: EventLoop<BleScanProcessor>,
}
impl ScanProvider for BleScanProvider {
    fn update(&self, priority: Priority) {
        self.event_processor.post(ControlEvent::Update(priority));
    }
}

impl BleScanProvider {
    pub(crate) fn new(ble: Ble, scan_callback: impl ScanCallback) -> Self {
        Self { event_processor: EventLoop::new(BleScanProcessor::new(ble, scan_callback)) }
    }
}
