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
//
//! L2CAP implementation for JNI.
#![allow(unsafe_code)]
use crate::platform::android_jni::BLE_ENV;
use jni::objects::GlobalRef;
use std::io::{Read, Write};
use thiserror::Error;

/// Errors returned from L2CAP operations.
#[derive(Debug, Error)]
pub enum L2capError {
    /// Read from an empty BLE_ENV.
    #[error("Read empty BLE_ENV")]
    BleEnvEmpty,
    /// Failure in JNI calls.
    #[error("JNI error")]
    JniFail(#[from] jni::errors::Error),
    /// Failure in Proto operations.
    #[error("Proto error: {0}")]
    ProtoError(String),
    /// Failure in L2CAP operation.
    #[error("L2CAP operation failed")]
    L2capFail,
    /// Reach the end of input.
    #[error("L2CAP EoF read")]
    L2capEoF,
}

/// Return by start_l2cap_server.
/// Hold a reference to BluetoothServerSocket.
/// Used to accept incoming L2CAP connections.
#[derive(Clone)]
pub struct L2capServer {
    /// reference to BleFfi$BluetoothServerSocketInterface.
    pub server_socket: GlobalRef,
}

impl L2capServer {
    /// Accept a connection.
    /// Return a `L2capSocket` when succeeded. Return a `L2capError` otherwise.
    pub fn accept(&self) -> Result<L2capSocket, L2capError> {
        let (jvm, _) = BLE_ENV.get().ok_or(L2capError::BleEnvEmpty)?;
        let _guard = jvm.attach_current_thread().map_err(|e| L2capError::JniFail(e))?;
        let mut env = jvm.get_env()?;
        let j_object = env
            .call_method(
                &self.server_socket,
                "accept",
                "()Lcom/goog/android/nearby/bleffi/BleFfi$BluetoothSocketInterface;",
                &[],
            )?
            .l()?;
        if j_object.is_null() {
            return Err(L2capError::L2capFail);
        }
        let handle = env.new_global_ref(j_object)?;
        Ok(L2capSocket { socket: handle })
    }

    /// Close the server socket.
    pub fn close(self) -> Result<(), L2capError> {
        let (jvm, _) = BLE_ENV.get().ok_or(L2capError::BleEnvEmpty)?;
        let mut env = jvm.attach_current_thread().map_err(|_| L2capError::BleEnvEmpty)?;
        let _ = env.call_method(&self.server_socket, "close", "()V", &[])?;
        Ok(())
    }

    /// Get the PSM of the server.
    pub fn get_psm(&self) -> Result<i32, L2capError> {
        let (jvm, _) = BLE_ENV.get().ok_or(L2capError::BleEnvEmpty)?;
        let mut env = jvm.attach_current_thread().map_err(|_| L2capError::BleEnvEmpty)?;
        let psm = env.call_method(&self.server_socket, "getPsm", "()I", &[])?.i()?;
        Ok(psm)
    }
}

/// A socket to read from and write to the remote peer.
#[derive(Clone)]
pub struct L2capSocket {
    /// reference to BleFfi$BluetoothSocketInterface object in Java.
    pub socket: GlobalRef,
}

impl L2capSocket {
    /// Connect to a L2CAP server, called in a L2CAP client side only.
    pub fn connect(&self) -> Result<(), L2capError> {
        let (jvm, _) = BLE_ENV.get().ok_or(L2capError::BleEnvEmpty)?;
        let mut env = jvm.attach_current_thread().map_err(|_| L2capError::BleEnvEmpty)?;
        let success = env.call_method(&self.socket, "connect", "()Z", &[])?.z()?;
        if !success {
            return Err(L2capError::L2capFail);
        }
        Ok(())
    }
    /// Close the socket.
    pub fn close(self) -> Result<(), L2capError> {
        let (jvm, _) = BLE_ENV.get().ok_or(L2capError::BleEnvEmpty)?;
        let mut env = jvm.attach_current_thread().map_err(|_| L2capError::BleEnvEmpty)?;
        let _ = env.call_method(&self.socket, "close", "()V", &[])?;
        Ok(())
    }
}

impl Read for L2capSocket {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let (jvm, _) = BLE_ENV
            .get()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "BLE_ENV is empty"))?;
        let mut env = jvm.attach_current_thread().map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::Other, format!("JNI get_env failed: {:?}", e))
        })?;
        let j_buffer = unsafe {
            env.new_direct_byte_buffer(buf.as_mut_ptr(), buf.len()).map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("Failed to create direct byte buffer: {:?}", e),
                )
            })?
        };
        let read_bytes = env
            .call_method(&self.socket, "read", "(Ljava/nio/ByteBuffer;)I", &[(&j_buffer).into()])
            .map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    format!("JNI call read failed: {:?}", e),
                )
            })?
            .i()
            .map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("JNI get int failed: {:?}", e),
                )
            })?;
        if read_bytes == -1 {
            return Ok(0);
        }
        if read_bytes < -1 {
            return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Read failed"));
        }
        Ok(read_bytes as usize)
    }
}

