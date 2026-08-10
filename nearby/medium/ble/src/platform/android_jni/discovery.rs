// Copyright 2026 Google LLC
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
#![allow(unsafe_code)]
// Auto-generated source codes by protoc, skip format and lint check.
#[allow(missing_docs, unused_results)]
#[allow(clippy::all)]
#[cfg(all(not(feature = "blaze"), not(feature = "soong")))]
pub mod ble_ffi {
    include!(concat!(env!("OUT_DIR"), "/protobuf_generated/generated.rs"));
}

// Auto-generated source codes by protoc, skip format and lint check.
#[allow(missing_docs, unused_results)]
#[allow(clippy::all)]
#[cfg(any(feature = "blaze", feature = "soong"))]
pub mod ble_ffi {
    pub use nearby_ble_ffi_rust_proto::*;
}

use crate::platform::android_jni::discovery::ble_ffi::{
    FfiAdvertiseRequest, FfiAdvertiseResult, FfiScanRequest, FfiScanResult,
};
use crate::platform::android_jni::discovery::ScanError::BleEnvEmpty;
use crate::platform::android_jni::BLE_ENV;
use jni::objects::{GlobalRef, JByteArray, JObject};
use jni::sys::jlong;
use jni::JNIEnv;
use protobuf::{Parse, Serialize};
use thiserror::Error;

