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
use unified_protocol_common::VisibilityScope;

#[tokio::test]
async fn test_new_credential_update_event() -> Result<(), Box<dyn std::error::Error>> {
    let visibility_scope = VisibilityScope::SelfScope;
    let expect = AnalyticsEventBuilder::CredentialUpdateEventBuilder { visibility_scope };

    let result = AnalyticsEventBuilder::new_credential_update_event(visibility_scope);

    assert_eq!(result, expect);
    Ok(())
}
