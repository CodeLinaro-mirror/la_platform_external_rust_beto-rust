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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

use crate::types::DeviceToDeviceErrorFfi;
use log::{error, info};
use std::sync::Arc;

/// An FFI-friendly provider for retrieving raw file descriptors for sockets.
#[uniffi::export(callback_interface)]
pub trait SocketFdProviderFfi: Send + Sync {
    /// Binds a UDP socket to the specified address and returns its handle.
    fn bind_udp_socket(&self, addr: String) -> Result<u64, DeviceToDeviceErrorFfi>;
    /// Binds a UDP socket locally and connects it to a remote address, returning the handle.
    fn bind_and_connect_udp_socket(
        &self,
        local_addr: String,
        remote_addr: String,
    ) -> Result<u64, DeviceToDeviceErrorFfi>;
}

pub(super) struct SocketFdProviderAdapter {
    pub(super) provider: Box<dyn SocketFdProviderFfi>,
}

impl unified_protocol_common::NetworkIO for SocketFdProviderAdapter {
    fn bind_udp_socket(
        &self,
        addr: std::net::SocketAddr,
    ) -> Result<Arc<dyn unified_protocol_common::UdpSocket>, std::io::Error> {
        info!("SocketFdProviderAdapter: binding UDP socket to {addr}");
        let handle = self.provider.bind_udp_socket(addr.to_string()).map_err(|e| {
            error!("SocketFdProviderAdapter: bind_udp_socket failed via FFI: {e:?}");
            std::io::Error::other(format!("Invalid socket returned via FFI: {e:?}"))
        })?;
        info!("SocketFdProviderAdapter: bind_udp_socket succeeded, handle={handle}");
        // SAFETY: The FFI provider (`SocketFdProviderFfi`) guarantees that `handle` is a valid raw pointer
        // to a heap-allocated `jni::objects::GlobalRef` originally created via `Box::into_raw()`, and
        // transfers ownership of that allocation back to Rust here.
        let global_ref = unsafe { Box::from_raw(handle as *mut jni::objects::GlobalRef) };
        Ok(Arc::new(crate::android::socket_jni::UdpSocketJni::new(*global_ref)))
    }

    fn bind_and_connect(
        &self,
        local_addr: std::net::SocketAddr,
        remote_addr: std::net::SocketAddr,
    ) -> Result<Arc<dyn unified_protocol_common::UdpSocket>, std::io::Error> {
        info!("SocketFdProviderAdapter: bind_and_connect from {local_addr} to {remote_addr}");
        let handle = self
            .provider
            .bind_and_connect_udp_socket(local_addr.to_string(), remote_addr.to_string())
            .map_err(|e| {
                error!("SocketFdProviderAdapter: bind_and_connect failed via FFI: {e:?}");
                std::io::Error::other(format!("Invalid socket returned via FFI: {e:?}"))
            })?;
        info!("SocketFdProviderAdapter: bind_and_connect succeeded, handle={handle}");
        // SAFETY: The FFI provider (`SocketFdProviderFfi`) guarantees that `handle` is a valid raw pointer
        // to a heap-allocated `jni::objects::GlobalRef` originally created via `Box::into_raw()`, and
        // transfers ownership of that allocation back to Rust here.
        let global_ref = unsafe { Box::from_raw(handle as *mut jni::objects::GlobalRef) };
        Ok(Arc::new(crate::android::socket_jni::UdpSocketJni::new(*global_ref)))
    }
}
