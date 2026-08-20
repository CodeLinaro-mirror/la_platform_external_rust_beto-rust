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
#[cfg(all(target_vendor = "apple", not(feature = "jni")))]
pub(crate) mod macos;

#[cfg(target_os = "windows")]
pub(crate) mod windows;

/// Android JNI implementations for BetterTogether and related testing targets.
#[cfg(feature = "jni")]
pub mod android_jni;

/// Standard native Android implementation interface bindings.
#[cfg(all(target_os = "android", not(feature = "jni")))]
pub mod android;

/// Faked BLE implementation.
#[cfg(feature = "fake_ble")]
mod fake;

#[allow(dead_code, clippy::unwrap_used)]
#[cfg(test)]
mod tests;
