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
use std::sync::Arc;

pub use up_adv::shared_data::DeviceType;
use uuid::Uuid;

/// Authentication-related types and traits.
pub mod auth;
pub use auth::*;

/// Native batched UDP socket implementation using sendmmsg and recvmmsg.
pub mod native_batch_socket;
pub use native_batch_socket::NativeBatchUdpSocket;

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

/// Interface for UDP socket operations.
#[async_trait]
pub trait UdpSocket: Send + Sync + std::fmt::Debug {
    /// Sends data to the given address.
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> io::Result<usize>;
    /// Receives data from the socket.
    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)>;
    /// Non-blocking receive from the socket, if supported.
    fn try_recv_from(&self, _buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        Ok(None)
    }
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

    fn try_recv_from(&self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        if let Ok(peer_addr) = self.peer_addr() {
            match self.try_recv(buf) {
                Ok(n) => Ok(Some((n, peer_addr))),
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
                Err(e) => Err(e),
            }
        } else {
            match tokio::net::UdpSocket::try_recv_from(self, buf) {
                Ok((n, addr)) => Ok(Some((n, addr))),
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
                Err(e) => Err(e),
            }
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
pub trait NetworkIO: Send + Sync {
    /// Binds a UDP socket to the specified address.
    fn bind_udp_socket(&self, addr: SocketAddr) -> Result<Arc<dyn UdpSocket>, io::Error>;
    /// Binds a UDP socket to the local address and connects it to the remote address.
    fn bind_and_connect(
        &self,
        local_addr: SocketAddr,
        remote_addr: SocketAddr,
    ) -> Result<Arc<dyn UdpSocket>, io::Error>;
}

/// Default implementation of NetworkIO using standard tokio network types.
#[derive(Default)]
pub struct DefaultNetworkIO {}

impl DefaultNetworkIO {
    /// Creates a new `DefaultNetworkIO` instance.
    pub fn new() -> Self {
        Self {}
    }
}

impl NetworkIO for DefaultNetworkIO {
    fn bind_udp_socket(&self, addr: SocketAddr) -> Result<Arc<dyn UdpSocket>, io::Error> {
        let socket = NativeBatchUdpSocket::bind(addr)?;
        Ok(Arc::new(socket))
    }

    fn bind_and_connect(
        &self,
        local_addr: SocketAddr,
        remote_addr: SocketAddr,
    ) -> Result<Arc<dyn UdpSocket>, io::Error> {
        let socket = NativeBatchUdpSocket::bind_and_connect(local_addr, remote_addr)?;
        Ok(Arc::new(socket))
    }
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
#[derive(Default)]
pub struct DefaultFileIO {}

impl DefaultFileIO {
    /// Creates a new `DefaultFileIO` instance.
    pub fn new() -> Self {
        Self {}
    }
}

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

/// Common file paths.
#[derive(Debug, Clone)]
pub struct CommonFilePaths {
    /// The directory to which files are downloaded.
    download_directory: PathBuf,
    /// The application's local data directory.
    local_app_data_dir: PathBuf,
}

impl CommonFilePaths {
    /// Creates a new `CommonFilePaths` instance.
    pub fn new(download_directory: PathBuf, local_app_data_dir: PathBuf) -> Self {
        Self { download_directory, local_app_data_dir }
    }

    /// The directory to which files are downloaded.
    pub fn download_directory(&self) -> &PathBuf {
        &self.download_directory
    }

    /// The application's local data directory.
    pub fn local_app_data_dir(&self) -> &PathBuf {
        &self.local_app_data_dir
    }
}

/// A structure that holds all the IO related stuff.
#[derive(Clone)]
pub struct IOContext {
    network_io: Arc<dyn NetworkIO>,
    file_io: Arc<dyn FileIO>,
    common_file_paths: Arc<CommonFilePaths>,
}

impl std::fmt::Debug for IOContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IOContext")
            .field("common_file_paths", &self.common_file_paths)
            .finish_non_exhaustive()
    }
}

impl IOContext {
    /// Creates a new `IOContext`.
    pub fn new(
        network_io: Arc<dyn NetworkIO>,
        file_io: Arc<dyn FileIO>,
        common_file_paths: Arc<CommonFilePaths>,
    ) -> Self {
        Self { network_io, file_io, common_file_paths }
    }

    /// Returns the network IO implementation.
    pub fn network_io(&self) -> &Arc<dyn NetworkIO> {
        &self.network_io
    }

    /// Returns the file IO implementation.
    pub fn file_io(&self) -> &Arc<dyn FileIO> {
        &self.file_io
    }

    /// Returns the common file paths.
    pub fn common_file_paths(&self) -> &Arc<CommonFilePaths> {
        &self.common_file_paths
    }
}

impl Default for IOContext {
    fn default() -> Self {
        Self {
            network_io: Arc::new(DefaultNetworkIO {}),
            file_io: Arc::new(DefaultFileIO {}),
            common_file_paths: Arc::new(CommonFilePaths::new(
                PathBuf::from("/tmp"),
                PathBuf::from("/tmp"),
            )),
        }
    }
}
