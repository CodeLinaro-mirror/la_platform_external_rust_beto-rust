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

// Auto-generated source codes by protoc, skip format and lint check.
#[allow(missing_docs, unused_results)]
#[allow(clippy::all)]
#[cfg(all(not(feature = "blaze"), not(feature = "soong")))]
pub mod wifi_direct_ffi {
    include!(concat!(env!("OUT_DIR"), "/protobuf_generated/generated.rs"));
}

// Auto-generated source codes by protoc, skip format and lint check.
#[allow(missing_docs, unused_results)]
#[allow(clippy::all)]
#[cfg(any(feature = "blaze", feature = "soong"))]
pub mod wifi_direct_ffi {
    pub use wifi_direct_rust_proto::*;
}

use crate::{
    WifiDirectClientNetworkInfo, WifiDirectError, WifiDirectGroupConfig,
    WifiDirectGroupCreateResult, WifiDirectGroupJoinRequest, WifiDirectGroupToken,
    WifiDirectMedium,
};
use async_trait::async_trait;
use jni::objects::{Global, JByteArray, JObject};
use jni::sys::{jboolean, JNI_FALSE};
use jni::{jni_sig, jni_str, Env, EnvUnowned, JavaVM};
use log::{error, info};
use protobuf::Parse;
use std::sync::OnceLock;
use tokio_util::sync::CancellationToken;
use wifi_direct_ffi::{FfiWifiDirectClientNetworkInfo, FfiWifiDirectGroupCreateResult};

