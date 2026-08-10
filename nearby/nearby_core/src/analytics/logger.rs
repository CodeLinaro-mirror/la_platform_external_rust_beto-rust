#![allow(dead_code)]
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

//! This module defines the analytics logger.

use crate::analytics::AnalyticsEvent;
use log::warn;
use tokio::sync::broadcast;

#[derive(Clone, Debug)]
pub(crate) struct AnalyticsLoggerRecord {
    pub event: AnalyticsEvent,
    /// The wall-clock UTC date-time when the event occurred.
    pub time: chrono::DateTime<chrono::Utc>,
}

/// The logger that modules can use to log analytics events. It creates a broadcast channel internally.
#[derive(Clone)]
pub(crate) struct AnalyticsLogger {
    sender: broadcast::Sender<AnalyticsLoggerRecord>,
}

impl AnalyticsLogger {
    /// Creates a new analytics logger.
    pub(crate) fn new() -> Self {
        let (sender, _receiver) = broadcast::channel(100); // Buffer of 100 messages.
        Self { sender }
    }

    /// Subscribes to the analytics event stream.
    ///
    /// Each call to this method will create a new receiver that will receive all
    /// events logged after the subscription.
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<AnalyticsLoggerRecord> {
        self.sender.subscribe()
    }

    /// Logs an analytics event.
    pub(crate) fn log(&self, event: AnalyticsEvent) {
        // A send can fail if there are no active receivers. This is not a critical
        // error for a fire-and-forget logger, so we just log a warning.
        if self.sender.send(AnalyticsLoggerRecord { event, time: chrono::Utc::now() }).is_err() {
            warn!("Analytics event not sent: no active receivers.");
        }
    }
}

impl Default for AnalyticsLogger {
    fn default() -> Self {
        Self::new()
    }
}
