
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
//! Common Data structs defined in unified protocol.
pub use up_adv::shared_data::FormFactor;
use uuid::Uuid;
/// Represents the human-readable name of a device.
///
/// This type handles cases where the device name might be truncated due to
/// limited space in broadcast advertisements.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceName {
    /// The name that could be truncated.
    raw: String,
    /// If the name is truncated (due to limited broadcast space).
    is_truncated: bool,
}
impl DeviceName {
    /// Creates a new `DeviceName`.
    pub fn new(raw: String, is_name_truncated: bool) -> DeviceName {
        DeviceName { raw, is_truncated: is_name_truncated }
    }
    /// Returns the raw device name string.
    pub fn raw_device_name(&self) -> &str {
        &self.raw
    }
    /// Returns `true` if the device name was truncated in the discovery advertisement.
    pub fn is_truncated(&self) -> bool {
        self.is_truncated
    }
}
/// Unique identifier for a service.
///
/// Service IDs are used to filter discovery and registration results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ServiceId(u128);
impl ServiceId {
    /// Creates a new registered `ServiceId` from a short numeric identifier.
    ///
    /// Short numeric identifiers are reserved for officially recognized services:
    /// - **0 to 63**: Reserved for core protocols and defined by the specification.
    /// - **64 to 16,383**: Assigned to services that MUST be present in the official service ID registry.
    ///
    /// For custom or unregistered services, a UUID-based `ServiceId` should be used instead.
    /// These can be created from a `Uuid` using the `From` trait.
    pub fn new(id: u16) -> Self {
        Self(id.into())
    }
    /// Creates a new `ServiceId` from a 128-bit integer.
    pub fn from_u128(id: u128) -> Self {
        Self(id)
    }
    /// Returns the ServiceId as a 128-bit integer.
    pub fn as_u128(&self) -> u128 {
        self.0
    }
}
impl From<Uuid> for ServiceId {
    fn from(value: Uuid) -> Self {
        Self(value.as_u128())
    }
}
/// Defines the visibility scope of a service or device.
///
/// This determines who can discover the device when it is broadcasting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub enum VisibilityScope {
    /// Visible only to other devices owned by the same user.
    Private,
    /// Visible to devices owned by family members.
    Family,
    /// Visible within a managed organizational environment.
    Managed,
    /// Visible to devices owned by contacts.
    Contacts,
    /// Visible to all nearby devices.
    Everyone,
}

