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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//

#![allow(unsafe_code)]

#[cfg(feature = "cargo_build")]
#[allow(missing_docs, unused_results)]
#[allow(clippy::all)]
pub mod ble_ffi {
    include!(concat!(env!("OUT_DIR"), "/protobuf_generated/generated.rs"));
}

#[cfg(not(feature = "cargo_build"))]
pub use nearby_ble_ffi_rust_proto as ble_ffi;

use crate::platform::android_jni::discovery::ScanError::BleEnvEmpty;
use crate::platform::android_jni::BLE_ENV;
use jni::objects::{GlobalRef, JByteArray, JObject};
use jni::sys::{jboolean, jlong};
use jni::JNIEnv;
#[allow(unused_imports)]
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
    /// Failure in Proto operations.
    #[error("Proto error: {0}")]
    ProtoError(String),
}

/// Callback to return BLE scan results.
pub trait ScanCallback {
    /// Return scan results.
    fn on_result(&self, result: Result<ble_ffi::FfiScanResult, ScanError>);
}

/// Returns to the caller after start_scan.
pub struct ScanHandle {
    // reference to Ble$ScanCallback object in Java, used to stop scan.
    handle: GlobalRef,
    // pointer to Rust ScanCallback, used by stop scan to release the memory.
    callback_ptr: *mut Box<dyn ScanCallback>,
}

impl Drop for ScanHandle {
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
    scan_request: ble_ffi::FfiScanRequest,
    callback: impl ScanCallback + 'static,
) -> Result<ScanHandle, ScanError> {
    let (jvm, java_ffi) = BLE_ENV.get().ok_or(BleEnvEmpty)?;
    let mut env = jvm.get_env()?;
    let out_bytes: Vec<u8> =
        scan_request.serialize().map_err(|e| ScanError::ProtoError(format!("{e:?}")))?;
    let byte_buf = env.byte_array_from_slice(&out_bytes)?;
    // Double Boxes to pass a thin pointer (instead of a fat pointer to the dyn object) through FFI.
    let callback_ptr: *mut Box<dyn ScanCallback> = Box::into_raw(Box::new(Box::new(callback)));
    let j_object = match env.call_method(
        java_ffi,
        "startScan",
        "([BJ)Ljava/lang/Object;",
        &[(&byte_buf).into(), (callback_ptr as jlong).into()],
    ) {
        Ok(res) => res.l()?,
        Err(e) => {
            log::error!("JNI call_method for startScan failed. Commanding ART VM to dump pending exception trace:");
            if env.exception_occurred().is_ok() {
                let _ = env.exception_describe();
                let _ = env.exception_clear();
            }
            unsafe {
                let _ = Box::from_raw(callback_ptr);
            }
            return Err(ScanError::JniFail(e));
        }
    };
    if j_object.is_null() {
        log::error!("Java startScan returned null (likely Bluetooth scanner is null or missing permissions).");
        unsafe {
            let _ = Box::from_raw(callback_ptr);
        }
        return Err(ScanError::BleEnvEmpty);
    }
    let handle = env.new_global_ref(j_object)?;
    Ok(ScanHandle { handle, callback_ptr })
}

/// Stop the BLE scan by the `scan_handle` returned from `start_scan()`.
/// # Return
/// Return `ScanError` for a failure.
pub fn stop_scan(scan_handle: ScanHandle) -> Result<(), ScanError> {
    let (jvm, _) = BLE_ENV.get().ok_or(BleEnvEmpty)?;
    let mut env = jvm.get_env()?;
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
    /// Failure in Proto operations.
    #[error("Proto error: {0}")]
    ProtoError(String),
    /// Failure in Advertise.
    #[error("Advertise failure: {0:?}")]
    AdvertiseFail(ble_ffi::ffi_advertise_result::ErrorCode),
}

