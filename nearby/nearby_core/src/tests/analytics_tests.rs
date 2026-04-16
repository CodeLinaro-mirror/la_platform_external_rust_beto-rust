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

use crate::analytics::logger::AnalyticsLogger;
use crate::analytics::service::AnalyticsService;
use crate::analytics::tests::mock_telemetry_client::MockTelemetryClient;
use crate::analytics::AnalyticsEvent;
use crate::{DiscoveryProtocol, ServiceId};
use identity_common::definitions::VisibilityScope;
use serial_test::serial;
use std::time::Duration;

#[allow(clippy::unwrap_used)]
#[tokio::test(start_paused = true)]
#[serial]
async fn test_analytics_logging() {
    // 1. Create the channel
    // Note: As ANALYTICS_LOGGER is a global singleton, a separate channel is used
    // within this test to isolate side effects and prevent flakiness caused by
    // concurrent access or interference from other tests.
    let logger = AnalyticsLogger::new();

    // 2. Create an `AnalyticsService` with the mock telemetry client. And subscribe to the logging channel.
    let mock_telemetry_client = MockTelemetryClient::new();
    let call_count = mock_telemetry_client.call_count.clone();
    let _service = AnalyticsService::new(logger.subscribe(), Box::new(mock_telemetry_client));

    // 3. Test that we can log an event asynchronously.
    let event1 = AnalyticsEvent::DiscoveryStarted {
        protocol: DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
        visibility_scope: VisibilityScope::Public,
    };
    logger.log(event1.clone());

    // 4. Test that getting more than one loggers won't cause touble.
    let event2 = AnalyticsEvent::DiscoveryStopped {
        protocol: DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
    };
    logger.log(event2.clone());

    // 5. Sleep for a periodic flush to be triggered.
    tokio::time::sleep(Duration::from_millis(600)).await;

    // 6. The mock server should receive events in one request.
    assert_eq!(*call_count.lock().unwrap(), 1);
}