/// Errors returned from BLE scan.
#[derive(Debug, Error)]
pub enum ScanError {
    /// Read from an empty BLE_ENV.
    #[error("Read empty BLE_ENV")]
    BleEnvEmpty,
    /// Failure in JNI calls.
    #[error("JNI error")]
    JniFail(#[from] jni::errors::Error),
    /// Failure in Proto parse.
    #[error("Proto parse error")]
    ProtoFail(#[from] protobuf::ParseError),
    /// Failure in Proto serialize.
    #[error("Proto serialize error")]
    ProtoSerialize(#[from] protobuf::SerializeError),
    /// Invalid MAC Address.
    #[error("Invalid MAC address")]
    InvalidMacAddress,
    /// Invalid payload encoding.
    #[error("Invalid payload encoding")]
    InvalidPayload,
}

/// Callback to return BLE scan results.
pub trait ScanCallback: Send + Sync {
    /// Return scan results.
    fn on_result(&self, result: Result<FfiScanResult, ScanError>);
}

/// Returns to the caller after start_scan.
pub struct FfiScanHandle {
    // reference to Ble$ScanCallback object in Java, used to stop scan.
    handle: GlobalRef,
    // pointer to Rust ScanCallback, used by stop scan to release the memory.
    callback_ptr: *mut Box<dyn ScanCallback>,
}

unsafe impl Send for FfiScanHandle {}
unsafe impl Sync for FfiScanHandle {}

impl Drop for FfiScanHandle {
    fn drop(&mut self) {
        unsafe {
            let _released = Box::from_raw(self.callback_ptr);
        }
    }
}

/// start BLE scan.
/// # Arguments:
///   * `scan_request` - A `FfiScanRequest` to specify scan parameters.
///   * `callback` - A `ScanCallback` to return scan results.
/// # Return:
///   return a `ScanHandle` when success. The handle will be used by `stop_scan()` to stop the scan.
///   return a `ScanError` when failed.
pub fn start_scan(
    scan_request: FfiScanRequest,
    callback: impl ScanCallback + 'static,
) -> Result<FfiScanHandle, ScanError> {
    let (jvm, java_ffi) = BLE_ENV.get().ok_or(BleEnvEmpty)?;
    let mut env = jvm.attach_current_thread().map_err(|_| ScanError::BleEnvEmpty)?;
    let out_bytes: Vec<u8> = scan_request.serialize()?;
    let byte_buf = env.byte_array_from_slice(&out_bytes)?;
    // Double Boxes to pass a thin pointer (instead of a fat pointer to the dyn object) through FFI.
    let callback_ptr: *mut Box<dyn ScanCallback> = Box::into_raw(Box::new(Box::new(callback)));
    let j_object = env
        .call_method(
            java_ffi,
            "startScan",
            "([BJ)Lcom/goog/android/nearby/bleffi/BleFfi$ScanHandleInterface;",
            &[(&byte_buf).into(), (callback_ptr as jlong).into()],
        )?
        .l()?;
    let handle = env.new_global_ref(j_object)?;
    Ok(FfiScanHandle { handle, callback_ptr })
}

/// Stop the BLE scan by the `scan_handle` returned from `sart_scan()`.
/// # Return
/// Return `ScanError` for a failure.
pub fn stop_scan(scan_handle: FfiScanHandle) -> Result<(), ScanError> {
    let (jvm, _) = BLE_ENV.get().ok_or(BleEnvEmpty)?;
    let mut env = jvm.attach_current_thread().map_err(|_| ScanError::BleEnvEmpty)?;
    let handle = &scan_handle.handle;
    let _ = env.call_method(handle, "stopScan", "()V", &[])?;
    Ok(())
}

/// Errors returned after start advertising.
#[derive(Debug, Error)]
pub enum AdvertiseError {
    /// Read from an empty BLE_ENV.
    #[error("Read empty BLE_ENV")]
    BleEnvEmpty,
    /// Failure in JNI calls.
    #[error("JNI error")]
    JniFail(#[from] jni::errors::Error),
    /// Failure in Proto parse.
    #[error("Proto parse error")]
    ProtoFail(#[from] protobuf::ParseError),
    /// Failure in Proto serialize.
    #[error("Proto serialize error")]
    ProtoSerialize(#[from] protobuf::SerializeError),
    /// Failure in Advertise.
    #[error("Advertise failure: {0:?}")]
    AdvertiseFail(ble_ffi::ffi_advertise_result::ErrorCode),
    /// Java returned null handle.
    #[error("Java returned null handle")]
    NullHandle,
}

/// Callback to return BLE advertise results.
pub trait AdvertiseCallback: Send + Sync {
    /// Return advertise results.
    fn on_result(&self, result: Result<(), AdvertiseError>);
}

/// Returns to the caller after start_advertise.
pub struct AdvertiseHandle {
    // reference to Ble$AdvertiseHandleInterface object in Java, used to stop advertising.
    handle: GlobalRef,
    // pointer to Rust AdvertiseCallback, used by stop scan to release the memory.
    callback_ptr: *mut Box<dyn AdvertiseCallback>,
}

unsafe impl Send for AdvertiseHandle {}
unsafe impl Sync for AdvertiseHandle {}

impl Drop for AdvertiseHandle {
    fn drop(&mut self) {
        unsafe {
            let _released = Box::from_raw(self.callback_ptr);
        }
    }
}

/// start a BLE advertisement.
/// # Arguments:
///   * `advertise_request` - A `FfiAdvertiseRequest` to specify advertise parameters.
///   * `callback` - A `AdvertiseCallback` to return advertise results.
/// # Return:
///   return a `AdvertiseHandle` when success. The handle will be used by `stop_advertise()` to stop the advertising.
///   return a `AdvertiseError` when failed.
pub fn start_advertise(
    advertise_request: FfiAdvertiseRequest,
    callback: impl AdvertiseCallback + 'static,
) -> Result<AdvertiseHandle, AdvertiseError> {
    let (jvm, java_ffi) = BLE_ENV.get().ok_or(AdvertiseError::BleEnvEmpty)?;
    let mut env = jvm.attach_current_thread().map_err(|_| AdvertiseError::BleEnvEmpty)?;
    let out_bytes: Vec<u8> = advertise_request.serialize()?;
    let byte_buf = env.byte_array_from_slice(&out_bytes)?;
    // Double Boxes to pass a thin pointer (instead of a fat pointer to the dyn object) through FFI.
    let callback_ptr: *mut Box<dyn AdvertiseCallback> = Box::into_raw(Box::new(Box::new(callback)));
    let j_object = env
        .call_method(
            java_ffi,
            "startAdvertise",
            "([BJ)Lcom/goog/android/nearby/bleffi/BleFfi$AdvertiseHandleInterface;",
            &[(&byte_buf).into(), (callback_ptr as jlong).into()],
        )?
        .l()?;
    if j_object.is_null() {
        return Err(AdvertiseError::NullHandle);
    }
    let handle = env.new_global_ref(j_object)?;
    Ok(AdvertiseHandle { handle, callback_ptr })
}

/// Stop the BLE advertisement by the `advertise_handle` returned from `start_advertise()`.
/// # Return
/// Return `AdvertiseError` for a failure.
// TODO: handle race with onScanResult().
pub fn stop_advertise(advertise_handle: AdvertiseHandle) -> Result<(), AdvertiseError> {
    let (jvm, _) = BLE_ENV.get().ok_or(AdvertiseError::BleEnvEmpty)?;
    let mut env = jvm.attach_current_thread().map_err(|_| AdvertiseError::BleEnvEmpty)?;
    let handle = &advertise_handle.handle;
    let _ = env.call_method(handle, "stopAdvertise", "()V", &[])?;
    Ok(())
}

/// Callback to be called by Java to return results of BLE scan, initiated by `start_scan()`.
/// # Arguments
///   * `result` - the BLE scan result.
///   * `callback_ptr` - pointer to the callback object passed by `start_scan()`.
/// # Safety
/// The caller from Java must ensure `result` and `callback_ptr` is valid.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfi_onScanResult(
    env: JNIEnv,
    _ble_ffi: JObject,
    result: JByteArray,
    callback_ptr: jlong,
) {
    let callback = callback_ptr as *mut Box<dyn ScanCallback>;
    match env.convert_byte_array(result) {
        Ok(result_serialized) => match FfiScanResult::parse(result_serialized.as_slice()) {
            Ok(scan_result) => unsafe {
                (*callback).on_result(Ok(scan_result));
            },
            Err(e) => unsafe {
                (*callback).on_result(Err(e.into()));
            },
        },
        Err(e) => unsafe {
            (*callback).on_result(Err(e.into()));
        },
    }
}

/// Callback to be called by Java to return results of BLE advertisement, initiated by `start_advertise()`.
/// # Arguments
///   * `result` - the BLE advertise result.
///   * `callback_ptr` - pointer to the callback object passed by `start_advertise()`.
/// # Safety
/// The caller from Java must ensure `result` and `callback_ptr` is valid.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfi_onAdvertiseResult(
    env: JNIEnv,
    _ble_ffi: JObject,
    result: JByteArray,
    callback_ptr: jlong,
) {
    let callback = callback_ptr as *mut Box<dyn AdvertiseCallback>;
    match env.convert_byte_array(result) {
        Ok(result_bytes) => match FfiAdvertiseResult::parse(result_bytes.as_slice()) {
            Ok(advertise_result) => {
                let error_code = advertise_result.error_code();
                if error_code == ble_ffi::ffi_advertise_result::ErrorCode::AdvertiseOk {
                    unsafe {
                        (*callback).on_result(Ok(()));
                    }
                } else {
                    unsafe {
                        (*callback).on_result(Err(AdvertiseError::AdvertiseFail(error_code)));
                    }
                }
            }
            Err(e) => unsafe {
                (*callback).on_result(Err(AdvertiseError::ProtoFail(e)));
            },
        },
        Err(e) => unsafe {
            (*callback).on_result(Err(AdvertiseError::JniFail(e)));
        },
    }
}
