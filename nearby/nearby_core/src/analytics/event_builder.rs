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

//! This module defines the analytics event builder.

use unified_protocol_common::VisibilityScope;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum AnalyticsEventBuilder {
    CredentialUpdateEventBuilder { visibility_scope: VisibilityScope },
}

impl AnalyticsEventBuilder {
    pub(super) fn new_credential_update_event(visibility_scope: VisibilityScope) -> Self {
        AnalyticsEventBuilder::CredentialUpdateEventBuilder { visibility_scope }
    }
}
