// Copyright 2023 Google LLC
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

//! See <https://github.com/bluez/bluez/blob/master/doc/advertisement-monitor-api.txt>

pub(crate) mod adb_proxy;

#[cfg(feature = "bumble")]
pub(crate) mod bumble;

#[cfg(target_os = "linux")]
pub(crate) mod linux;

#[cfg(target_os = "macos")]
pub(crate) mod macos;

// windows scanning uses `!Send` futures, which pyo3-asyncio's main macro can't handle
#[cfg(all(target_os = "windows", not(feature = "bumble")))]
pub(crate) mod windows;
