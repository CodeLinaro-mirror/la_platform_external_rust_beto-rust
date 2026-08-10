// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::os::unix::io::RawFd;
use std::path::Path;

/// Mode for opening a file descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    /// Opens the file for reading.
    Read,
    /// Opens the file for writing.
    Write,
    /// Opens the file for reading and writing.
    ReadWrite,
    /// Opens the file for appending.
    Append,
}

/// Trait to define system-level file descriptor provider operations.
/// This trait is only used on Android where sandboxed isolated processes
/// cannot open files directly and must request file descriptors from a
/// privileged process via binder.
#[async_trait::async_trait]
pub trait RawFdProvider: Send + Sync {
    /// Opens the specified path with the given mode and returns a raw file descriptor.
    ///
    /// Ownership of the returned file descriptor is transferred to the caller.
    /// The caller is responsible for closing the file descriptor.
    async fn get_raw_fd(&self, path: &Path, mode: OpenMode) -> std::io::Result<RawFd>;
}

/// A default implementation using standard library `std::fs` calls.
#[derive(Default)]
pub struct DefaultRawFdProvider;

impl DefaultRawFdProvider {
    /// Creates a new `DefaultRawFdProvider` instance.
    pub fn new() -> Self {
        Self {}
    }
}

#[async_trait::async_trait]
impl RawFdProvider for DefaultRawFdProvider {
    async fn get_raw_fd(&self, path: &Path, mode: OpenMode) -> std::io::Result<RawFd> {
        use std::os::unix::io::IntoRawFd;
        match mode {
            OpenMode::Read => Ok(std::fs::File::open(path)?.into_raw_fd()),
            OpenMode::Write => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                Ok(std::fs::File::create(path)?.into_raw_fd())
            }
            OpenMode::ReadWrite => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                Ok(std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .open(path)?
                    .into_raw_fd())
            }
            OpenMode::Append => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                Ok(std::fs::OpenOptions::new().append(true).create(true).open(path)?.into_raw_fd())
            }
        }
    }
}
