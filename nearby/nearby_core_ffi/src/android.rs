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

#![allow(unsafe_code)]

//! Initializes Android runtime environment, specifically it initializes a
//! tokio runtime that all its threads are attached to the Java VM.

use crate::types::BetoCoreErrorFfi;
use crate::RUNTIME;
use android_logger::Config;
use async_trait::async_trait;
use ble::platform::android::ffi::BleFfi;
use ip_network::platform::android::ffi::NetworkFfi;
use log::{error, info, warn, LevelFilter};
use mdns::MdnsFfi;
use nearby_core::setup_common_file_paths;
use std::net::IpAddr;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tokio::runtime::Builder;
use tokio::sync::watch;
use wifi_aware::platform::android::ffi::WifiAwareFfi;
use wifi_direct::platform::android::ffi::WifiDirectFfi;
use wifi_utilities::platform::android::ffi::WifiUtilitiesFfi;

static VM: OnceLock<jni::JavaVM> = OnceLock::new();

/// Initializes the JNI environment and the Tokio runtime.
///
/// This function must be called from the JVM before any other native methods
/// are invoked. It sets up logging, stores the Java VM instance, and
/// configures a multi-threaded Tokio runtime with thread hooks to attach each
/// thread to the JVM.
///
/// # Safety
///
/// This function must be called exactly once from the JVM. It is a fatal error
/// if the Java VM cannot be retrieved or the Tokio runtime cannot be built.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_google_android_gms_nearby_betocore_NearbyCore_nativeInit(
    env: jni::JNIEnv,
    // this is the class that owns this static method. In this case, NearbyCore.
    _class: jni::objects::JClass,
) {
    android_logger::init_once(
        Config::default().with_max_level(LevelFilter::Info).with_tag("BETO_CORE_RUST"),
    );

    std::panic::set_hook(Box::new(|panic_info| {
        error!("RUST PANIC: {panic_info}");
    }));

    info!("Initializing Android Core");

    // SAFETY: It's a fatal error if we failed to get Java VM.
    #[allow(clippy::unwrap_used)]
    let vm = env.get_java_vm().unwrap();
    _ = VM.set(vm);
    // SAFETY: It's a fatal error if we failed to build Tokio Runtime.
    #[allow(clippy::unwrap_used)]
    let runtime = Builder::new_multi_thread()
        .on_thread_start(|| {
            // SAFETY: It's a fatal error if init is not called before tokio runtime is used.
            #[allow(clippy::expect_used)]
            let vm = VM.get().expect("init should be called before runtime is used");
            // SAFETY: It's a fatal error if we failed to attach current thread.
            #[allow(clippy::unwrap_used)]
            let _ = vm.attach_current_thread_permanently().unwrap();
        })
        .enable_all()
        .build()
        .unwrap();
    _ = RUNTIME.set(runtime);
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

/// An FFI-friendly provider for retrieving and managing raw file descriptors.
#[uniffi::export(callback_interface)]
#[async_trait]
pub trait RawFdProviderFfi: Send + Sync {
    /// Opens a path with the given mode and returns a raw file descriptor (i32).
    async fn get_raw_fd(&self, path: String, mode: OpenModeFfi) -> i32;
}

#[allow(dead_code)]
impl unified_protocol_common::FileIO for FileIOAdapterV2 {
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

/// Sets up the platform-specific dependencies, allowing the Rust core to
/// communicate with the platform's native APIs (e.g., Android's BLE services).
///
/// This function must be called after `nativeInit` to provide the necessary
/// implementations for platform-specific functionalities like BLE and Network. It "injects"
/// the platform-specific implementation of `BleFfi`, `NetworkFfi` and `TelemetryClient` into the
/// Rust core.
#[uniffi::export]
pub fn setup_dependencies(
    ble: Arc<dyn BleFfi>,
    mdns_api: Option<Arc<dyn MdnsFfi>>,
    network: Arc<dyn NetworkFfi>,
    wifi_direct: Arc<dyn WifiDirectFfi>,
    wifi_aware: Option<Arc<dyn WifiAwareFfi>>,
    wifi_utilities: Arc<dyn WifiUtilitiesFfi>,
    download_directory: String,
    local_app_data_dir: String,
) {
    setup_app_data_dir(local_app_data_dir, download_directory);
    ble::platform::android::setup_ble(ble);
    if let Some(mdns_api) = mdns_api {
        mdns::setup_mdns(mdns_api);
    }
    ip_network::platform::android::setup_network(network);
    wifi_direct::platform::android::setup_wifi_direct(wifi_direct);
    if let Some(wifi_aware) = wifi_aware {
        wifi_aware::platform::android::setup_wifi_aware(wifi_aware);
    }
    wifi_utilities::platform::android::setup_wifi(wifi_utilities);
    // TODO: inject the GMSCoreLogger.
    nearby_core::init_telemetry_client(None);
}

/// Initializes the storage components for BetoCore on Android.
///
/// This must be called before creating a `BetoCoreClient` to ensure
/// the correct storage implementations are available.
#[uniffi::export]
pub fn init_storage(
    db_storage: Box<dyn crate::identity_types::DatabaseStorageFfi>,
    raw_fd_provider: Box<dyn RawFdProviderFfiV2>,
) -> Result<(), BetoCoreErrorFfi> {
    use storage::PlatformStorageImpl;

    let prefs_path = storage::get_local_app_data_dir()
        .map_err(|e| BetoCoreErrorFfi::InitializationError(e.to_string()))?
        .join("preferences.json");

    let raw_fd_provider =
        Arc::new(crate::identity_adapter::RustRawFdProviderAdapter::new(raw_fd_provider));
    let prefs_storage = PlatformStorageImpl::new_with_adapter(prefs_path, raw_fd_provider);

    let creds_storage = crate::identity_adapter::RustDatabaseStorageAdapter::new(db_storage);

    let Some(runtime) = RUNTIME.get() else {
        return Err(BetoCoreErrorFfi::InitializationError(
            "Runtime not initialized. Call nativeInit first.".to_string(),
        ));
    };
    let _guard = runtime.enter();

    nearby_core::init_with_storage(prefs_storage, creds_storage)
        .map_err(|e| BetoCoreErrorFfi::InitializationError(e.to_string()))?;

    Ok(())
}

/// An FFI-friendly provider for retrieving and managing raw file descriptors.
#[uniffi::export(callback_interface)]
#[allow(dead_code)]
pub trait RawFdProviderFfiV2: Send + Sync {
    /// Opens a path with the given mode and returns a raw file descriptor (i32).
    fn get_raw_fd_from_path(&self, path: String, mode: OpenModeFfi) -> i32;
    /// Opens a URI with the given mode and returns a raw file descriptor (i32).
    fn get_raw_fd_from_uri(&self, uri: String, mode: OpenModeFfi) -> i32;
}

#[allow(dead_code)]
#[derive(Clone)]
struct FileIOAdapterV2 {
    provider: Arc<dyn RawFdProviderFfiV2>,
}

/// An FFI-friendly representation of a socket address.
#[derive(uniffi::Record, Debug, Clone, PartialEq, Eq)]
pub struct SocketAddrFfi {
    /// The IP address as a string (e.g., "192.168.1.1" or "::1")
    pub address: String,
    /// The port number
    pub port: u16,
}

/// An FFI-friendly representation of a UDP socket.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait UdpSocketFfi: Send + Sync + std::fmt::Debug {
    /// Sends data to the given address.
    async fn send_to(&self, buf: Vec<u8>, target: SocketAddrFfi) -> Result<u64, BetoCoreErrorFfi>;
    /// Receives data from the socket.
    async fn recv_from(&self, max_len: u32) -> Result<Vec<u8>, BetoCoreErrorFfi>;
    /// Returns the local address of the socket.
    fn local_addr(&self) -> Result<SocketAddrFfi, BetoCoreErrorFfi>;
    /// Returns the remote peer address of the socket.
    fn peer_addr(&self) -> Result<SocketAddrFfi, BetoCoreErrorFfi>;
}

impl TryFrom<SocketAddrFfi> for SocketAddr {
    type Error = std::io::Error;

    fn try_from(ffi: SocketAddrFfi) -> Result<Self, Self::Error> {
        let ip: IpAddr = ffi.address.parse().map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("Invalid IP address format: {e}"),
            )
        })?;
        Ok(std::net::SocketAddr::new(ip, ffi.port))
    }
}

