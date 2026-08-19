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
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//
//! Test BLE API.
#![allow(unsafe_code)]

use jni::objects::{JByteArray, JObject};
use jni::sys::jlong;
use jni::JNIEnv;
use protobuf::{Parse, Serialize};
use std::collections::HashMap;
use std::time::Duration;
use uuid::Uuid;

use ble::api::identifier::{BleAddress, BleAddressType, Identifier};
use ble::api::uuids::{BleUuid, BleUuidType, TypedBleUuid};
use ble::api::{
    AdvertiseHandle, AdvertisePriority, AdvertiseRequest, BleApi, EncodingType, ScanFilter,
    ScanHandle, ScanPriority, ScanRequest,
};
use ble::platform::android_jni::ble_ffi::ffi_scan_result::{ErrorCode, ScanDataType};
use ble::platform::android_jni::ble_ffi::{
    ffi_scan_request, FfiAdvertiseRequest, FfiScanRequest, FfiScanResult,
};
use ble::platform::android_jni::JniBle;

/// get JniBle in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_getJniBle(
    _env: JNIEnv,
    _obj: JObject,
) -> jlong {
    let jni_ble = JniBle::get(Duration::from_secs(5)).expect("Failed to get JniBle");
    Box::into_raw(Box::new(jni_ble)) as jlong
}

/// start scan in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_startScan(
    env: JNIEnv,
    _obj: JObject,
    jni_ble_ptr: jlong,
    request: JByteArray,
) -> jlong {
    let jni_ble = unsafe { &*(jni_ble_ptr as *const JniBle) };
    let request_bytes = env.convert_byte_array(request).expect("Failed to convert byte array");
    let ffi_request =
        FfiScanRequest::parse(request_bytes.as_slice()).expect("Failed to parse request");

    let uuid_str = ffi_request.uuid().to_str().expect("Failed to convert UUID to str");
    let uuid = Uuid::parse_str(uuid_str).expect("Failed to parse UUID");
    let scan_request = ScanRequest {
        scan_filter: ScanFilter {
            uuid: TypedBleUuid {
                uuid: BleUuid::Uuid128(*uuid.as_bytes()),
                uuid_type: BleUuidType::ServiceDataUuid,
            },
            allow_extended_adv: false,
            ..ScanFilter::default()
        },
        scan_priority: match ffi_request.priority() {
            ble::platform::android_jni::ble_ffi::ffi_scan_request::Priority::LowLatency => {
                ScanPriority::LowLatency
            }
            ble::platform::android_jni::ble_ffi::ffi_scan_request::Priority::Balanced => {
                ScanPriority::Balanced
            }
            ble::platform::android_jni::ble_ffi::ffi_scan_request::Priority::LowPower => {
                ScanPriority::LowPower
            }
            ble::platform::android_jni::ble_ffi::ffi_scan_request::Priority::Passive => {
                ScanPriority::Passive
            }
            _ => ScanPriority::Balanced,
        },
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");

    let scan_handle = match rt.block_on(jni_ble.start_scan(scan_request)) {
        Ok(handle) => handle,
        Err(_) => return 0,
    };
    Box::into_raw(Box::new(scan_handle)) as jlong
}

/// pull scan result in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_pullScanResult<'a>(
    env: JNIEnv<'a>,
    _obj: JObject<'a>,
    scan_handle_ptr: jlong,
) -> JByteArray<'a> {
    let scan_handle = unsafe { &mut *(scan_handle_ptr as *mut Box<dyn ScanHandle>) };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");

    if let Ok(mut rx) = scan_handle.events() {
        if let Some(ble_result) = rt.block_on(rx.recv()) {
            let mut ffi_result = FfiScanResult::new();
            ffi_result.set_error_code(ErrorCode::ScanOk);
            ffi_result.set_ble_address(ble_result.identifier.ble_address().to_ble_address_string());
            ffi_result.set_rssi(ble_result.rssi.unwrap_or(0) as i32);
            ffi_result.set_tx_power_level(ble_result.tx_power_level.unwrap_or(0) as i32);

            for (_uuid, bytes) in ble_result.data {
                ffi_result.set_data(bytes);
                ffi_result.set_scanDataType(ScanDataType::ServiceData);
                break;
            }

            let bytes = ffi_result.serialize().expect("Failed to serialize");
            return env.byte_array_from_slice(&bytes).expect("Failed to create byte array");
        }
    }
    env.new_byte_array(0).expect("Failed to create empty byte array")
}

