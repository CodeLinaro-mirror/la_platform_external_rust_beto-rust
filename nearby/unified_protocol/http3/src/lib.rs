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

//! This crate provides a simple HTTP/3 client and server API.
//!
//! # Reserved URI
//!
//! The URI `/control` is reserved for internal control messages.
//! Users should not use this URI for their requests.

mod api;
pub use api::*;

#[cfg(feature = "use_quiche_impl")]
mod implementation;
#[cfg(feature = "use_quiche_impl")]
use implementation as backend;

#[cfg(not(feature = "use_quiche_impl"))]
mod stub;
#[cfg(not(feature = "use_quiche_impl"))]
use stub as backend;

/// V1 API
pub mod v1 {
    pub use crate::api::v1::*;
    pub use crate::backend::v1::*;
}

/// V2 API
pub mod v2 {
    pub use crate::api::v2::*;
    pub use crate::backend::v2::*;
}