static WIFI_DIRECT_JNI_ENV: OnceLock<(JavaVM, Global<JObject<'static>>)> = OnceLock::new();

/// Register the required JNI objects with the Rust layer.
/// This function must be called exactly once from the Java side.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_google_android_nearby_wifidirectffi_WifiDirectFfi_initRust<
    'local,
>(
    mut env: EnvUnowned<'local>,
    wifi_direct_ffi: JObject<'local>,
) -> jboolean {
    info!("Initializing Rust for Wifi Direct JNI");
    env.with_env(|env| -> Result<jboolean, jni::errors::Error> {
        if let Ok(jvm) = env.get_java_vm() {
            if let Ok(wifi_direct_ffi_ref) = env.new_global_ref(wifi_direct_ffi) {
                Ok(WIFI_DIRECT_JNI_ENV.set((jvm, wifi_direct_ffi_ref)).is_ok())
            } else {
                Ok(false)
            }
        } else {
            Ok(false)
        }
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

// Convert any JNI error to WifiDirectError::NotAvailable
impl From<jni::errors::Error> for WifiDirectError {
    fn from(error: jni::errors::Error) -> Self {
        error!("Underlying JNI error: {error:?}");
        WifiDirectError::NotAvailable
    }
}

fn execute_jni_on_obj<F, T>(f: F) -> Result<T, WifiDirectError>
where
    F: FnOnce(&mut Env<'_>, &JObject<'_>) -> Result<T, WifiDirectError>,
{
    let (jvm, java_ffi) = WIFI_DIRECT_JNI_ENV.get().ok_or(WifiDirectError::NotAvailable)?;

    jvm.attach_current_thread(|env| f(env, java_ffi.as_obj())).map_err(|e| {
        error!("JNI attach failed: {:?}", e);
        WifiDirectError::NotAvailable
    })
}

/// In Rust async, cancellation is done by dropping the future. However, JNI calls running
/// in `spawn_blocking` cannot be abruptly aborted. This guard translates the dropped future
/// into a token cancellation, signaling the background JNI thread to abort and clean up
/// (e.g., to prevent leaking orphan Wi-Fi Direct groups).
struct CleanupGuard {
    token: CancellationToken,
    completed: bool,
}

// Drop will either occur when the future is dropped or when the method returns.
// Cancel the token if the future is dropped before completion.
impl Drop for CleanupGuard {
    fn drop(&mut self) {
        if !self.completed {
            info!("Future dropped before completion, cancelling token");
            self.token.cancel();
        }
    }
}

/// Manages Wi-Fi Direct JNI operations for Android Platform.
#[derive(Debug)]
pub struct JniWifiDirect;

#[async_trait]
impl WifiDirectMedium for JniWifiDirect {
    async fn create_group(
        &mut self,
        config: WifiDirectGroupConfig,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectGroupCreateResult, WifiDirectError> {
        if cancellation_token.is_cancelled() {
            return Err(WifiDirectError::OperationCancelled);
        }

        let mut cleanup_guard =
            CleanupGuard { token: cancellation_token.clone(), completed: false };

        let thread_token = cancellation_token.clone();
        let res = tokio::task::spawn_blocking(move || {
            execute_jni_on_obj(|env, obj| {
                // Convert the Rust config fields to their JNI equivalents
                let ssid_j = env.new_string(&config.ssid)?;
                let passphrase_j = env.new_string(&config.passphrase)?;
                let frequency_j = config.channel.map(|c| c as i32).unwrap_or(-1);

                let result_bytes_j = env
                    .call_method(
                        obj,
                        jni_str!("createGroup"),
                        jni_sig!("(Ljava/lang/String;Ljava/lang/String;I)[B"),
                        &[(&ssid_j).into(), (&passphrase_j).into(), frequency_j.into()],
                    )?
                    .l()?;

                if result_bytes_j.is_null() {
                    return Err(jni::errors::Error::NullPtr("createGroup returned null").into());
                }

                if thread_token.is_cancelled() {
                    info!("Cleaning up in the JNI thread");
                    let _ = env.call_method(
                        obj,
                        jni_str!("cleanupConnectionAttempt"),
                        jni_sig!("()V"),
                        &[],
                    )?;
                    return Err(WifiDirectError::OperationCancelled);
                }

                let result_array = env.cast_local::<JByteArray>(result_bytes_j)?;
                let result_bytes = env.convert_byte_array(&result_array)?;
                let result_proto =
                    FfiWifiDirectGroupCreateResult::parse(result_bytes.as_slice())
                        .map_err(|_| jni::errors::Error::NullPtr("failed to parse proto"))?;

                Ok(result_proto)
            })
        })
        .await
        .map_err(|_| WifiDirectError::OperationFailed)??;

        cleanup_guard.completed = true;
        if cancellation_token.is_cancelled() {
            info!("Cleaning up after the JNI thread was joined");
            let _ = execute_jni_on_obj(|env, obj| {
                let _ = env.call_method(
                    obj,
                    jni_str!("cleanupConnectionAttempt"),
                    jni_sig!("()V"),
                    &[],
                )?;
                Ok(())
            });
            return Err(WifiDirectError::OperationCancelled);
        }

        Ok(WifiDirectGroupCreateResult {
            ssid: res.ssid().to_string(),
            passphrase: res.passphrase().to_string(),
            frequency_mhz: res.frequency_mhz() as u16,
            owner_ip_addr: res
                .owner_ip_addr()
                .to_string()
                .parse()
                .map_err(|_| WifiDirectError::InvalidArgument)?,
            scope_id: res.scope_id() as u16,
            group_token: WifiDirectGroupToken(res.group_token() as u32),
            local_device_name: None,
        })
    }

    async fn connect_to_group(
        &mut self,
        group: WifiDirectGroupJoinRequest,
        cancellation_token: CancellationToken,
    ) -> Result<WifiDirectClientNetworkInfo, WifiDirectError> {
        if cancellation_token.is_cancelled() {
            return Err(WifiDirectError::OperationCancelled);
        }

        let mut cleanup_guard =
            CleanupGuard { token: cancellation_token.clone(), completed: false };

        let thread_token = cancellation_token.clone();
        let res = tokio::task::spawn_blocking(move || {
            execute_jni_on_obj(|env, obj| {
                // Convert the Rust config fields to their JNI equivalents
                let ssid_j = env.new_string(&group.ssid)?;
                let passphrase_j = env.new_string(&group.passphrase)?;
                let freq_j = group.frequency_mhz as i32;

                let result_bytes_j = env
                    .call_method(
                        obj,
                        jni_str!("connectToGroup"),
                        jni_sig!("(Ljava/lang/String;Ljava/lang/String;I)[B"),
                        &[(&ssid_j).into(), (&passphrase_j).into(), freq_j.into()],
                    )?
                    .l()?;

                if result_bytes_j.is_null() {
                    return Err(jni::errors::Error::NullPtr("connectToGroup returned null").into());
                }

                if thread_token.is_cancelled() {
                    info!("Cleaning up in the JNI thread");
                    let _ = env.call_method(
                        obj,
                        jni_str!("cleanupConnectionAttempt"),
                        jni_sig!("()V"),
                        &[],
                    )?;
                    return Err(WifiDirectError::OperationCancelled);
                }

                let result_array = env.cast_local::<JByteArray>(result_bytes_j)?;
                let result_bytes = env.convert_byte_array(&result_array)?;
                let result_proto =
                    FfiWifiDirectClientNetworkInfo::parse(result_bytes.as_slice())
                        .map_err(|_| jni::errors::Error::NullPtr("failed to parse proto"))?;

                Ok(result_proto)
            })
        })
        .await
        .map_err(|_| WifiDirectError::OperationFailed)??;

        cleanup_guard.completed = true;
        if cancellation_token.is_cancelled() {
            info!("Cleaning up after the JNI thread was joined");
            let _ = execute_jni_on_obj(|env, obj| {
                let _ = env.call_method(
                    obj,
                    jni_str!("cleanupConnectionAttempt"),
                    jni_sig!("()V"),
                    &[],
                )?;
                Ok(())
            });
            return Err(WifiDirectError::OperationCancelled);
        }

        Ok(WifiDirectClientNetworkInfo {
            interface_name: res.interface_name().to_string(),
            interface_ip_addr: res
                .interface_ip_addr()
                .to_string()
                .parse()
                .map_err(|_| WifiDirectError::InvalidArgument)?,
            scope_id: res.scope_id() as u16,
            group_token: WifiDirectGroupToken(res.group_token() as u32),
        })
    }

    async fn remove_group(
        &mut self,
        group_token: WifiDirectGroupToken,
    ) -> Result<(), WifiDirectError> {
        let token_j = group_token.0 as i32;
        let res = tokio::task::spawn_blocking(move || {
            execute_jni_on_obj(|env, obj| {
                let success = env
                    .call_method(obj, jni_str!("removeGroup"), jni_sig!("(I)Z"), &[token_j.into()])?
                    .z()?;
                Ok(success)
            })
        })
        .await
        .map_err(|_| WifiDirectError::OperationFailed)??;

        if res {
            Ok(())
        } else {
            Err(WifiDirectError::OperationFailed)
        }
    }
}