/// stop scan in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_stopScan(
    _env: JNIEnv,
    _obj: JObject,
    scan_handle_ptr: jlong,
) {
    if scan_handle_ptr == 0 {
        return;
    }
    // Test stop scan in a different thread.
    std::thread::spawn(move || {
        let scan_handle = unsafe { Box::from_raw(scan_handle_ptr as *mut Box<dyn ScanHandle>) };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("Failed to create tokio runtime");
        let _ = rt.block_on(scan_handle.stop_scanning()).expect("Failed to stop scan");
    })
    .join()
    .expect("Failed to join scan thread");
}

/// start advertise in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_startAdvertise(
    env: JNIEnv,
    _obj: JObject,
    jni_ble_ptr: jlong,
    request: JByteArray,
) -> jlong {
    let jni_ble = unsafe { &*(jni_ble_ptr as *const JniBle) };
    let request_bytes = env.convert_byte_array(request).expect("Failed to convert byte array");
    let ffi_request =
        FfiAdvertiseRequest::parse(request_bytes.as_slice()).expect("Failed to parse request");

    let uuid_str = ffi_request.uuid().to_str().expect("Failed to convert UUID to str");
    let uuid =
        BleUuid::Uuid128(*Uuid::parse_str(uuid_str).expect("Failed to parse UUID").as_bytes());

    let mut data = HashMap::new();
    let _ = data.insert(uuid, ffi_request.data().to_vec());

    let advertise_request = AdvertiseRequest {
        priority: match ffi_request.priority() {
            ble::platform::android_jni::ble_ffi::ffi_advertise_request::Priority::LowLatency => {
                AdvertisePriority::LowLatency
            }
            ble::platform::android_jni::ble_ffi::ffi_advertise_request::Priority::Balanced => {
                AdvertisePriority::Balanced
            }
            ble::platform::android_jni::ble_ffi::ffi_advertise_request::Priority::LowPower => {
                AdvertisePriority::LowPower
            }
            _ => AdvertisePriority::Balanced,
        },
        is_extended_adv: false,
        data,
        encoding_type: EncodingType::Base64,
        is_connectable: ffi_request.is_connectable(),
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");

    let advertise_handle =
        rt.block_on(jni_ble.start_advertise(advertise_request)).expect("Failed to start advertise");
    Box::into_raw(Box::new(advertise_handle)) as jlong
}

/// stop advertise in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_stopAdvertise(
    _env: JNIEnv,
    _obj: JObject,
    advertise_handle_ptr: jlong,
) {
    if advertise_handle_ptr == 0 {
        return;
    }
    let advertise_handle =
        unsafe { Box::from_raw(advertise_handle_ptr as *mut Box<dyn AdvertiseHandle>) };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");
    let _ = rt.block_on(advertise_handle.stop_advertising()).expect("Failed to stop advertise");
}

/// start L2CAP listening in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_startL2capListening(
    _env: JNIEnv,
    _obj: JObject,
    jni_ble_ptr: jlong,
) -> jlong {
    let jni_ble = unsafe { &*(jni_ble_ptr as *const JniBle) };
    let server_handle = jni_ble.start_l2cap_listening().expect("Failed to start L2CAP listening");
    Box::into_raw(Box::new(server_handle)) as jlong
}

/// stop L2CAP listening in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_stopL2capListening(
    _env: JNIEnv,
    _obj: JObject,
    server_handle_ptr: jlong,
) {
    if server_handle_ptr == 0 {
        return;
    }
    let server_handle =
        unsafe { Box::from_raw(server_handle_ptr as *mut Box<dyn ble::api::L2capServer>) };
    server_handle.stop();
}

/// pull incoming connection in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_pullIncomingConnection(
    _env: JNIEnv,
    _obj: JObject,
    server_handle_ptr: jlong,
) -> jlong {
    let server_handle = unsafe { &mut *(server_handle_ptr as *mut Box<dyn ble::api::L2capServer>) };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");

    if let Ok(mut rx) = server_handle.incoming_connections() {
        match rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv()).await
        }) {
            Ok(Some(conn)) => {
                return Box::into_raw(Box::new(conn)) as jlong;
            }
            _ => return 0,
        }
    }
    0
}

