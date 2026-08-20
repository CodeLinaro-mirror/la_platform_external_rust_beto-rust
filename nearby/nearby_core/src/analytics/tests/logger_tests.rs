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

use crate::analytics::ServiceId;
use crate::analytics::{logger::AnalyticsLogger, AnalyticsEvent};
use tokio::time::{timeout, Duration};
use unified_protocol_common::VisibilityScope;

#[tokio::test(start_paused = true)]
async fn test_log_and_subscribe() -> Result<(), Box<dyn std::error::Error>> {
    let logger = AnalyticsLogger::new();
    let mut rx = logger.subscribe();

    let real_start_time = chrono::Utc::now();
    let expected_service_id = ServiceId::from(1);
    let event = AnalyticsEvent::DiscoveryStarted {
        service_id: expected_service_id,
        visibility_scope: VisibilityScope::Everyone,
    };
    logger.log(event.clone());

    let received_record = timeout(Duration::from_millis(100), rx.recv()).await?;

    assert!(received_record.is_ok(), "Expected event to be Ok, but got Err: {received_record:?}");
    let received_inner_record = received_record?;
    assert!(
        received_inner_record.time >= real_start_time,
        "Time from log() should be >= caller start time"
    );
    let result_of_test = match received_inner_record.event {
        AnalyticsEvent::DiscoveryStarted { service_id, visibility_scope } => {
            assert_eq!(service_id, expected_service_id, "ServiceId mismatch");
            assert_eq!(visibility_scope, VisibilityScope::Everyone, "Visibility scope mismatch");
            Ok(())
        }
        _ => Err(anyhow::anyhow!("Expected DiscoveryStarted event, but got a different variant: {received_inner_record:?}")),
    };
    result_of_test.map_err(|e| e.into())
}

#[tokio::test(start_paused = true)]
async fn test_multiple_subscribers() -> Result<(), Box<dyn std::error::Error>> {
    let logger = AnalyticsLogger::new();
    let mut rx1 = logger.subscribe();
    let mut rx2 = logger.subscribe();

    let event = AnalyticsEvent::DiscoveryStarted {
        service_id: ServiceId::from(1),
        visibility_scope: VisibilityScope::Everyone,
    };
    logger.log(event.clone());

    let received_record1 = timeout(Duration::from_millis(100), rx1.recv()).await?;
    assert!(received_record1.is_ok(), "Expected event to be Ok, but got Err: {received_record1:?}");

    let received_record2 = timeout(Duration::from_millis(100), rx2.recv()).await?;
    assert!(received_record2.is_ok(), "Expected event to be Ok, but got Err: {received_record2:?}");
    Ok(())
}
