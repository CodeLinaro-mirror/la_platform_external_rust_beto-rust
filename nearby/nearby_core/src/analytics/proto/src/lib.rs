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

//! This crate contains the proto definitions for analytics.

// Add proto generated code.
// The generated code are stored in a separated crate, because the genearted
// code cannot pass the lint specified in the nearby/nearby_core/Cargo.toml
// file.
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

use std::convert::From;
use unified_protocol_common::{FormFactor as DeviceTypeEnum, VisibilityScope};

// Defines local traits to avoid the Orphan Rule when converting external types.
pub trait VisibilityScopeConverter {
    fn to_analytics_visibility_scope(self) -> AnalyticsVisibilityScope;
}

impl VisibilityScopeConverter for VisibilityScope {
    fn to_analytics_visibility_scope(self) -> AnalyticsVisibilityScope {
        match self {
            VisibilityScope::Everyone => AnalyticsVisibilityScope::VisibilityScopeEveryone,
            VisibilityScope::SelfScope => AnalyticsVisibilityScope::VisibilityScopeSelfGroup,
            VisibilityScope::Family => AnalyticsVisibilityScope::VisibilityScopeFamilyGroup,
            VisibilityScope::Organization => {
                AnalyticsVisibilityScope::VisibilityScopeOrganizationGroup
            }
            VisibilityScope::Contacts => AnalyticsVisibilityScope::VisibilityScopeContactsGroup,
        }
    }
}

// Defines local traits to avoid the Orphan Rule when converting external types.
pub trait DeviceTypeConverter {
    fn to_device_type(self) -> DeviceType;
}

impl DeviceTypeConverter for DeviceTypeEnum {
    fn to_device_type(self) -> DeviceType {
        match self {
            DeviceTypeEnum::Phone => DeviceType::Phone,
            DeviceTypeEnum::Tablet => DeviceType::Tablet,
            DeviceTypeEnum::Laptop => DeviceType::Laptop,
            DeviceTypeEnum::Tv => DeviceType::Tv,
            DeviceTypeEnum::Watch => DeviceType::Watch,
            DeviceTypeEnum::Automotive => DeviceType::Automotive,
            _ => DeviceType::UnknownDeviceType,
        }
    }
}
