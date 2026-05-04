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

use jni::objects::{GlobalRef, JByteArray, JByteBuffer, JObject};
use jni::sys::jlong;
use jni::{JNIEnv, JavaVM};

use ble::platform::android_jni::{
    ffi_advertise_result, AdvertiseCallback as RustAdvertiseCallback,
    FfiAdvertiseRequest, FfiAdvertiseResult, FfiScanRequest, FfiScanResult,
    JniAdvertiseError, JniAdvertiseHandle, JniL2capServer, JniScanError, JniScanHandle,
    L2capSocket, ScanCallback as RustScanCallback,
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
    fn on_result(&self, result: Result<FfiScanResult, JniScanError>) {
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
    fn on_result(&self, result: Result<(), JniAdvertiseError>) {
        let mut env = self.java_vm.get_env().unwrap();
        let mut advertise_result = FfiAdvertiseResult::new();
        match result {
            Ok(()) => {
                advertise_result.set_error_code(ffi_advertise_result::ErrorCode::AdvertiseOk);
            }
            Err(JniAdvertiseError::AdvertiseFail(e)) => {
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
    let scan_handle = ble::platform::android_jni::start_scan(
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
    let scan_handle = Box::from_raw(handle as *mut JniScanHandle);
    ble::platform::android_jni::stop_scan(*scan_handle).unwrap();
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
    let advertise_handle = ble::platform::android_jni::start_advertise(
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
    let advertise_handle = Box::from_raw(handle as *mut JniAdvertiseHandle);
    ble::platform::android_jni::stop_advertise(*advertise_handle).unwrap();
}

/// start L2CAP server in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_startL2capServer(
    _env: JNIEnv,
    _ble_ffi_test: JObject,
) -> jlong {
    let handle = ble::platform::android_jni::start_l2cap_server()
        .expect("start L2CAP server crashed in the test ffi.");
    Box::into_raw(Box::new(handle)) as jlong
}

/// stop L2CAP server in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_stopL2capServer(
    _env: JNIEnv,
    _ble_ffi_test: JObject,
    handle: jlong,
) {
    let l2cap_handle = Box::from_raw(handle as *mut JniL2capServer);
    ble::platform::android_jni::stop_l2cap_server(*l2cap_handle).unwrap();
}

/// create L2CAP client socket in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_createL2capClientSocket(
    mut env: JNIEnv,
    _ble_ffi_test: JObject,
    mac_address: jni::objects::JString,
    psm: jni::sys::jint,
) -> jlong {
    let mac_address: String = env.get_string(&mac_address).unwrap().into();
    let socket = ble::platform::android_jni::create_l2cap_client_socket(&mac_address, psm)
        .expect("create L2CAP client socket crashed in the test ffi.");
    Box::into_raw(Box::new(socket)) as jlong
}

/// connect L2CAP socket in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_connect(
    _env: JNIEnv,
    _ble_ffi_test: JObject,
    handle: jlong,
) -> jni::sys::jboolean {
    let socket_handle = &*(handle as *const L2capSocket);
    socket_handle.connect().is_ok().into()
}

/// get server socket from handle in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_getServerSocket<'a>(
    env: JNIEnv<'a>,
    _ble_ffi_test: JObject<'a>,
    handle: jlong,
) -> JObject<'a> {
    let server_handle = &*(handle as *const JniL2capServer);
    env.new_local_ref(server_handle.server_socket.as_obj()).unwrap()
}

/// get socket from handle in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_getSocket<'a>(
    env: JNIEnv<'a>,
    _ble_ffi_test: JObject<'a>,
    handle: jlong,
) -> JObject<'a> {
    let socket_handle = &*(handle as *const L2capSocket);
    env.new_local_ref(socket_handle.socket.as_obj()).unwrap()
}

/// accept a connection in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_accept(
    _env: JNIEnv,
    _ble_ffi_test: JObject,
    handle: jlong,
) -> jlong {
    let server_handle = &*(handle as *const JniL2capServer);
    let socket = server_handle.accept().expect("accept failed in test");
    Box::into_raw(Box::new(socket)) as jlong
}

/// read from a socket into a ByteBuffer in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_L2capRead<'a>(
    env: JNIEnv<'a>,
    _ble_ffi_test: JObject<'a>,
    handle: jlong,
    data_buffer: JByteBuffer<'a>,
) -> jni::sys::jint {
    let socket_handle = &*(handle as *const L2capSocket);
    match socket_handle.read() {
        Ok(data) => {
            let buffer = env.get_direct_buffer_address(&data_buffer).unwrap();
            let capacity = env.get_direct_buffer_capacity(&data_buffer).unwrap();
            let len = std::cmp::min(data.len(), capacity);
            unsafe {
                std::ptr::copy_nonoverlapping(data.as_ptr(), buffer, len);
            }
            len as jni::sys::jint
        }
        Err(ble::platform::android_jni::L2capError::L2capEoF) => -1,
        Err(_) => -2,
    }
}

/// write to a socket in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_write(
    env: JNIEnv,
    _ble_ffi_test: JObject,
    handle: jlong,
    data: JByteArray,
) {
    let socket_handle = &*(handle as *const L2capSocket);
    let data_bytes = env.convert_byte_array(data).unwrap();
    socket_handle.write(&data_bytes).expect("write failed in test");
}

/// close a socket in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
#[allow(unsafe_op_in_unsafe_fn)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_BleFfiTest_closeSocket(
    _env: JNIEnv,
    _ble_ffi_test: JObject,
    handle: jlong,
) {
    let socket_handle = Box::from_raw(handle as *mut L2capSocket);
    socket_handle.close().unwrap();
}
