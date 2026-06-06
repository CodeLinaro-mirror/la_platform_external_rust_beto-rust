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
//
//

//! This module defines the TelemetryClient trait.

use anyhow::Error;
use async_trait::async_trait;
use core_analytics_proto::PresenceClientLog;
use std::result::Result;

/// A trait for handling telemetry, e.g. via clearcut or GMSCore logger.
#[async_trait]
pub trait TelemetryClient {
    // TODO: update the proto type to the wrapper proto.
    async fn log(&mut self, log: PresenceClientLog) -> Result<(), Error>;
}
