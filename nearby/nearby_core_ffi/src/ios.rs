// Copyright 2025 Google LLC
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

use crate::RUNTIME;
use tokio::runtime::Builder;

/// Initializes Beto Core for iOS or MacOS
///
/// SAFETY: The name should be unique enough.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn beto_core_api_init() {
    #[allow(clippy::unwrap_used)]
    let runtime = Builder::new_multi_thread().enable_all().build().unwrap();
    _ = RUNTIME.set(runtime);
    nearby_core::init_telemetry_client(None);
}
