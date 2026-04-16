#![cfg(test)]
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

use crate::analytics::telemetry_client::TelemetryClient;
use anyhow::Error;
use async_trait::async_trait;
use core_analytics_proto::PresenceClientLog;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct MockTelemetryClient {
    pub logs: Arc<Mutex<Vec<PresenceClientLog>>>,
    pub call_count: Arc<Mutex<usize>>,
}

impl MockTelemetryClient {
    pub fn new() -> Self {
        Self { logs: Arc::new(Mutex::new(Vec::new())), call_count: Arc::new(Mutex::new(0)) }
    }
}

#[async_trait]
impl TelemetryClient for MockTelemetryClient {
    async fn log(&mut self, log: PresenceClientLog) -> Result<(), Error> {
        let mut logs = self.logs.lock().unwrap();
        let mut call_count = self.call_count.lock().unwrap();
        logs.push(log);
        *call_count += 1;
        Ok(())
    }
}
