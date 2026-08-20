//! This crate provides a cross-platform mDNS (Multicast DNS) library.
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

#[cfg(all(target_os = "android", not(feature = "jni")))]
uniffi::setup_scaffolding!();

use crate::api::{MdnsApi, MdnsLibError};

/// The core API for mDNS operations.
pub mod api;
/// Platform-specific implementations.
pub mod platform;

/// Virtual mDNS module for multi-device simulation.
#[cfg(feature = "test-utils")]
pub mod virtual_mdns;

/// A type alias for a boxed `MdnsApi` trait object.
pub type Mdns = Box<dyn MdnsApi>;

#[cfg(all(target_os = "android", not(feature = "jni")))]
pub use platform::android::ffi::MdnsFfi;

#[cfg(all(target_os = "android", not(feature = "jni")))]
pub use platform::android::setup_mdns;

/// Retrieves a platform-specific `MdnsApi` implementation.
#[allow(unused_variables)]
pub fn get() -> Result<Mdns, MdnsLibError> {
    cfg_if::cfg_if! {
        if #[cfg(feature = "jni")] {
            let mdns = platform::android_jni::JniMdns::get()?;
            Ok(Box::new(mdns))
        } else if #[cfg(target_os = "android")] {
            let mdns = platform::android::AndroidMdns::get()?;
            Ok(Box::new(mdns))
        } else {
            let mdns = platform::mdns_sd::MdnsSdImpl::get()?;
            Ok(Box::new(mdns))
        }
    }
}
