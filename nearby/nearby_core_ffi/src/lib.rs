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
// limitations under the License.
//
//

//! This crate provides a C-compatible FFI layer for the `nearby_core` library,
//! allowing it to be used from other languages. It uses `uniffi` to generate
//! the language bindings.

use std::sync::OnceLock;
use tokio::runtime::Runtime;

pub use crate::api::*;

#[cfg(target_os = "android")]
use nearby_nfc as _;

uniffi::setup_scaffolding!();

#[cfg(target_os = "android")]
pub mod android;
pub mod api;

/// Identity adapter module.
pub mod identity_adapter;
#[cfg(test)]
mod identity_tests;
pub mod identity_types;
#[cfg(target_vendor = "apple")]
mod ios;
pub mod types;

/// The global tokio runtime for the FFI layer.
static RUNTIME: OnceLock<Runtime> = OnceLock::new();

#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[cfg(test)]
mod tests;
