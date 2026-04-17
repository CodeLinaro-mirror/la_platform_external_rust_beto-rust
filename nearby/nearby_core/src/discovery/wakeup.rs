// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

//! This module defines the core trait for Wake-up advertisements.

use crate::api::{ServiceId, VisibilityScope};
use async_trait::async_trait;
use std::collections::HashMap;

/// Manages Wake-up advertisements for the new API (V2).
///
/// This is a high-level trait. Its implementation is responsible for determining
/// the correct Wake-up broadcast type (Self, Identity, or Service) based on the
/// visibility scope mapped to each `ServiceId`, and for constructing the necessary
/// data elements (like Wi-Fi Aware support or Saved Device Filters).
#[allow(dead_code)]
#[cfg_attr(test, mockall::automock)]
#[async_trait]
pub(crate) trait WakeupAdv: Send + Sync {
    /// Configures the Wake-up advertisements to match the provided state.
    ///
    /// The implementation will manage the lifecycle of the advertisements (Self, Identity,
    /// or Service types) to match the services and scopes in the map.
    /// Providing an empty map will stop all Wake-up advertisements.
    async fn set_wakeup_adv(&self, requests: HashMap<ServiceId, VisibilityScope>);
}
