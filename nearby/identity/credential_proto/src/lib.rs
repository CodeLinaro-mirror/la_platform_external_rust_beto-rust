// Copyright 2023 Google LLC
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

#[allow(
    missing_docs,
    unused_results,
    unsafe_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::useless_conversion,
    clippy::manual_range_patterns,
    clippy::uninlined_format_args,
    clippy::derivable_impls,
    clippy::unnecessary_cast,
    clippy::clone_on_copy,
    clippy::unnecessary_fallible_conversions,
    clippy::needless_borrow
)]
#[cfg(all(not(feature = "blaze"), not(feature = "soong")))]
pub mod proto {
    include!(concat!(env!("OUT_DIR"), "/protobuf_generated/generated.rs"));
}

#[cfg(any(feature = "blaze", feature = "soong"))]
pub mod proto {
    pub use credential_rust_proto::*;
}

use unified_protocol_common::{FormFactor, VisibilityScope};

pub fn visibility_scope_to_proto(visibility: VisibilityScope) -> proto::VisibilityScope {
    match visibility {
        VisibilityScope::SelfScope => proto::VisibilityScope::SelfGroup,
        VisibilityScope::Family => proto::VisibilityScope::FamilyGroup,
        VisibilityScope::Organization => proto::VisibilityScope::OrganizationGroup,
        VisibilityScope::Contacts => proto::VisibilityScope::ContactsGroup,
        VisibilityScope::Everyone => proto::VisibilityScope::Everyone,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError;

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Failed to parse value")
    }
}

impl std::error::Error for ParseError {}

/// Converts a proto `VisibilityScope` to a `VisibilityScope`.
pub fn proto_to_visibility_scope(
    scope: proto::VisibilityScope,
) -> Result<VisibilityScope, ParseError> {
    match scope {
        proto::VisibilityScope::SelfGroup => Ok(VisibilityScope::SelfScope),
        proto::VisibilityScope::FamilyGroup => Ok(VisibilityScope::Family),
        proto::VisibilityScope::OrganizationGroup => Ok(VisibilityScope::Organization),
        proto::VisibilityScope::ContactsGroup => Ok(VisibilityScope::Contacts),
        proto::VisibilityScope::Everyone => Ok(VisibilityScope::Everyone),
        _ => Err(ParseError),
    }
}

/// Converts a proto `DeviceType` to a local `DeviceType`.
pub fn proto_to_device_type(value: proto::DeviceType) -> FormFactor {
    match value {
        proto::DeviceType::Unknown => FormFactor::Unknown,
        proto::DeviceType::Phone => FormFactor::Phone,
        proto::DeviceType::Tablet => FormFactor::Tablet,
        proto::DeviceType::Laptop => FormFactor::Laptop,
        proto::DeviceType::Tv => FormFactor::Tv,
        proto::DeviceType::Watch => FormFactor::Watch,
        proto::DeviceType::Automotive => FormFactor::Automotive,
        proto::DeviceType::Chromeos => FormFactor::Laptop,
        _ => FormFactor::Unknown,
    }
}

/// Converts a local `DeviceType` to a proto `DeviceType`.
pub fn device_type_to_proto(value: FormFactor) -> proto::DeviceType {
    match value {
        FormFactor::Unknown => proto::DeviceType::Unknown,
        FormFactor::Phone => proto::DeviceType::Phone,
        FormFactor::Tablet => proto::DeviceType::Tablet,
        FormFactor::Laptop => proto::DeviceType::Laptop,
        FormFactor::Desktop => proto::DeviceType::Laptop,
        FormFactor::Tv => proto::DeviceType::Tv,
        FormFactor::Watch => proto::DeviceType::Watch,
        FormFactor::Automotive => proto::DeviceType::Automotive,
        FormFactor::Xr => proto::DeviceType::Unknown, // Or map to something else
    }
}