impl From<SocketAddr> for SocketAddrFfi {
    fn from(addr: SocketAddr) -> Self {
        Self { address: addr.ip().to_string(), port: addr.port() }
    }
}

/// A wrapper for UdpSocketFfi that implements the unified_protocol_common::UdpSocket trait.
/// This allows the Rust core to use the platform-specific socket implementation provided via FFI.
#[derive(Debug)]
pub struct UdpSocketFfiWrapper {
    provider: Arc<dyn UdpSocketFfi>,
}

#[async_trait::async_trait]
impl unified_protocol_common::UdpSocket for UdpSocketFfiWrapper {
    async fn send_to(&self, buf: &[u8], target: std::net::SocketAddr) -> std::io::Result<usize> {
        let size = self
            .provider
            .send_to(buf.to_vec(), target.into())
            .await
            .map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        Ok(size as usize)
    }

    async fn recv_from(&self, buf: &mut [u8]) -> std::io::Result<(usize, std::net::SocketAddr)> {
        let res = self
            .provider
            .recv_from(buf.len() as u32)
            .await
            .map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        let len = std::cmp::min(buf.len(), res.len());
        buf[..len].copy_from_slice(&res[..len]);
        let peer_ffi =
            self.provider.peer_addr().map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        let addr: std::net::SocketAddr = peer_ffi.try_into()?;
        Ok((len, addr))
    }

