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
//! Test BLE FFI.
#![allow(unsafe_code)]

use jni::objects::{GlobalRef, JByteArray, JObject};
use jni::sys::jlong;
use jni::{JNIEnv, JavaVM};

use ble::platform::aosp::ble_ffi::{
    ffi_advertise_result, FfiAdvertiseRequest, FfiAdvertiseResult, FfiScanRequest, FfiScanResult,
};
use ble::platform::aosp::{
    AdvertiseCallback as RustAdvertiseCallback, AdvertiseError, AdvertiseHandle,
    ScanCallback as RustScanCallback, ScanError, ScanHandle,
};
use protobuf::{Parse, Serialize};

struct ScanCallback {
    java_vm: JavaVM,
    ble_ffi_test: GlobalRef,
}

impl ScanCallback {
    fn new(java_vm: JavaVM, ble_ffi_test: GlobalRef) -> ScanCallback {
        Self { java_vm, ble_ffi_test }
    }
}
impl RustScanCallback for ScanCallback {
    fn on_result(&self, result: Result<FfiScanResult, ScanError>) {
        let scan_result = result.unwrap();
        let mut env = self.java_vm.get_env().unwrap();
        let byte_array =
            env.byte_array_from_slice(scan_result.serialize().unwrap().as_slice()).unwrap();
        // Notify BleFfiTest that ScanCallback is called with the right result.
        let _ = env
            .call_method(&self.ble_ffi_test, "onScanResult", "([B)V", &[(&byte_array).into()])
            .unwrap();
    }
}

struct AdvertiseCallback {
    java_vm: JavaVM,
    ble_ffi_test: GlobalRef,
}

impl AdvertiseCallback {
    fn new(java_vm: JavaVM, ble_ffi_test: GlobalRef) -> AdvertiseCallback {
        Self { java_vm, ble_ffi_test }
    }
}

impl RustAdvertiseCallback for AdvertiseCallback {
    fn on_result(&self, result: Result<(), AdvertiseError>) {
        let mut env = self.java_vm.get_env().unwrap();
        let mut advertise_result = FfiAdvertiseResult::new();
        match result {
            Ok(()) => {
                advertise_result.set_error_code(ffi_advertise_result::ErrorCode::AdvertiseOk);
            }
            Err(AdvertiseError::AdvertiseFail(e)) => {
                advertise_result.set_error_code(ffi_advertise_result::ErrorCode::from(e));
            }
            _ => {
                advertise_result
                    .set_error_code(ffi_advertise_result::ErrorCode::AdvertiseFailedInternalError);
            }
        };
        let byte_array =
            env.byte_array_from_slice(advertise_result.serialize().unwrap().as_slice()).unwrap();
        // Notify BleFfiTest that AdvertiseCallback is called.
        let _ = env
            .call_method(&self.ble_ffi_test, "onAdvertiseResult", "([B)V", &[(&byte_array).into()])
            .unwrap();
    }
}

/// start BLE scan in the test.
/// # Arguments:
///   * `ble_ffi_test` - `BleFfiTest` Java object reference.
///   * `request` - A serialized `FfiScanRequest` to specify scan parameters.
/// # Return:
///   return a pointer of `ScanHandle` when success, crash otherwise.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_startScan(
    env: JNIEnv,
    ble_ffi_test: JObject,
    request: JByteArray,
) -> jlong {
    let request_byte = env.convert_byte_array(request).unwrap();
    let scan_request = FfiScanRequest::parse(request_byte.as_slice()).unwrap();
    let scan_handle = ble::platform::aosp::start_scan(
        scan_request,
        ScanCallback::new(env.get_java_vm().unwrap(), env.new_global_ref(ble_ffi_test).unwrap()),
    )
    .expect("start scan crashed in the test ffi.");
    Box::into_raw(Box::new(scan_handle)) as jlong
}

/// stop BLE scan in the test.
/// # Arguments:
///   * `ble_ffi_test` - `BleFfiTest` Java object reference.
///   * `handle` - pointer to the `ScanHandle` returned by starting the scan.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_stopScan(
    _env: JNIEnv,
    _ble_ffi_test: JObject,
    handle: jlong,
) {
    let scan_handle = Box::from_raw(handle as *mut ScanHandle);
    ble::platform::aosp::stop_scan(*scan_handle).unwrap();
}

/// start BLE advertising in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_startAdvertise(
    env: JNIEnv,
    ble_ffi_test: JObject,
    request: JByteArray,
) -> jlong {
    let request_byte = env.convert_byte_array(request).unwrap();
    let advertise_request = FfiAdvertiseRequest::parse(request_byte.as_slice()).unwrap();
    let advertise_handle = ble::platform::aosp::start_advertise(
        advertise_request,
        AdvertiseCallback::new(
            env.get_java_vm().unwrap(),
            env.new_global_ref(ble_ffi_test).unwrap(),
        ),
    )
    .expect("start advertise crashed in the test ffi.");
    Box::into_raw(Box::new(advertise_handle)) as jlong
}

/// stop BLE advertising in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_stopAdvertise(
    _env: JNIEnv,
    _ble_ffi_test: JObject,
    handle: jlong,
) {
    let advertise_handle = Box::from_raw(handle as *mut AdvertiseHandle);
    ble::platform::aosp::stop_advertise(*advertise_handle).unwrap();
}
