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

#[cfg(target_os = "android")]
use crate::android::RawFdProviderFfi;
use crate::identity_types::{
    DatabaseStorageFfi, DiscoveryCredentialFfi, IdentityProviderEventSenderFfi,
    IdentityProviderFfi, IdentityUpdateHandleFfi,
};
use crate::types::VisibilityScopeFfi;
use async_trait::async_trait;
use identity_provider::api::{IdentityProvider, IdentityProviderError, IdentityProviderEvent};
use nearby_core::VisibilityScope;
use std::collections::HashMap;
use std::sync::Arc;
use storage::{DatabaseStorage, StorageError};
use tokio::sync::{mpsc, oneshot};

/// Adapter to wrap a foreign implementation of `IdentityProviderFfi` and expose it as a Rust `IdentityProvider`.
pub struct RustIdentityProviderAdapter {
    ffi_provider: Box<dyn IdentityProviderFfi>,
}

impl RustIdentityProviderAdapter {
    /// Creates a new adapter.
    pub fn new(ffi_provider: Box<dyn IdentityProviderFfi>) -> Self {
        Self { ffi_provider }
    }
}

#[async_trait]
impl IdentityProvider for RustIdentityProviderAdapter {
    async fn on_provider_registered(&mut self, event_sender: mpsc::Sender<IdentityProviderEvent>) {
        let sender_ffi = Arc::new(IdentityProviderEventSenderFfi { sender: event_sender });
        self.ffi_provider.on_provider_registered(sender_ffi);
    }

    fn sign(&self, credential_id: i64, data: &[u8]) -> Result<Vec<u8>, IdentityProviderError> {
        self.ffi_provider
            .sign(credential_id, data.to_vec())
            .map_err(|_| IdentityProviderError::SignFailure)
    }

    async fn update_local_discovery_credentials(
        &self,
        local_discovery_credentials: HashMap<
            VisibilityScope,
            Vec<credential_proto::proto::DiscoveryCredential>,
        >,
    ) -> Result<Vec<credential_proto::proto::DiscoveryCredential>, IdentityProviderError> {
        let mut list_ffi = Vec::new();
        for (scope, creds) in local_discovery_credentials {
            let scope_ffi: VisibilityScopeFfi = scope.into();
            let creds_ffi: Vec<DiscoveryCredentialFfi> = creds
                .into_iter()
                .filter_map(|c| match c.try_into() {
                    Ok(creds_ffi) => Some(creds_ffi),
                    Err(err) => {
                        log::error!(
                            "Filtering out DiscoveryCredential due to mapping error: {err:?}",
                        );
                        None
                    }
                })
                .collect();
            list_ffi.push(crate::identity_types::LocalDiscoveryCredentialSetFfi {
                scope: scope_ffi,
                credentials: creds_ffi,
            });
        }
        let (tx, rx) = oneshot::channel();
        let handle = Arc::new(IdentityUpdateHandleFfi { tx: std::sync::Mutex::new(Some(tx)) });
        self.ffi_provider.update_local_discovery_credentials(list_ffi, handle);

        rx.await.map_err(|_| IdentityProviderError::UpdateFailure)?
    }
}

/// Adapter to wrap a foreign implementation of `RawFdProviderFfi` and expose it as a Rust `RawFdProvider`.
#[cfg(target_os = "android")]
#[allow(dead_code)]
pub(crate) struct RustRawFdProviderAdapter {
    ffi_utils: Box<dyn RawFdProviderFfi>,
}

#[cfg(target_os = "android")]
#[allow(dead_code)]
impl RustRawFdProviderAdapter {
    pub(crate) fn new(ffi_utils: Box<dyn RawFdProviderFfi>) -> Self {
        Self { ffi_utils }
    }
}

#[cfg(target_os = "android")]
#[async_trait]
impl storage::raw_fd_provider::RawFdProvider for RustRawFdProviderAdapter {
    async fn get_raw_fd(
        &self,
        path: &std::path::Path,
        mode: storage::raw_fd_provider::OpenMode,
    ) -> std::io::Result<std::os::unix::io::RawFd> {
        let path_str = path
            .to_str()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid path"))?;
        let fd = self.ffi_utils.get_raw_fd_from_path(path_str.to_string(), mode.into());
        if fd < 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("Failed to open file for {:?}: {}", mode, path.display()),
            ));
        }
        Ok(fd)
    }
}

/// Adapter to wrap a foreign implementation of `DatabaseStorageFfi` and expose it as a Rust `DatabaseStorage`.
pub struct RustDatabaseStorageAdapter {
    ffi_storage: Box<dyn DatabaseStorageFfi>,
}

impl RustDatabaseStorageAdapter {
    /// Creates a new adapter.
    pub fn new(ffi_storage: Box<dyn DatabaseStorageFfi>) -> Self {
        Self { ffi_storage }
    }
}

impl DatabaseStorage for RustDatabaseStorageAdapter {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.ffi_storage
            .get(key.to_string())
            .map_err(|e| StorageError::DatabaseStorageError(format!("FFI Error: {e:?}")))
    }

    fn get_by_prefix(&self, key_prefix: &str) -> Result<Vec<(String, Vec<u8>)>, StorageError> {
        let entries = self
            .ffi_storage
            .get_by_prefix(key_prefix.to_string())
            .map_err(|e| StorageError::DatabaseStorageError(format!("FFI Error: {e:?}")))?;
        Ok(entries.into_iter().map(|ffi_entry| (ffi_entry.key, ffi_entry.value)).collect())
    }

    fn insert(&self, key: &str, value: Vec<u8>) -> Result<(), StorageError> {
        self.ffi_storage
            .insert(key.to_string(), value)
            .map_err(|e| StorageError::DatabaseStorageError(format!("FFI Error: {e:?}")))
    }

    fn remove(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.ffi_storage
            .remove(key.to_string())
            .map_err(|e| StorageError::DatabaseStorageError(format!("FFI Error: {e:?}")))
    }
}