/// read from a connection in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_readConnection<'a>(
    env: JNIEnv<'a>,
    _obj: JObject<'a>,
    conn_handle_ptr: jlong,
    len: jni::sys::jint,
) -> JByteArray<'a> {
    if conn_handle_ptr == 0 {
        return env.new_byte_array(0).unwrap();
    }
    let conn = unsafe { &mut *(conn_handle_ptr as *mut Box<dyn ble::api::L2capConnection>) };
    let mut reader = match conn.reader() {
        Ok(r) => r,
        Err(_) => return env.new_byte_array(0).unwrap(),
    };
    let mut data = vec![0u8; len as usize];
    match std::io::Read::read(&mut reader, &mut data) {
        Ok(bytes) => env.byte_array_from_slice(&data[..bytes]).unwrap(),
        Err(_) => env.new_byte_array(0).unwrap(),
    }
}

/// write to a connection in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_writeConnection(
    env: JNIEnv,
    _obj: JObject,
    conn_handle_ptr: jlong,
    data: JByteArray,
) -> jni::sys::jboolean {
    if conn_handle_ptr == 0 {
        return false.into();
    }
    let conn = unsafe { &mut *(conn_handle_ptr as *mut Box<dyn ble::api::L2capConnection>) };
    let mut writer = match conn.writer() {
        Ok(w) => w,
        Err(_) => return false.into(),
    };
    let data_bytes = env.convert_byte_array(data).unwrap();
    std::io::Write::write_all(&mut writer, &data_bytes).is_ok().into()
}

/// get server socket from handle in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_getServerSocket<'a>(
    env: JNIEnv<'a>,
    _obj: JObject<'a>,
    handle: jlong,
) -> JObject<'a> {
    let server_handle = unsafe { &*(handle as *const Box<dyn ble::api::L2capServer>) };
    let trait_ptr: *const dyn ble::api::L2capServer = &**server_handle;
    let data_ptr = trait_ptr as *const ();
    let jni_server_ref =
        unsafe { &*(data_ptr as *const ble::platform::android_jni::JniL2capServer) };
    env.new_local_ref(jni_server_ref.server.server_socket.as_obj()).unwrap()
}

/// get socket from connection handle in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_getConnectionSocket<'a>(
    env: JNIEnv<'a>,
    _obj: JObject<'a>,
    handle: jlong,
) -> JObject<'a> {
    let conn_handle = unsafe { &*(handle as *const Box<dyn ble::api::L2capConnection>) };
    let trait_ptr: *const dyn ble::api::L2capConnection = &**conn_handle;
    let data_ptr = trait_ptr as *const ();
    let jni_conn_ref =
        unsafe { &*(data_ptr as *const ble::platform::android_jni::JniL2capConnection) };
    env.new_local_ref(jni_conn_ref.socket.socket.as_obj()).unwrap()
}

/// close a connection in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_closeConnection(
    _env: JNIEnv,
    _obj: JObject,
    conn_handle_ptr: jlong,
) {
    if conn_handle_ptr == 0 {
        return;
    }
    let conn = unsafe { Box::from_raw(conn_handle_ptr as *mut Box<dyn ble::api::L2capConnection>) };
    conn.close();
}

/// get server PSM from handle in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub unsafe extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_getServerPsm<'a>(
    _env: JNIEnv<'a>,
    _obj: JObject<'a>,
    handle: jlong,
) -> jni::sys::jint {
    let server_handle = unsafe { &*(handle as *const Box<dyn ble::api::L2capServer>) };
    server_handle.psm() as jni::sys::jint
}

fn parse_mac_address(addr: &str) -> [u8; 6] {
    let mut val = [0u8; 6];
    for (i, part) in addr.split(':').enumerate() {
        if let Some(element) = val.get_mut(i) {
            *element = u8::from_str_radix(part, 16).expect("invalid mac");
        }
    }
    val
}

/// connect to BLE L2CAP server in the test.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_goog_android_nearby_bleffi_ApiFfi_connectToBleL2capServer(
    mut env: JNIEnv,
    _obj: JObject,
    jni_ble_ptr: jlong,
    mac_address: jni::objects::JString,
    psm: jni::sys::jint,
) -> jlong {
    let jni_ble = unsafe { &*(jni_ble_ptr as *const JniBle) };
    let mac_address: String =
        env.get_string(&mac_address).expect("Failed to get mac address").into();

    let address_bytes = parse_mac_address(&mac_address);
    let identifier = Identifier::new(BleAddress::new(address_bytes, BleAddressType::Public));

    match jni_ble.connect_to_ble_l2cap_server(identifier, psm as u16) {
        Ok(conn) => Box::into_raw(Box::new(conn)) as jlong,
        Err(_) => 0,
    }
}
