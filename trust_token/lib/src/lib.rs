// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! A library for working with Talismans.

#![no_std]

#[cfg(feature = "std")]
extern crate std;

extern crate alloc;

mod builder;
mod certified_claims;
mod common;
mod key;
mod key_identifier;
mod trust_anchor;
mod trust_token;

pub use builder::*;
pub use certified_claims::*;
pub use key::*;
pub use key_identifier::*;
pub use trust_anchor::*;
pub use trust_token::*;
