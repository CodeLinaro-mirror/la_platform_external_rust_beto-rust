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

//! # Cross-Platform IP Networking Library
//!
//! This document describes the API for a cross-platform IP networking library
//! designed to facilitate IP communication over various underlying transports.
//!
//! ## Overview
//!
//! This library provides a consistent interface for IP networking operations,
//! abstracting away the platform-specific details.
//!
//! Currently supported transports include:
//! -   **Bluetooth:** IPv6 over L2CAP
//!
//! This can be expanded in the future to support other transports if needed.
//!
//! ## Platform Support
//!
//! *   Android
//! *   Other platforms may be added in the future.

#[cfg(all(target_os = "android", not(feature = "jni")))]
uniffi::setup_scaffolding!();

/// This module provides the core API for interacting with Core IP Network.
pub mod api;

/// Module to provide IP Network implementation.
pub mod platform;

use crate::api::{NetworkApi, NetworkLibError};

/// Network to access IP Network APIs.
/// Return [`dyn NetworkApi`] to swap the implementation for different platforms.
pub type Network = Box<dyn NetworkApi>;

/// Return a Network instance for a client to use [`NetworkApi`].
pub fn get() -> Result<Network, NetworkLibError> {
    cfg_if::cfg_if! {
        if #[cfg(feature = "jni")] {
            use crate::platform::android_jni::JniNetwork;
            let network = JniNetwork::get()?;
            Ok(Box::new(network))
        } else if #[cfg(target_os = "android")] {
            use crate::platform::android::AndroidNetwork;
            let network = AndroidNetwork::get()?;
            Ok(Box::new(network))
        } else {
            Err(NetworkLibError::NetworkUnsupported)
        }
    }
}
