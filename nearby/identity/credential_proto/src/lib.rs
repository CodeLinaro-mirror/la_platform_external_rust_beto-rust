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

use crate::proto::{VisibilityLevel, VisibilityScope as ProtoVisibilityScope};
use identity_common::definitions::{FormFactor, VisibilityScope};

/// Converts a `VisibilityScope` to a proto `ProtoVisibilityScope`.
pub fn visibility_scope_to_proto(visibility: VisibilityScope) -> ProtoVisibilityScope {
    let mut scope = ProtoVisibilityScope::new();
    match visibility {
        VisibilityScope::Public => {
            scope.set_level(VisibilityLevel::Public);
        }
        VisibilityScope::SelfScope { provider } => {
            scope.set_level(VisibilityLevel::SelfGroup);
            if let Some(name) = provider {
                scope.set_provider_name(name);
            }
        }
        VisibilityScope::Family { provider } => {
            scope.set_level(VisibilityLevel::FamilyGroup);
            if let Some(name) = provider {
                scope.set_provider_name(name);
            }
        }
        VisibilityScope::Managed { provider } => {
            scope.set_level(VisibilityLevel::ManagedGroup);
            if let Some(name) = provider {
                scope.set_provider_name(name);
            }
        }
        VisibilityScope::Contact { provider } => {
            scope.set_level(VisibilityLevel::ContactsGroup);
            if let Some(name) = provider {
                scope.set_provider_name(name);
            }
        }
    }

    scope
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError;

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Failed to parse value")
    }
}

impl std::error::Error for ParseError {}

/// Converts a proto `ProtoVisibilityScope` to a `VisibilityScope`.
pub fn proto_to_visibility_scope(
    scope: ProtoVisibilityScope,
) -> Result<VisibilityScope, ParseError> {
    match scope.level() {
        VisibilityLevel::Public => Ok(VisibilityScope::Public),
        VisibilityLevel::SelfGroup => Ok(VisibilityScope::SelfScope {
            provider: if scope.provider_name().is_empty() {
                None
            } else {
                Some(scope.provider_name().to_string())
            },
        }),
        VisibilityLevel::FamilyGroup => Ok(VisibilityScope::Family {
            provider: if scope.provider_name().is_empty() {
                None
            } else {
                Some(scope.provider_name().to_string())
            },
        }),
        VisibilityLevel::ManagedGroup => Ok(VisibilityScope::Managed {
            provider: if scope.provider_name().is_empty() {
                None
            } else {
                Some(scope.provider_name().to_string())
            },
        }),
        VisibilityLevel::ContactsGroup => Ok(VisibilityScope::Contact {
            provider: if scope.provider_name().is_empty() {
                None
            } else {
                Some(scope.provider_name().to_string())
            },
        }),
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