impl Write for L2capSocket {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let (jvm, _) = BLE_ENV
            .get()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "BLE_ENV is empty"))?;
        let mut env = jvm.attach_current_thread().map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::Other, format!("JNI get_env failed: {:?}", e))
        })?;
        let j_array = env.byte_array_from_slice(buf).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("Failed to create byte array: {:?}", e),
            )
        })?;
        let success = env
            .call_method(&self.socket, "write", "([B)Z", &[(&j_array).into()])
            .map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    format!("JNI call write failed: {:?}", e),
                )
            })?
            .z()
            .map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("JNI get boolean failed: {:?}", e),
                )
            })?;
        if !success {
            return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Write failed"));
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let (jvm, _) = BLE_ENV
            .get()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::Other, "BLE_ENV is empty"))?;
        let mut env = jvm.get_env().map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::Other, format!("JNI get_env failed: {:?}", e))
        })?;
        let success = env
            .call_method(&self.socket, "flush", "()Z", &[])
            .map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    format!("JNI call flush failed: {:?}", e),
                )
            })?
            .z()
            .map_err(|e| {
                std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("JNI get boolean failed: {:?}", e),
                )
            })?;
        if !success {
            return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Flush failed"));
        }
        Ok(())
    }
}

/// start L2Cap server.
/// # Return:
///   return a `L2capServerHandle` when success.
///   return a `L2capError` when failed.
pub fn start_l2cap_server() -> Result<L2capServer, L2capError> {
    let (jvm, java_ffi) = BLE_ENV.get().ok_or(L2capError::BleEnvEmpty)?;
    let mut env = jvm.get_env()?;
    let j_object = env
        .call_method(
            java_ffi,
            "startL2capServer",
            "()Lcom/goog/android/nearby/bleffi/BleFfi$BluetoothServerSocketInterface;",
            &[],
        )?
        .l()?;
    if j_object.is_null() {
        return Err(L2capError::L2capFail);
    }
    let server_socket = env.new_global_ref(j_object)?;
    Ok(L2capServer { server_socket })
}

/// stop L2Cap server.
/// # Return:
///   return `Ok(())` if success.
///   return `L2capError` if failed.
pub fn stop_l2cap_server(l2cap_server: L2capServer) -> Result<(), L2capError> {
    l2cap_server.close()
}

/// create a L2Cap client socket with a Bluetooth MAC address and L2CAP PSM value.
/// # Return:
///   return `Ok(L2capSocket)` if success.
///   return `L2capError` if failed.
pub fn create_l2cap_client_socket(mac_address: &str, psm: i32) -> Result<L2capSocket, L2capError> {
    let (jvm, java_ffi) = BLE_ENV.get().ok_or(L2capError::BleEnvEmpty)?;
    let mut env = jvm.get_env()?;
    let j_mac_address = env.new_string(mac_address)?;
    let j_object = env
        .call_method(
            java_ffi,
            "createL2capClientSocket",
            "(Ljava/lang/String;I)Lcom/goog/android/nearby/bleffi/BleFfi$BluetoothSocketInterface;",
            &[(&j_mac_address).into(), psm.into()],
        )?
        .l()?;
    if j_object.is_null() {
        return Err(L2capError::L2capFail);
    }
    let socket = env.new_global_ref(j_object)?;
    Ok(L2capSocket { socket })
}