    fn local_addr(&self) -> std::io::Result<std::net::SocketAddr> {
        let ffi =
            self.provider.local_addr().map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        ffi.try_into()
    }

    fn peer_addr(&self) -> std::io::Result<std::net::SocketAddr> {
        let ffi = self.provider.peer_addr().map_err(|e| std::io::Error::other(format!("{e:?}")))?;
        ffi.try_into()
    }
}

/// An FFI-friendly provider for retrieving raw file descriptors for sockets.
#[uniffi::export(callback_interface)]
pub trait SocketFdProviderFfi: Send + Sync {
    /// Binds a UDP socket to the specified address and returns its raw file descriptor.
    fn bind_udp_socket(&self, addr: String) -> Result<Arc<dyn UdpSocketFfi>, BetoCoreErrorFfi>;
    /// Binds a UDP socket locally and connects it to a remote address, returning the raw FD.
    fn bind_and_connect_udp_socket(
        &self,
        local_addr: String,
        remote_addr: String,
    ) -> Result<Arc<dyn UdpSocketFfi>, BetoCoreErrorFfi>;
}

struct SocketFdProviderAdapter {
    provider: Box<dyn SocketFdProviderFfi>,
}

#[async_trait]
impl unified_protocol_common::NetworkIO for SocketFdProviderAdapter {
    async fn bind_udp_socket(
        &self,
        addr: std::net::SocketAddr,
    ) -> Result<Arc<dyn unified_protocol_common::UdpSocket>, std::io::Error> {
        let socket = self
            .provider
            .bind_udp_socket(addr.to_string())
            .map_err(|_fd| std::io::Error::other(format!("Invalid socket returned via FFI.")))?;
        Ok(Arc::new(UdpSocketFfiWrapper { provider: socket }))
    }

    async fn bind_and_connect(
        &self,
        local_addr: std::net::SocketAddr,
        remote_addr: std::net::SocketAddr,
    ) -> Result<Arc<dyn unified_protocol_common::UdpSocket>, std::io::Error> {
        let socket = self
            .provider
            .bind_and_connect_udp_socket(local_addr.to_string(), remote_addr.to_string())
            .map_err(|_fd| std::io::Error::other(format!("Invalid socket returned via FFI.")))?;
        Ok(Arc::new(UdpSocketFfiWrapper { provider: socket }))
    }
}

