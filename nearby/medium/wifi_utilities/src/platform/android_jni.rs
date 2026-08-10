// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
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
//

#![allow(unsafe_code)]

use crate::{WifiMediumUtilities, WifiOperationMode, WifiUtilityError};
use async_trait::async_trait;
use jni::objects::{Global, JClass, JIntArray, JObject, JString};
use jni::sys::{jboolean, JNI_FALSE};
use jni::{jni_sig, jni_str, Env, EnvUnowned, JavaVM};
use log::{error, info};
use std::collections::HashMap;
use std::sync::OnceLock;

static WIFI_JNI_ENV: OnceLock<(JavaVM, Global<JObject<'static>>)> = OnceLock::new();

/// Register the required JNI objects with the Rust layer.
/// This function must be called exactly once from the Java side.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_google_android_nearby_wifiutilitiesffi_WifiUtilitiesFfi_initRust<
    'local,
>(
    mut env: EnvUnowned<'local>,
    wifi_ffi: JObject<'local>,
) -> jboolean {
    info!("Initializing Rust for Wifi Utilities JNI");
    env.with_env(|env| -> Result<jboolean, jni::errors::Error> {
        if let Ok(jvm) = env.get_java_vm() {
            if let Ok(wifi_ffi_ref) = env.new_global_ref(wifi_ffi) {
                Ok(WIFI_JNI_ENV.set((jvm, wifi_ffi_ref)).is_ok())
            } else {
                Ok(false)
            }
        } else {
            Ok(false)
        }
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[allow(clippy::type_complexity)]
fn get_wifi_infra_info_channel() -> &'static (
    tokio::sync::watch::Sender<Option<crate::WifiInfraInfo>>,
    tokio::sync::watch::Receiver<Option<crate::WifiInfraInfo>>,
) {
    static CHANNEL: std::sync::OnceLock<(
        tokio::sync::watch::Sender<Option<crate::WifiInfraInfo>>,
        tokio::sync::watch::Receiver<Option<crate::WifiInfraInfo>>,
    )> = std::sync::OnceLock::new();
    CHANNEL.get_or_init(|| tokio::sync::watch::channel(None))
}

/// Notify Rust that the connected Wi-Fi infrastructure information has changed.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_google_android_nearby_wifiutilitiesffi_WifiUtilitiesFfi_onWifiInfraInfoChanged<
    'local,
>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    connected: jboolean,
    ssid: JString<'local>,
    frequency: jni::sys::jint,
    localAddress: JString<'local>,
) {
    env.with_env(|env| -> Result<(), jni::errors::Error> {
        let info = if connected != JNI_FALSE {
            if let (Ok(ssid_jstr), Ok(local_addr_jstr)) =
                (env.get_string(&ssid), env.get_string(&localAddress))
            {
                let ssid: String = ssid_jstr.into();
                let local_addr_str: String = local_addr_jstr.into();
                if let Ok(local_address) = local_addr_str.parse::<std::net::IpAddr>() {
                    Some(crate::WifiInfraInfo {
                        ssid,
                        connected_ap_frequency: frequency as u32,
                        local_address,
                    })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let (tx, _) = get_wifi_infra_info_channel();
        let _ = tx.send(info);
        Ok(())
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

// Convert any JNI error to WifiUtilityError::NotAvailable
impl From<jni::errors::Error> for WifiUtilityError {
    fn from(error: jni::errors::Error) -> Self {
        error!("Underlying JNI error: {error:?}");
        WifiUtilityError::NotAvailable
    }
}

fn execute_jni_on_obj<F, T>(f: F) -> Result<T, WifiUtilityError>
where
    F: FnOnce(&mut Env<'_>, &JObject<'_>) -> Result<T, WifiUtilityError>,
{
    let (jvm, java_ffi) = WIFI_JNI_ENV.get().ok_or(WifiUtilityError::NotAvailable)?;

    jvm.attach_current_thread(|env| f(env, java_ffi.as_obj())).map_err(|e| {
        error!("JNI attach failed: {:?}", e);
        WifiUtilityError::NotAvailable
    })
}

// Convert from Rust `WifiOperationMode` to the equivalent `OP_MODE_` values
// defined in WifiAvailableChannel.
fn to_wifi_manager_op_mode(mode: WifiOperationMode) -> i32 {
    match mode {
        WifiOperationMode::WifiDirectGroupClient => 1 << 2,
        WifiOperationMode::WifiDirectGroupOwner => 1 << 3,
        WifiOperationMode::WifiAware => 1 << 4,
    }
}

/// Provides Wi-Fi utility methods for a specific platform over JNI.
#[derive(Debug)]
pub struct JniWifiManager;

impl JniWifiManager {
    /// Gets the platform-specific `JniWifiManager` implementation.
    pub fn get() -> Result<Self, WifiUtilityError> {
        if WIFI_JNI_ENV.get().is_some() {
            Ok(Self)
        } else {
            Err(WifiUtilityError::NotAvailable)
        }
    }
}

#[async_trait]
impl WifiMediumUtilities for JniWifiManager {
    fn is_wifi_enabled(&self) -> bool {
        execute_jni_on_obj(|env, obj| {
            Ok(env.call_method(obj, jni_str!("isWifiEnabled"), jni_sig!("()Z"), &[])?.z()?)
        })
        .unwrap_or(false)
    }

    async fn is_p2p_supported(&self) -> bool {
        execute_jni_on_obj(|env, obj| {
            Ok(env.call_method(obj, jni_str!("isP2pSupported"), jni_sig!("()Z"), &[])?.z()?)
        })
        .unwrap_or(false)
    }

    async fn is_aware_supported(&self) -> bool {
        execute_jni_on_obj(|env, obj| {
            Ok(env.call_method(obj, jni_str!("isAwareSupported"), jni_sig!("()Z"), &[])?.z()?)
        })
        .unwrap_or(false)
    }

    fn get_available_frequencies(
        &self,
        operation_mode: WifiOperationMode,
    ) -> Result<Vec<u32>, WifiUtilityError> {
        let wifi_manager_op_mode = to_wifi_manager_op_mode(operation_mode);
        execute_jni_on_obj(|env, obj| {
            let array_obj = env
                .call_method(
                    obj,
                    jni_str!("getUsableChannels"),
                    jni_sig!("(I)[I"),
                    &[wifi_manager_op_mode.into()],
                )?
                .l()?;

            if array_obj.is_null() {
                error!("Unable to retrieve available channels");
                return Err(WifiUtilityError::NotAvailable);
            }

            let array = env.cast_local::<JIntArray>(array_obj)?;
            let len = array.len(env)?;

            // Copy the JNI array into a local Rust vector
            let mut freqs_i32 = vec![0i32; len];
            array.get_region(env, 0, &mut freqs_i32)?;

            // Convert the i32 frequencies to u32
            let mut freqs_u32 = Vec::with_capacity(freqs_i32.len());
            for freq in freqs_i32 {
                freqs_u32.push(freq as u32);
            }
            Ok(freqs_u32)
        })
    }

    fn get_connected_ap_frequency(&self) -> Result<Option<u32>, WifiUtilityError> {
        execute_jni_on_obj(|env, obj| {
            let val = env
                .call_method(obj, jni_str!("getConnectedApFrequency"), jni_sig!("()I"), &[])?
                .i()?;

            if val == -1 {
                // Indicates that the device is not connected to an AP.
                Ok(None)
            } else {
                Ok(Some(val as u32))
            }
        })
    }

    fn get_connected_ap_ssid(&self) -> Result<Option<String>, WifiUtilityError> {
        execute_jni_on_obj(|env, obj| {
            let j_obj = env
                .call_method(
                    obj,
                    jni_str!("getConnectedApSsid"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;

            if j_obj.is_null() {
                Ok(None)
            } else {
                let j_str = env.cast_local::<JString>(j_obj)?;
                let ssid: String = env.get_string(&j_str)?.into();
                Ok(Some(ssid))
            }
        })
    }

    fn get_wifi_infra_info_receiver(
        &self,
    ) -> tokio::sync::watch::Receiver<Option<crate::WifiInfraInfo>> {
        let (_, rx) = get_wifi_infra_info_channel();
        rx.clone()
    }

    fn get_scan_frequencies(&self) -> Result<HashMap<u32, u32>, WifiUtilityError> {
        execute_jni_on_obj(|env, obj| {
            let array_obj =
                env.call_method(obj, jni_str!("getScanFrequencies"), jni_sig!("()[I"), &[])?.l()?;

            if array_obj.is_null() {
                error!("Unable to retrieve scan frequencies");
                return Err(WifiUtilityError::NotAvailable);
            }

            let array = env.cast_local::<JIntArray>(array_obj)?;
            let len = array.len(env)?;

            // The Java method returns a flattened int array representing key-value pairs:
            // [freq1, count1, freq2, count2, ...]. Verify that we have an even number of elements.
            if len % 2 != 0 {
                error!("Scan frequencies array has odd length {len}");
                return Err(WifiUtilityError::NotAvailable);
            }

            // Copy the JNI array into a local Rust vector
            let mut flattened = vec![0i32; len];
            array.get_region(env, 0, &mut flattened)?;

            // Unpack the flattened array into pairs of [frequency, count]
            let mut result_map = HashMap::new();
            let array_len = flattened.len();
            for i in (0..array_len).step_by(2) {
                let frequency = *flattened.get(i).ok_or(WifiUtilityError::NotAvailable)? as u32;
                let count = *flattened.get(i + 1).ok_or(WifiUtilityError::NotAvailable)? as u32;
                let _ = result_map.insert(frequency, count);
            }
            Ok(result_map)
        })
    }
}
