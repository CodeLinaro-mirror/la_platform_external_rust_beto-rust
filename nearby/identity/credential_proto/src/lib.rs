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
    pub use credential_rust_proto::broadcast_credential::*;
    pub use credential_rust_proto::credential::*;
    pub use credential_rust_proto::credential_book::*;
    pub use credential_rust_proto::metadata::*;
}

use crate::proto::{VisibilityLevel, VisibilityScope as ProtoVisibilityScope};
use identity_common::definitions::{FormFactor, VisibilityScope};

/// Converts a `VisibilityScope` to a proto `ProtoVisibilityScope`.
pub fn visibility_scope_to_proto(visibility: VisibilityScope) -> ProtoVisibilityScope {
    let mut scope = ProtoVisibilityScope::new();
    match visibility {
        VisibilityScope::Public => {
            scope.level = protobuf::EnumOrUnknown::new(VisibilityLevel::VISIBILITY_LEVEL_PUBLIC);
        }
        VisibilityScope::SelfScope { provider } => {
            scope.level = protobuf::EnumOrUnknown::new(VisibilityLevel::VISIBILITY_LEVEL_SELF_GROUP);
            if let Some(name) = provider {
                scope.provider_name = name;
            }
        }
        VisibilityScope::Family { provider } => {
            scope.level =
                protobuf::EnumOrUnknown::new(VisibilityLevel::VISIBILITY_LEVEL_FAMILY_GROUP);
            if let Some(name) = provider {
                scope.provider_name = name;
            }
        }
        VisibilityScope::Managed { provider } => {
            scope.level =
                protobuf::EnumOrUnknown::new(VisibilityLevel::VISIBILITY_LEVEL_MANAGED_GROUP);
            if let Some(name) = provider {
                scope.provider_name = name;
            }
        }
        VisibilityScope::Contact { provider } => {
            scope.level =
                protobuf::EnumOrUnknown::new(VisibilityLevel::VISIBILITY_LEVEL_CONTACTS_GROUP);
            if let Some(name) = provider {
                scope.provider_name = name;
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
    match scope.level.enum_value() {
        Ok(VisibilityLevel::VISIBILITY_LEVEL_PUBLIC) => Ok(VisibilityScope::Public),
        Ok(VisibilityLevel::VISIBILITY_LEVEL_SELF_GROUP) => Ok(VisibilityScope::SelfScope {
            provider: if scope.provider_name.is_empty() {
                None
            } else {
                Some(scope.provider_name.to_string())
            },
        }),
        Ok(VisibilityLevel::VISIBILITY_LEVEL_FAMILY_GROUP) => Ok(VisibilityScope::Family {
            provider: if scope.provider_name.is_empty() {
                None
            } else {
                Some(scope.provider_name.to_string())
            },
        }),
        Ok(VisibilityLevel::VISIBILITY_LEVEL_MANAGED_GROUP) => Ok(VisibilityScope::Managed {
            provider: if scope.provider_name.is_empty() {
                None
            } else {
                Some(scope.provider_name.to_string())
            },
        }),
        Ok(VisibilityLevel::VISIBILITY_LEVEL_CONTACTS_GROUP) => Ok(VisibilityScope::Contact {
            provider: if scope.provider_name.is_empty() {
                None
            } else {
                Some(scope.provider_name.to_string())
            },
        }),
        _ => Err(ParseError),
    }
}

/// Converts a proto `DeviceType` to a local `DeviceType`.
pub fn proto_to_device_type(value: proto::DeviceType) -> FormFactor {
    match value {
        proto::DeviceType::DEVICE_TYPE_UNKNOWN => FormFactor::Unknown,
        proto::DeviceType::DEVICE_TYPE_PHONE => FormFactor::Phone,
        proto::DeviceType::DEVICE_TYPE_TABLET => FormFactor::Tablet,
        proto::DeviceType::DEVICE_TYPE_LAPTOP => FormFactor::Laptop,
        proto::DeviceType::DEVICE_TYPE_TV => FormFactor::Tv,
        proto::DeviceType::DEVICE_TYPE_WATCH => FormFactor::Watch,
        proto::DeviceType::DEVICE_TYPE_AUTOMOTIVE => FormFactor::Automotive,
        proto::DeviceType::DEVICE_TYPE_CHROMEOS => FormFactor::Laptop,
        _ => FormFactor::Unknown,
    }
}

/// Converts a local `DeviceType` to a proto `DeviceType`.
pub fn device_type_to_proto(value: FormFactor) -> proto::DeviceType {
    match value {
        FormFactor::Unknown => proto::DeviceType::DEVICE_TYPE_UNKNOWN,
        FormFactor::Phone => proto::DeviceType::DEVICE_TYPE_PHONE,
        FormFactor::Tablet => proto::DeviceType::DEVICE_TYPE_TABLET,
        FormFactor::Laptop => proto::DeviceType::DEVICE_TYPE_LAPTOP,
        FormFactor::Desktop => proto::DeviceType::DEVICE_TYPE_LAPTOP,
        FormFactor::Tv => proto::DeviceType::DEVICE_TYPE_TV,
        FormFactor::Watch => proto::DeviceType::DEVICE_TYPE_WATCH,
        FormFactor::Automotive => proto::DeviceType::DEVICE_TYPE_AUTOMOTIVE,
        FormFactor::Xr => proto::DeviceType::DEVICE_TYPE_UNKNOWN, // Or map to something else
    }
}