/// Represents the current state of the device's screen for FFI.
#[derive(uniffi::Enum)]
pub enum ScreenStateFfi {
    /// The screen is on and unlocked.
    Unlocked,
    /// The screen is on but locked.
    Locked,
    /// The screen is off.
    Off,
}

impl From<ScreenStateFfi> for nearby_core::system_state::ScreenState {
    fn from(value: ScreenStateFfi) -> Self {
        match value {
            ScreenStateFfi::Unlocked => nearby_core::system_state::ScreenState::Unlocked,
            ScreenStateFfi::Locked => nearby_core::system_state::ScreenState::Locked,
            ScreenStateFfi::Off => nearby_core::system_state::ScreenState::Off,
        }
    }
}

/// An FFI-friendly observer for screen state changes.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait ScreenStateObserver: Send + Sync + std::fmt::Debug {
    /// Called when the screen state changes.
    /// Returns the next screen state, or None if the observer is stopped.
    async fn on_screen_state_change(&self) -> Option<ScreenStateFfi>;
}

struct AndroidSystemStateProvider {
    screen_state_receiver: watch::Receiver<nearby_core::system_state::ScreenState>,
}

impl AndroidSystemStateProvider {
    fn new(observer: Arc<dyn ScreenStateObserver>) -> Self {
        let (tx, rx) = watch::channel(nearby_core::system_state::ScreenState::Off);

        if let Some(runtime) = RUNTIME.get() {
            std::mem::drop(runtime.spawn(async move {
                while let Some(ffi_state) = observer.on_screen_state_change().await {
                    if tx.send(ffi_state.into()).is_err() {
                        warn!("ScreenStateObserver channel closed");
                        break;
                    }
                }
            }));
        }

        Self { screen_state_receiver: rx }
    }
}

impl nearby_core::system_state::SystemStateProvider for AndroidSystemStateProvider {
    fn observe_screen_state(&self) -> watch::Receiver<nearby_core::system_state::ScreenState> {
        self.screen_state_receiver.clone()
    }
}

static SERVICE_V2: OnceLock<Arc<nearby_core::service_v2::BetoCoreServiceV2>> = OnceLock::new();

/// Creates a new BetoCore client for V2.
#[uniffi::export]
pub fn create_d2d_client_v2() -> Result<Arc<crate::v2::D2DClientV2>, BetoCoreErrorFfi> {
    let deps = SERVICE_V2.get().ok_or_else(|| {
        BetoCoreErrorFfi::InitializationError("V2 dependencies not set".to_string())
    })?;

    Ok(Arc::new(crate::v2::D2DClientV2::new(deps.clone())))
}

#[derive(Clone)]
struct RawFdProviderV2Wrapper {
    provider: Arc<dyn RawFdProviderFfiV2>,
}