/// Callback to return BLE advertise results.
pub trait AdvertiseCallback {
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
    advertise_request: ble_ffi::FfiAdvertiseRequest,
    callback: impl AdvertiseCallback + 'static,
) -> Result<AdvertiseHandle, AdvertiseError> {
    let (jvm, java_ffi) = BLE_ENV.get().ok_or(AdvertiseError::BleEnvEmpty)?;
    let mut env = jvm.get_env()?;
    let out_bytes: Vec<u8> =
        advertise_request.serialize().map_err(|e| AdvertiseError::ProtoError(format!("{e:?}")))?;
    let byte_buf = env.byte_array_from_slice(&out_bytes)?;
    // Double Boxes to pass a thin pointer (instead of a fat pointer to the dyn object) through FFI.
    let callback_ptr: *mut Box<dyn AdvertiseCallback> = Box::into_raw(Box::new(Box::new(callback)));
    let j_object = match env.call_method(
        java_ffi,
        "startAdvertise",
        "([BJ)Ljava/lang/Object;",
        &[(&byte_buf).into(), (callback_ptr as jlong).into()],
    ) {
        Ok(res) => res.l()?,
        Err(e) => {
            log::error!("JNI call_method for startAdvertise failed. Commanding ART VM to dump pending exception trace:");
            if env.exception_occurred().is_ok() {
                let _ = env.exception_describe();
                let _ = env.exception_clear();
            }
            unsafe {
                let _ = Box::from_raw(callback_ptr);
            }
            return Err(AdvertiseError::JniFail(e));
        }
    };
    if j_object.is_null() {
        log::error!("Java startAdvertise returned null (likely Bluetooth advertiser is null or missing permissions).");
        unsafe {
            let _ = Box::from_raw(callback_ptr);
        }
        return Err(AdvertiseError::BleEnvEmpty);
    }
    let handle = env.new_global_ref(j_object)?;
    Ok(AdvertiseHandle { handle, callback_ptr })
}

/// Stop the BLE advertisement by the `advertise_handle` returned from `start_advertise()`.
/// # Return
/// Return `AdvertiseError` for a failure.
pub fn stop_advertise(advertise_handle: AdvertiseHandle) -> Result<(), AdvertiseError> {
    let (jvm, _) = BLE_ENV.get().ok_or(AdvertiseError::BleEnvEmpty)?;
    let mut env = jvm.get_env()?;
    let handle = &advertise_handle.handle;
    let _ = env.call_method(handle, "stopAdvertise", "()V", &[])?;
    Ok(())
}

/// FFI function to initialize BLE in Rust.
/// This function must be called exactly once from the Java side.
/// # Arguments
///   * `env` - contains the JVM.
///   * `ble_ffi` - reference to the Java BleFfi object.
/// # Return
///   True if the initialization succeeds.
/// # Safety
/// The caller from Java must ensure `ble_ffi`.
#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfi_initRust(
    env: JNIEnv,
    ble_ffi: JObject,
) -> jboolean {
    if let Ok(jvm) = env.get_java_vm() {
        if let Ok(ble_ffi_ref) = env.new_global_ref(ble_ffi) {
            BLE_ENV.set((jvm, ble_ffi_ref)).is_ok().into()
        } else {
            false.into()
        }
    } else {
        false.into()
    }
}

/// Callback to be called by Java to return results of BLE scan, initiated by `start_scan()`.
/// # Arguments
///   * `env` - contains the JNI context.
///   * `_class` - JNI class.
///   * `callback_ptr` - pointer to the callback object passed by `start_scan()`.
///   * `result` - the BLE scan result.
/// # Safety
/// The caller from Java must ensure `result` and `callback_ptr` is valid.
#[no_mangle]
#[allow(non_snake_case)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfi_onScanResult(
    env: JNIEnv,
    _class: JObject,
    result: JByteArray,
    callback_ptr: jlong,
) {
    let callback = callback_ptr as *mut Box<dyn ScanCallback>;
    match env.convert_byte_array(result) {
        Ok(result_serialized) => {
            match ble_ffi::FfiScanResult::parse(result_serialized.as_slice()) {
                Ok(scan_result) => unsafe {
                    (*callback).on_result(Ok(scan_result));
                },
                Err(e) => unsafe {
                    (*callback).on_result(Err(ScanError::ProtoError(format!("{e:?}"))));
                },
            }
        }
        Err(e) => unsafe {
            (*callback).on_result(Err(ScanError::JniFail(e)));
        },
    }
}

/// Callback to be called by Java to return results of BLE advertisement, initiated by `start_advertise()`.
/// # Arguments
///   * `env` - contains the JNI context.
///   * `_class` - JNI class.
///   * `callback_ptr` - pointer to the callback object passed by `start_advertise()`.
///   * `result` - the BLE advertise result.
/// # Safety
/// The caller from Java must ensure `result` and `callback_ptr` is valid.
#[no_mangle]
#[allow(non_snake_case)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfi_onAdvertiseResult(
    env: JNIEnv,
    _class: JObject,
    result: JByteArray,
    callback_ptr: jlong,
) {
    let callback = callback_ptr as *mut Box<dyn AdvertiseCallback>;
    match env.convert_byte_array(result) {
        Ok(result_bytes) => match ble_ffi::FfiAdvertiseResult::parse(result_bytes.as_slice()) {
            Ok(advertise_result) => {
                let error_code = advertise_result.as_view().error_code();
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
                (*callback).on_result(Err(AdvertiseError::ProtoError(format!("{e:?}"))));
            },
        },
        Err(e) => unsafe {
            (*callback).on_result(Err(AdvertiseError::JniFail(e)));
        },
    }
}
