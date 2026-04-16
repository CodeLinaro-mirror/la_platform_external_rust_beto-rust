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

//! This module defines the analytics event builder.

use core_analytics_proto::{
    AnalyticsVisibilityScope, CredentialUpdateEvent, PresenceClientLog, PresenceEvent,
    PresenceEventType,
};

// Define all possible event builder.
// TODO: add more logic.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum AnalyticsEventBuilder {
    CredentialUpdateEventBuilder { visibility_scope: AnalyticsVisibilityScope },
}

impl AnalyticsEventBuilder {
    pub(super) fn new_credential_update_event(visibility_scope: AnalyticsVisibilityScope) -> Self {
        AnalyticsEventBuilder::CredentialUpdateEventBuilder { visibility_scope }
    }
}

impl From<AnalyticsEventBuilder> for PresenceClientLog {
    fn from(builder: AnalyticsEventBuilder) -> Self {
        let mut log_proto: PresenceClientLog = PresenceClientLog::new();
        match builder {
            AnalyticsEventBuilder::CredentialUpdateEventBuilder { visibility_scope } => {
                log_proto.set_event_type(PresenceEventType::CredentialUpdate);
                let mut event = PresenceEvent::new();
                let mut credential_update = CredentialUpdateEvent::new();
                credential_update.set_visibility_scope(visibility_scope);
                event.set_credential_update_event(credential_update);
                log_proto.set_event(event);
            } // TODO: add logic to convert other events
        }

        log_proto
    }
}
