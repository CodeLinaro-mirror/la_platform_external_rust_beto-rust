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

use crate::api::{AdvertiseError, BleLibError, ScanError};
use windows::core::Error;
/// Converts Windows Error to the `BleLibError` in this library.
/// It is hard to add unit test because importing system error codes within unit tests can be challenging,
/// Windows system error codes (HRESULTs) are specific to the Windows operating system.
impl From<Error> for BleLibError {
    fn from(e: Error) -> Self {
        BleLibError::System(e.to_string())
    }
}
/// Converts Windows Error to the `AdvertiseError` in this library.
impl From<Error> for AdvertiseError {
    fn from(e: Error) -> Self {
        AdvertiseError::InternalError(e.to_string())
    }
}
/// Converts Windows Error to the `ScanError` in this library.
impl From<Error> for ScanError {
    fn from(e: Error) -> Self {
        ScanError::InternalError(e.to_string())
    }
}