#[async_trait]
impl storage::raw_fd_provider::RawFdProvider for RawFdProviderV2Wrapper {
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

struct RustRawFdProviderV2Adapter {
    provider: Box<dyn storage::raw_fd_provider::RawFdProvider>,
}

#[async_trait]
impl storage::raw_fd_provider::RawFdProvider for RustRawFdProviderV2Adapter {
    async fn get_raw_fd(
        &self,
        path: &std::path::Path,
        mode: storage::raw_fd_provider::OpenMode,
    ) -> std::io::Result<i32> {
        self.provider.get_raw_fd(path, mode).await
    }
}

/// Sets up common application directory paths, like the local data directory and downloads dir.
#[uniffi::export]
pub fn setup_app_data_dir(local_app_data_dir: String, download_dir: String) {
    info!("Set Local App Data Dir to {local_app_data_dir}");
    info!("Set download_directory to {download_dir}");

    storage::set_local_app_data_dir(&local_app_data_dir);
    let download_directory = PathBuf::from(&download_dir);
    let local_app_data_dir = PathBuf::from(&local_app_data_dir);
    setup_common_file_paths(download_directory, local_app_data_dir);
}

/// Sets up the platform-specific dependencies for V2.
#[uniffi::export]
#[allow(clippy::too_many_arguments)]
pub fn setup_dependencies_v2(
    ble: Arc<dyn BleFfi>,
    mdns_api: Option<Arc<dyn MdnsFfi>>,
    network: Arc<dyn NetworkFfi>,
    wifi_direct: Arc<dyn WifiDirectFfi>,
    wifi_aware: Option<Arc<dyn WifiAwareFfi>>,
    wifi_utilities: Arc<dyn WifiUtilitiesFfi>,
    db_storage: Box<dyn crate::identity_types::DatabaseStorageFfi>,
    raw_fd_provider: Box<dyn RawFdProviderFfiV2>,
    socket_fd_provider: Box<dyn SocketFdProviderFfi>,
    screen_state_observer: Arc<dyn ScreenStateObserver>,
    download_directory: String,
    local_app_data_dir: String,
) -> Result<(), BetoCoreErrorFfi> {
    use nearby_core::service_v2::dependencies::{
        create_service_v2, IODependencies, IdentityDependencies, MediumDependencies,
        ServiceDependenciesV2,
    };
    use storage::PlatformStorageImpl;

    let Some(runtime) = RUNTIME.get() else {
        return Err(BetoCoreErrorFfi::InitializationError(
            "Runtime not initialized. Call nativeInit first.".to_string(),
        ));
    };
    let _guard = runtime.enter();

    // Initialize NetworkIO
    let network_io = Box::new(SocketFdProviderAdapter { provider: socket_fd_provider });

    // Initialize FileIO
    let raw_fd_provider_v2: Arc<dyn RawFdProviderFfiV2> = raw_fd_provider.into();
    let file_io = FileIOAdapterV2 { provider: raw_fd_provider_v2.clone() };

    let io_dependencies = IODependencies::new(
        network_io,
        Box::new(file_io.clone()),
        download_directory,
        local_app_data_dir,
    );

    let prefs_path = PathBuf::from(&io_dependencies.local_app_data_dir).join("preferences.json");

    let raw_fd_adapter = Arc::new(RustRawFdProviderV2Adapter {
        provider: Box::new(RawFdProviderV2Wrapper { provider: raw_fd_provider_v2 }),
    });

    let prefs_storage = PlatformStorageImpl::new_with_adapter(prefs_path, raw_fd_adapter);
    let creds_storage = crate::identity_adapter::RustDatabaseStorageAdapter::new(db_storage);

    let identity_dependencies = IdentityDependencies::new(prefs_storage, creds_storage);

    ble::platform::android::setup_ble(ble);
    if let Some(mdns_api) = mdns_api {
        mdns::setup_mdns(mdns_api);
    }
    ip_network::platform::android::setup_network(network);
    wifi_direct::platform::android::setup_wifi_direct(wifi_direct);
    if let Some(wifi_aware) = wifi_aware {
        wifi_aware::platform::android::setup_wifi_aware(wifi_aware);
    }
    wifi_utilities::platform::android::setup_wifi(wifi_utilities);

    let medium_dependencies = MediumDependencies::new(
        Arc::from(ble::get(std::time::Duration::from_millis(1200)).map_err(|e| {
            BetoCoreErrorFfi::InitializationError(format!("Failed to get BLE: {e:?}"))
        })?),
        mdns::get().ok().map(Arc::from),
        wifi_direct::get().ok(),
        wifi_aware::get().ok(),
        wifi_utilities::get().ok().map(Arc::from),
        ip_network::get().ok().map(Arc::from),
    );

    // SystemStateProvider using the provided observer
    let system_state_provider = Arc::new(AndroidSystemStateProvider::new(screen_state_observer));

    let service_dependencies = ServiceDependenciesV2::new(
        system_state_provider,
        medium_dependencies,
        io_dependencies,
        identity_dependencies,
    )
    .map_err(|e| BetoCoreErrorFfi::InitializationError(e.to_string()))?;

    let service = Arc::new(create_service_v2(service_dependencies));

    SERVICE_V2.set(service).map_err(|_| {
        BetoCoreErrorFfi::InitializationError("V2 dependencies already set".to_string())
    })?;

    Ok(())
}
