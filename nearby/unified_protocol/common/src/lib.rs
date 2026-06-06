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
//
//
//! Common Data structs defined in unified protocol.

use async_trait::async_trait;
use std::fs::{File, OpenOptions};
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;

pub use up_adv::shared_data::FormFactor;
use uuid::Uuid;

/// Represents the human-readable name of a device.
///
/// This type handles cases where the device name might be truncated due to
/// limited space in broadcast advertisements.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceName {
    /// The name that could be truncated.
    raw: String,
    /// If the name is truncated (due to limited broadcast space).
    is_truncated: bool,
}

impl DeviceName {
    /// Creates a new `DeviceName`.
    pub fn new(raw: String, is_name_truncated: bool) -> DeviceName {
        DeviceName { raw, is_truncated: is_name_truncated }
    }

    /// Returns the raw device name string.
    pub fn raw_device_name(&self) -> &str {
        &self.raw
    }

    /// Returns `true` if the device name was truncated in the discovery advertisement.
    pub fn is_truncated(&self) -> bool {
        self.is_truncated
    }
}

/// Unique identifier for a service.
///
/// Service IDs are used to filter discovery and registration results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ServiceId(u128);

impl ServiceId {
    /// Creates a new registered `ServiceId` from a short numeric identifier.
    ///
    /// Short numeric identifiers are reserved for officially recognized services:
    /// - **0 to 63**: Reserved for core protocols and defined by the specification.
    /// - **64 to 16,383**: Assigned to services that MUST be present in the official service ID registry.
    ///
    /// For custom or unregistered services, a UUID-based `ServiceId` should be used instead.
    /// These can be created from a `Uuid` using the `From` trait.
    pub fn new(id: u16) -> Self {
        Self(id.into())
    }

    /// Creates a new `ServiceId` from a 128-bit integer.
    pub fn from_u128(id: u128) -> Self {
        Self(id)
    }

    /// Returns the ServiceId as a 128-bit integer.
    pub fn as_u128(&self) -> u128 {
        self.0
    }
}

impl From<Uuid> for ServiceId {
    fn from(value: Uuid) -> Self {
        Self(value.as_u128())
    }
}

/// Identity provider name.
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct ProviderName(pub String);

impl Default for ProviderName {
    fn default() -> Self {
        ProviderName("com.google".to_string())
    }
}

/// Defines the visibility scope of a service or device.
///
/// This determines who can discover the device when it is broadcasting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub enum VisibilityScope {
    /// Visible only to other devices owned by the same user.
    SelfScope,
    /// Visible to devices owned by family members.
    Family,
    /// Visible within a managed organizational environment.
    Organization,
    /// Visible to devices owned by contacts.
    Contacts,
    /// Visible to all nearby devices.
    Everyone,
}

/// The authentication mode for the connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthMode {
    /// Raw Public Key authentication.
    RawPublicKey {},
    /// Pre-Shared Key authentication.
    PreSharedKey {
        /// The seed used to derive the PSK and its identity hint via HKDF.
        key_seed: Vec<u8>,
    },
    /// Unauthenticated connection (still provides TLS keying material).
    Unauthenticated,
}

use std::sync::{Arc, OnceLock};

/// Interface for UDP socket operations.
#[async_trait]
pub trait UdpSocket: Send + Sync + std::fmt::Debug {
    /// Sends data to the given address.
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> io::Result<usize>;
    /// Receives data from the socket.
    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)>;
    /// Returns the local address of the socket.
    fn local_addr(&self) -> io::Result<SocketAddr>;
    /// Returns the remote peer address of the socket.
    fn peer_addr(&self) -> io::Result<SocketAddr>;
}

#[async_trait]
impl UdpSocket for tokio::net::UdpSocket {
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> io::Result<usize> {
        if self.peer_addr().is_ok() {
            self.send(buf).await
        } else {
            self.send_to(buf, target).await
        }
    }

    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        if let Ok(peer_addr) = self.peer_addr() {
            let n = self.recv(buf).await?;
            Ok((n, peer_addr))
        } else {
            self.recv_from(buf).await
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.local_addr()
    }

    fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.peer_addr()
    }
}

/// Interface for network IO operations to allow decoupling socket creation.
#[async_trait]
pub trait NetworkIO: Send + Sync {
    /// Binds a UDP socket to the specified address.
    async fn bind_udp_socket(&self, addr: SocketAddr) -> Result<Arc<dyn UdpSocket>, io::Error>;
    /// Binds a UDP socket to the local address and connects it to the remote address.
    async fn bind_and_connect(
        &self,
        local_addr: SocketAddr,
        remote_addr: SocketAddr,
    ) -> Result<Arc<dyn UdpSocket>, io::Error>;
}

