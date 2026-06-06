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

//! # Cross-Platform Bluetooth Low Energy (BLE) Library
//!
//! This document describes the API for a cross-platform Bluetooth Low Energy (BLE) library designed to simplify BLE interactions across iOS, macOS, Windows, and Android.
//! This library acts as a wrapper around the respective system APIs, providing a consistent interface for common BLE operations.
//!
//! ## Overview
//!
//! The library provides functionalities for:
//!
//! * **Advertising:** Broadcasting BLE advertisements.
//! * **Scanning:** Discovering nearby BLE devices.
//! * **System BLE settings check:** Checking if the system's BLE settings are enabled.
//!
//! ## Platform Support
//!
//! * iOS (Core Bluetooth)
//! * macOS (Core Bluetooth)
//! * Android (Android Bluetooth APIs)
//! * Windows (Windows Bluetooth APIs)
//!

#[cfg(all(target_os = "android", not(feature = "jni")))]
uniffi::setup_scaffolding!();

use crate::api::{BleApi, BleLibError};
use std::time::Duration;

/// This module provides the core API for interacting with Bluetooth Low Energy (BLE) devices.
pub mod api;
/// Module to provide BLE implementation.
pub mod platform;

/// Ble to access BLE APIs.
/// Return [`dyn BleApi`] to swap the implementation for different platforms.
pub type Ble = Box<dyn BleApi>;

impl Clone for Ble {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

/// Return a BLE instance for a client to use [`BleApi`].
#[allow(unused_variables)]
pub fn get(request_timeout: Duration) -> Result<Ble, BleLibError> {
    cfg_if::cfg_if! {
        if #[cfg(target_vendor = "apple")] {
            use crate::platform::macos::Ble as BleImpl;
            let ble = BleImpl::get(request_timeout)?;
            Ok(Box::new(ble))
        } else if #[cfg(target_os = "windows")] {
            use crate::platform::windows::Ble as BleImpl;
            let ble = BleImpl::get(request_timeout)?;
            Ok(Box::new(ble))
        } else if #[cfg(target_os = "android")] {
            cfg_if::cfg_if! {
                if #[cfg(feature = "jni")] {
                    use crate::platform::android_jni::JniBle as BleImpl;
                    let ble = BleImpl::get(request_timeout)?;
                    Ok(Box::new(ble))
                } else {
                    let ble = crate::platform::android::AndroidBle::get(request_timeout)?;
                    Ok(Box::new(ble))
                }
            }
        } else {
            Err(BleLibError::BleUnsupported)
        }
    }
}

/// Returns a BLE instance from the mock implementation.
#[cfg(feature = "testing")]
pub fn get_ble_from_mock(mock_ble: api::MockBleApi) -> Result<Ble, BleLibError> {
    Ok(Box::new(mock_ble))
}

cfg_if::cfg_if! {
    if #[cfg(feature = "fake_ble")] {
        use crate::api::{BleResult, ScanRequest};
        use tokio::sync::mpsc::UnboundedReceiver;
        use crossbeam::channel::Receiver;
        use crossbeam::channel::Sender;

        /// Fake BLE for testing.
        #[derive(Clone)]
        pub struct FakeBle {
            expected_request: ScanRequest,
            result_tx: Sender<BleResult>,
            result_rx: Receiver<BleResult>,
        }

        /// Faked BLE for testing.
        pub struct FakeScanner{
             stop_tx: std::sync::mpsc::Sender<bool>,
             receiver: Option<UnboundedReceiver<BleResult>>,
        }

        /// Returns a BLE instance from the fake implementation.
        pub fn get_ble_from_fake(fake_ble: FakeBle) -> Result<Ble, BleLibError>  {
            Ok(Box::new(fake_ble))
        }
    }
}
