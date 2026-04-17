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

use crate::analytics::event_builder::AnalyticsEventBuilder;
use core_analytics_proto::{
    AnalyticsVisibilityScope, CredentialUpdateEvent, PresenceClientLog, PresenceEvent,
    PresenceEventType,
};
use protobuf::Serialize;

#[tokio::test]
async fn test_new_credential_update_event() -> Result<(), Box<dyn std::error::Error>> {
    let visibility_scope = AnalyticsVisibilityScope::VisibilityScopeSelfGroup;
    let expect = AnalyticsEventBuilder::CredentialUpdateEventBuilder { visibility_scope };

    let result = AnalyticsEventBuilder::new_credential_update_event(visibility_scope);

    assert_eq!(result, expect);
    Ok(())
}

#[tokio::test]
async fn test_credential_update_event_into_clearcut_event() -> Result<(), Box<dyn std::error::Error>>
{
    let visibility_scope = AnalyticsVisibilityScope::VisibilityScopeSelfGroup;
    let builder = AnalyticsEventBuilder::new_credential_update_event(visibility_scope);

    let result_log: PresenceClientLog = builder.into();

    let mut expect_log_proto = PresenceClientLog::new();
    expect_log_proto.set_event_type(PresenceEventType::CredentialUpdate);
    let mut event = PresenceEvent::new();
    let mut credential_update = CredentialUpdateEvent::new();
    credential_update.set_visibility_scope(visibility_scope);
    event.set_credential_update_event(credential_update);
    expect_log_proto.set_event(event);

    assert_eq!(
        result_log.serialize().unwrap_or_default(),
        expect_log_proto.serialize().unwrap_or_default()
    );
    Ok(())
}