/// Default implementation of NetworkIO using standard tokio network types.
pub struct DefaultNetworkIO {}

#[async_trait]
impl NetworkIO for DefaultNetworkIO {
    async fn bind_udp_socket(&self, addr: SocketAddr) -> Result<Arc<dyn UdpSocket>, io::Error> {
        let socket = tokio::net::UdpSocket::bind(addr).await?;
        Ok(Arc::new(socket))
    }

    async fn bind_and_connect(
        &self,
        local_addr: SocketAddr,
        remote_addr: SocketAddr,
    ) -> Result<Arc<dyn UdpSocket>, io::Error> {
        let socket = tokio::net::UdpSocket::bind(local_addr).await?;
        socket.connect(remote_addr).await?;
        Ok(Arc::new(socket))
    }
}

static NETWORK_IO: OnceLock<Box<dyn NetworkIO>> = OnceLock::new();

/// Sets the global NetworkIO implementation. Returns Err if already set.
pub fn set_network_io(io: Box<dyn NetworkIO>) -> Result<(), Box<dyn NetworkIO>> {
    NETWORK_IO.set(io)
}

/// Returns the global NetworkIO implementation, initializing it with DefaultNetworkIO if not set.
pub fn get_network_io() -> &'static dyn NetworkIO {
    NETWORK_IO.get_or_init(|| Box::new(DefaultNetworkIO {})).as_ref()
}

/// Modes for opening a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOpenMode {
    /// Opens the file for reading.
    Read,
    /// Opens the file for writing.
    Write,
    /// Opens the file for reading and writing.
    ReadWrite,
    /// Opens the file for appending.
    Append,
}

/// Represents a file identifier, which can be either a path or a URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileId {
    /// A local file path.
    Path(String),
    /// A URI (primarily for Android).
    Uri(String),
}

/// Interface for file IO operations to allow decoupling file access.
pub trait FileIO: Send + Sync {
    /// Opens a file at the specified path or URI with the given mode.
    fn open_file(&self, file_id: FileId, mode: FileOpenMode) -> Result<File, io::Error>;
}

/// Default implementation of FileIO using std::fs::OpenOptions.
pub struct DefaultFileIO {}

impl FileIO for DefaultFileIO {
    fn open_file(&self, file_id: FileId, mode: FileOpenMode) -> Result<File, io::Error> {
        let path = match file_id {
            FileId::Path(p) => p,
            FileId::Uri(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "DefaultFileIO does not support URIs",
                ));
            }
        };
        let mut options = OpenOptions::new();
        match mode {
            FileOpenMode::Read => {
                let _ = options.read(true);
            }
            FileOpenMode::Write => {
                let _ = options.write(true).create(true).truncate(true);
            }
            FileOpenMode::ReadWrite => {
                let _ = options.read(true).write(true).create(true);
            }
            FileOpenMode::Append => {
                let _ = options.append(true).create(true);
            }
        }
        options.open(path)
    }
}

static FILE_IO: OnceLock<Box<dyn FileIO>> = OnceLock::new();

/// Sets the global FileIO implementation. Returns Err if already set.
pub fn set_file_io(io: Box<dyn FileIO>) -> Result<(), Box<dyn FileIO>> {
    FILE_IO.set(io)
}

/// Returns the global FileIO implementation, initializing it with DefaultFileIO if not set.
pub fn get_file_io() -> &'static dyn FileIO {
    FILE_IO.get_or_init(|| Box::new(DefaultFileIO {})).as_ref()
}

static COMMON_FILE_PATHS: OnceLock<CommonFilePaths> = OnceLock::new();

/// Common file paths.
#[derive(Debug)]
pub struct CommonFilePaths {
    /// The directory to which files are downloaded.
    download_directory: PathBuf,
    /// The application's local data directory.
    local_app_data_dir: PathBuf,
}

impl CommonFilePaths {
    /// The directory to which files are downloaded.
    pub fn download_directory(&self) -> &PathBuf {
        &self.download_directory
    }

    /// The application's local data directory.
    pub fn local_app_data_dir(&self) -> &PathBuf {
        &self.local_app_data_dir
    }
}

/// Sets up the common file paths.
///
/// This must be called before any other functions in this module, and will panic if called more
/// than once.
pub fn setup_common_file_paths(download_directory: PathBuf, local_app_data_dir: PathBuf) {
    if COMMON_FILE_PATHS.set(CommonFilePaths { download_directory, local_app_data_dir }).is_err() {
        // Already set, ignore.
    }
}

/// Gets the common file paths.
///
/// Panics if `setup_common_file_paths` has not yet been called.
pub fn get_common_file_paths() -> &'static CommonFilePaths {
    #[allow(clippy::expect_used)]
    COMMON_FILE_PATHS.get().expect("Common file paths not initialized")
}
