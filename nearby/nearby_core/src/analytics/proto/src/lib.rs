// Copyright 2026 Google LLC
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

//! This crate contains the proto definitions for analytics.

#![allow(
    clippy::all,
    clippy::pedantic,
    clippy::restriction,
    clippy::nursery,
    dead_code,
    deprecated,
    missing_docs,
    unreachable_pub,
    unused,
    variant_size_differences
)]
#[cfg(not(any(feature = "blaze", feature = "soong")))]
mod proto {
    include!(concat!(env!("OUT_DIR"), "/protobuf_generated/generated.rs"));
}

#[cfg(any(feature = "blaze", feature = "soong"))]
mod proto {
    pub use core_analytics_rust_proto::*;
}

pub use proto::*;

/// Trait for converting from unified protocol visibility scope to proto visibility scope.
pub trait VisibilityScopeConverter {
    fn to_proto_visibility_scope(self) -> VisibilityScope;
}

impl VisibilityScopeConverter for unified_protocol_common::VisibilityScope {
    fn to_proto_visibility_scope(self) -> VisibilityScope {
        match self {
            unified_protocol_common::VisibilityScope::Everyone => VisibilityScope::Everyone,
            unified_protocol_common::VisibilityScope::SelfScope => VisibilityScope::SelfScope,
            unified_protocol_common::VisibilityScope::Family => VisibilityScope::Family,
            unified_protocol_common::VisibilityScope::Organization => VisibilityScope::Organization,
            unified_protocol_common::VisibilityScope::Contacts => VisibilityScope::Contacts,
        }
    }
}
