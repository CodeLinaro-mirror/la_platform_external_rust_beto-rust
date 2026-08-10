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

use async_trait::async_trait;
use std::sync::Arc;

/// An FFI-friendly provider for retrieving and managing raw file descriptors.
#[uniffi::export(callback_interface)]
pub trait RawFdProviderFfi: Send + Sync {
    /// Opens a path with the given mode and returns a raw file descriptor (i32).
    fn get_raw_fd_from_path(&self, path: String, mode: OpenModeFfi) -> i32;
    /// Opens a URI with the given mode and returns a raw file descriptor (i32).
    fn get_raw_fd_from_uri(&self, uri: String, mode: OpenModeFfi) -> i32;
}

/// Adapter that converts the FFI-based `RawFdProviderFfi` into the Rust native `RawFdProvider` trait.
#[derive(Clone)]
pub struct FileIOAdapter {
    /// The underlying raw file descriptor provider FFI callback interface.
    pub provider: Arc<dyn RawFdProviderFfi>,
}

#[async_trait]
impl storage::raw_fd_provider::RawFdProvider for FileIOAdapter {
    async fn get_raw_fd(
        &self,
        path: &std::path::Path,
        mode: storage::raw_fd_provider::OpenMode,
    ) -> std::io::Result<i32> {
        let fd =
            self.provider.get_raw_fd_from_path(path.to_string_lossy().to_string(), mode.into());
        if fd < 0 {
            return Err(std::io::Error::other(format!(
                "Failed to open file via FFI V2 wrapper: {fd}"
            )));
        }
        Ok(fd)
    }
}

/// The FFI-friendly representation of the file open mode.
#[derive(uniffi::Enum)]
pub enum OpenModeFfi {
    /// Opens the file for reading.
    Read,
    /// Opens the file for writing.
    Write,
    /// Opens the file for reading and writing.
    ReadWrite,
    /// Opens the file for appending.
    Append,
}

impl From<storage::raw_fd_provider::OpenMode> for OpenModeFfi {
    fn from(value: storage::raw_fd_provider::OpenMode) -> Self {
        match value {
            storage::raw_fd_provider::OpenMode::Read => OpenModeFfi::Read,
            storage::raw_fd_provider::OpenMode::Write => OpenModeFfi::Write,
            storage::raw_fd_provider::OpenMode::ReadWrite => OpenModeFfi::ReadWrite,
            storage::raw_fd_provider::OpenMode::Append => OpenModeFfi::Append,
        }
    }
}

impl From<OpenModeFfi> for storage::raw_fd_provider::OpenMode {
    fn from(value: OpenModeFfi) -> Self {
        match value {
            OpenModeFfi::Read => storage::raw_fd_provider::OpenMode::Read,
            OpenModeFfi::Write => storage::raw_fd_provider::OpenMode::Write,
            OpenModeFfi::ReadWrite => storage::raw_fd_provider::OpenMode::ReadWrite,
            OpenModeFfi::Append => storage::raw_fd_provider::OpenMode::Append,
        }
    }
}

impl From<unified_protocol_common::FileOpenMode> for OpenModeFfi {
    fn from(value: unified_protocol_common::FileOpenMode) -> Self {
        match value {
            unified_protocol_common::FileOpenMode::Read => OpenModeFfi::Read,
            unified_protocol_common::FileOpenMode::Write => OpenModeFfi::Write,
            unified_protocol_common::FileOpenMode::ReadWrite => OpenModeFfi::ReadWrite,
            unified_protocol_common::FileOpenMode::Append => OpenModeFfi::Append,
        }
    }
}
impl unified_protocol_common::FileIO for FileIOAdapter {
    fn open_file(
        &self,
        file_id: unified_protocol_common::FileId,
        mode: unified_protocol_common::FileOpenMode,
    ) -> Result<std::fs::File, std::io::Error> {
        let fd = match file_id {
            unified_protocol_common::FileId::Path(p) => {
                self.provider.get_raw_fd_from_path(p, mode.into())
            }
            unified_protocol_common::FileId::Uri(u) => {
                self.provider.get_raw_fd_from_uri(u, mode.into())
            }
        };

        if fd < 0 {
            return Err(std::io::Error::other(format!("Failed to open file via FFI V2: {fd}")));
        }

        unsafe {
            use std::os::unix::io::FromRawFd;
            // Important: from_raw_fd takes ownership. Ensure the Android implementation of
            // get_raw_fd_from_* returns a file descriptor that is safe for Rust to own and close
            // (e.g., by using ParcelFileDescriptor.detachFd() on the Java side). If the Android
            // side expects to keep the FD open, this will cause a double-close bug.
            Ok(std::fs::File::from_raw_fd(fd))
        }
    }
}
