// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![cfg_attr(feature = "v0_3", allow(unused, missing_docs))]
#![cfg(not(feature = "v0_3"))]
#![allow(unused_results, clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;
mod discovery;
mod identity;
mod session;
