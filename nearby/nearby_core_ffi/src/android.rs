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

/// Module for blocking ring buffer.
pub mod blocking_ring_buffer;
pub mod body_reader;
/// Module for File I/O operations and adapters.
pub mod file_io;
mod socket_io;
mod socket_jni;

pub use crate::android::blocking_ring_buffer::BlockingRingBuffer;
pub use crate::android::file_io::{FileIOAdapter, RawFdProviderFfi};
use crate::android::socket_io::{SocketFdProviderAdapter, SocketFdProviderFfi};
use crate::api::D2DClient;
use crate::types::DeviceToDeviceErrorFfi;
use crate::RUNTIME;
use android_logger::Config;
use async_trait::async_trait;
use ble::platform::android::ffi::BleFfi;
use crypto_provider;
use crypto_provider_default;
use keystore;
use log::{error, info, warn, LevelFilter};
use mdns::MdnsFfi;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use storage::raw_fd_provider::DefaultRawFdProvider;
use storage::RawFdProvider;
use tokio::runtime::Builder;
use tokio::sync::watch;
use unified_protocol_common::{DefaultFileIO, FileIO, NetworkIO};
use wifi_aware::platform::android::ffi::WifiAwareFfi;
use wifi_direct::platform::android::ffi::WifiDirectFfi;
use wifi_utilities::platform::android::ffi::WifiUtilitiesFfi;

static VM: OnceLock<jni::JavaVM> = OnceLock::new();
pub(crate) static PLATFORM_SOCKET_ADDRESS_CLASS: OnceLock<jni::objects::GlobalRef> =
    OnceLock::new();

const TOKIO_THREAD_NAME: &str = "oxide-thread";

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
    mut env: jni::JNIEnv,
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

    if let Ok(clazz) = env.find_class("com/google/android/gms/nearby/core/PlatformSocketAddress") {
        if let Ok(global_ref) = env.new_global_ref(clazz) {
            _ = PLATFORM_SOCKET_ADDRESS_CLASS.set(global_ref);
        }
    }
    // SAFETY: It's a fatal error if we failed to build Tokio Runtime.
    #[allow(clippy::unwrap_used)]
    let runtime = Builder::new_multi_thread()
        .thread_name(TOKIO_THREAD_NAME)
        .on_thread_start(|| {
            // SAFETY: It's a fatal error if init is not called before tokio runtime is used.
            #[allow(clippy::expect_used)]
            let vm = VM.get().expect("init should be called before runtime is used");
            // SAFETY: It's a fatal error if we failed to attach current thread.
            #[allow(clippy::unwrap_used)]
            let mut env = vm.attach_current_thread_permanently().unwrap();
            // Call Java's Thread.currentThread().setName(TOKIO_THREAD_NAME)
            if let Ok(thread_class) = env.find_class("java/lang/Thread") {
                if let Ok(current_thread) = env
                    .call_static_method(thread_class, "currentThread", "()Ljava/lang/Thread;", &[])
                    .and_then(|v| v.l())
                {
                    if let Ok(name_jstr) = env.new_string(TOKIO_THREAD_NAME) {
                        let _ = env.call_method(
                            current_thread,
                            "setName",
                            "(Ljava/lang/String;)V",
                            &[jni::objects::JValue::from(&name_jstr)],
                        );
                    }
                }
            }
        })
        .enable_all()
        .build()
        .unwrap();
    _ = RUNTIME.set(runtime);
}

/// Initializes the storage components for BetoCore on Android.
///
/// This must be called before creating a `BetoCoreClient` to ensure
/// the correct storage implementations are available.
pub struct ProxyKeyStore<C: crypto_provider::CryptoProvider + Send + Sync + 'static> {
    keystore: Box<dyn KeyStoreFfi>,
    _crypto: std::marker::PhantomData<C>,
}

impl<C: crypto_provider::CryptoProvider + Send + Sync + 'static> ProxyKeyStore<C> {
    /// Creates a new `ProxyKeyStore` utilizing the provided `KeyStoreFfi` callback.
    pub fn new(keystore: Box<dyn KeyStoreFfi>) -> Self {
        Self { keystore, _crypto: std::marker::PhantomData }
    }
}

impl<C: crypto_provider::CryptoProvider + Send + Sync + 'static> keystore::KeyStore<C>
    for ProxyKeyStore<C>
{
    fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, keystore::KeyStoreError> {
        self.keystore
            .encrypt(plaintext.to_vec())
            .map_err(|e| keystore::KeyStoreError::CryptoError(e.to_string()))
    }

    fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>, keystore::KeyStoreError> {
        self.keystore
            .decrypt(ciphertext.to_vec())
            .map_err(|e| keystore::KeyStoreError::CryptoError(e.to_string()))
    }

    fn delete_key(&self) -> Result<(), keystore::KeyStoreError> {
        self.keystore.delete_key().map_err(|e| keystore::KeyStoreError::CryptoError(e.to_string()))
    }
}

/// An FFI-friendly platform keystore interface.
#[uniffi::export(callback_interface)]
pub trait KeyStoreFfi: Send + Sync {
    /// Encrypts a plaintext byte payload.
    fn encrypt(&self, plaintext: Vec<u8>) -> Result<Vec<u8>, DeviceToDeviceErrorFfi>;
    /// Decrypts a ciphertext byte payload.
    fn decrypt(&self, ciphertext: Vec<u8>) -> Result<Vec<u8>, DeviceToDeviceErrorFfi>;
    /// Deletes the default key.
    fn delete_key(&self) -> Result<(), DeviceToDeviceErrorFfi>;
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

static SERVICE: OnceLock<Arc<nearby_core::service::BetoCoreService>> = OnceLock::new();

/// Creates a new BetoCore client for V2.
#[uniffi::export]
pub fn create_d2d_client() -> Result<Arc<D2DClient>, DeviceToDeviceErrorFfi> {
    let deps = SERVICE.get().ok_or_else(|| {
        DeviceToDeviceErrorFfi::InitializationError("V2 dependencies not set".to_string())
    })?;

    Ok(Arc::new(D2DClient::new(deps.clone(), deps.clone())))
}

/// Sets up the service dependencies for BetoCore V2.
#[uniffi::export]
#[allow(clippy::too_many_arguments)]
pub fn setup_dependencies(
    ble: Arc<dyn BleFfi>,
    mdns_api: Option<Arc<dyn MdnsFfi>>,
    wifi_direct: Arc<dyn WifiDirectFfi>,
    wifi_aware: Option<Arc<dyn WifiAwareFfi>>,
    ge_ffi: Option<Arc<dyn nearby_nfc::platform::android::ffi::GestureExchangeFfi>>,
    wifi_utilities: Arc<dyn WifiUtilitiesFfi>,
    db_storage: Box<dyn crate::identity_types::DatabaseStorageFfi>,
    raw_fd_provider: Option<Box<dyn RawFdProviderFfi>>,
    socket_fd_provider: Option<Box<dyn SocketFdProviderFfi>>,
    screen_state_observer: Arc<dyn ScreenStateObserver>,
    keystore: Box<dyn KeyStoreFfi>,
    download_directory: String,
    local_app_data_dir: String,
    telemetry_client: Option<Box<dyn crate::api::TelemetryClientFfi>>,
) -> Result<(), DeviceToDeviceErrorFfi> {
    use nearby_core::service::dependencies::{
        create_service, IODependencies, IdentityDependencies, MediumDependencies,
        ServiceDependencies,
    };
    use storage::PlatformStorageImpl;

    info!("Set Local App Data Dir to {local_app_data_dir}");
    storage::set_local_app_data_dir(&local_app_data_dir);

    let Some(runtime) = RUNTIME.get() else {
        return Err(DeviceToDeviceErrorFfi::InitializationError(
            "Runtime not initialized. Call nativeInit first.".to_string(),
        ));
    };
    let _guard = runtime.enter();

    // Initialize NetworkIO
    let network_io: Box<dyn NetworkIO> = if let Some(socket_fd_provider) = socket_fd_provider {
        Box::new(SocketFdProviderAdapter { provider: socket_fd_provider })
    } else {
        Box::new(unified_protocol_common::DefaultNetworkIO::new())
    };

    // Initialize FileIO
    let (file_io, raw_fd_provider): (Box<dyn FileIO>, Box<dyn RawFdProvider>) =
        if let Some(raw_fd_provider) = raw_fd_provider {
            let raw_fd_provider: Arc<dyn RawFdProviderFfi> = Arc::from(raw_fd_provider);
            let file_io = FileIOAdapter { provider: raw_fd_provider.clone() };
            (Box::new(file_io.clone()), Box::new(file_io))
        } else {
            (Box::new(DefaultFileIO::new()), Box::new(DefaultRawFdProvider::new()))
        };

    let io_dependencies =
        IODependencies::new(network_io, file_io, download_directory, local_app_data_dir);

    let prefs_path = PathBuf::from(&io_dependencies.local_app_data_dir).join("preferences.json");

    let prefs_storage = PlatformStorageImpl::new_with_adapter(prefs_path, raw_fd_provider.into());
    let creds_storage = crate::identity_adapter::RustDatabaseStorageAdapter::new(db_storage);

    let identity_dependencies = IdentityDependencies::new(
        prefs_storage,
        creds_storage,
        ProxyKeyStore::<crypto_provider_default::CryptoProviderImpl>::new(keystore),
    );

    ble::platform::android::setup_ble(ble);
    if let Some(mdns_api) = mdns_api {
        mdns::setup_mdns(mdns_api);
    }
    wifi_direct::platform::android::setup_wifi_direct(wifi_direct);
    #[cfg(feature = "v0_3")]
    if let Some(wifi_aware) = wifi_aware {
        wifi_aware::platform::android::setup_wifi_aware(wifi_aware);
    }
    #[cfg(not(feature = "v0_3"))]
    if wifi_aware.is_some() {
        warn!("Wi-Fi Aware disabled pre v0.3")
    }
    wifi_utilities::platform::android::setup_wifi(wifi_utilities);
    let mut medium_dependencies = MediumDependencies::new(
        Arc::from(ble::get(std::time::Duration::from_millis(1200)).map_err(|e| {
            DeviceToDeviceErrorFfi::InitializationError(format!("Failed to get BLE: {e:?}"))
        })?),
        mdns::get().ok().map(Arc::from),
        wifi_direct::get().ok(),
        #[cfg(feature = "v0_3")]
        wifi_aware::get().ok(),
        #[cfg(not(feature = "v0_3"))]
        None,
        wifi_utilities::get().ok().map(Arc::from),
        None, // nfc_provider
    );

    if let Some(ge_ffi) = ge_ffi {
        let adapter = Arc::new(
            nearby_nfc::platform::android::ffi::RustGestureExchangeApiAdapter::new(ge_ffi),
        );
        medium_dependencies = medium_dependencies.with_ge_nfc_provider(adapter);
    }

    // SystemStateProvider using the provided observer
    let system_state_provider = Arc::new(AndroidSystemStateProvider::new(screen_state_observer));

    let service_dependencies = ServiceDependencies::new(
        system_state_provider,
        medium_dependencies,
        io_dependencies,
        identity_dependencies,
    )
    .map_err(|e| DeviceToDeviceErrorFfi::InitializationError(e.to_string()))?;

    if let Some(client) = telemetry_client {
        let wrapper = crate::api::TelemetryClientWrapper { ffi_client: Arc::from(client) };
        nearby_core::init_telemetry_client(Some(Box::new(wrapper)));
    } else {
        nearby_core::init_telemetry_client(None);
    }

    let service = Arc::new(create_service(service_dependencies));

    SERVICE.set(service).map_err(|_| {
        DeviceToDeviceErrorFfi::InitializationError("V2 dependencies already set".to_string())
    })?;

    Ok(())
}

fn get_system_property(key: &str) -> Option<String> {
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;

    unsafe extern "C" {
        fn __system_property_get(name: *const c_char, value: *mut c_char) -> std::os::raw::c_int;
    }

    let c_key = CString::new(key).ok()?;
    let mut value_buf: [c_char; 256] = [0; 256];
    unsafe {
        let len = __system_property_get(c_key.as_ptr(), value_buf.as_mut_ptr());
        if len > 0 {
            let safe_len = std::cmp::min(len as usize, value_buf.len() - 1);
            value_buf[safe_len] = 0;

            let c_val = CStr::from_ptr(value_buf.as_ptr());
            c_val.to_str().ok().map(|s| s.to_string())
        } else {
            None
        }
    }
}

/// Creates a global reference to a Java object. This is used to allow the Rust code to hold onto
/// a reference to a Java object without the Java VM garbage collecting it.
///
/// # Safety
///
/// This function must be called from the JVM.
///
/// # Arguments
///
/// * `env` - The JNI environment.
/// * `class` - The class that owns this static method.
/// * `obj` - The Java object to create a global reference to.
///
/// # Returns
///
/// The handle to the global reference.
///
/// # Example
///
/// ```rust
/// let global_ref = env.new_global_ref(obj).unwrap();
/// let handle = Box::into_raw(Box::new(global_ref)) as jni::sys::jlong;
/// ```
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_google_android_gms_nearby_core_JniGlobalRef_createGlobalRef(
    env: jni::JNIEnv,
    _class: jni::objects::JClass,
    obj: jni::objects::JObject,
) -> jni::sys::jlong {
    let global_ref = env.new_global_ref(obj).unwrap();
    Box::into_raw(Box::new(global_ref)) as jni::sys::jlong
}

/// Deletes a global reference to a Java object. This is used to allow the Rust code to release
/// the reference to a Java object when it is no longer needed.
///
/// # Safety
///
/// This function must be called from the JVM.
///
/// # Arguments
///
/// * `env` - The JNI environment.
/// * `class` - The class that owns this static method.
/// * `handle` - The handle to the global reference.
///
/// # Example
///
/// ```rust
/// let global_ref = env.new_global_ref(obj).unwrap();
/// let handle = Box::into_raw(Box::new(global_ref)) as jni::sys::jlong;
/// env.delete_global_ref(handle);
/// ```
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_google_android_gms_nearby_core_JniGlobalRef_deleteGlobalRef(
    _env: jni::JNIEnv,
    _class: jni::objects::JClass,
    handle: jni::sys::jlong,
) {
    if handle != 0 {
        // SAFETY: The caller across the JNI boundary guarantees that `handle` is a valid pointer
        // to a `GlobalRef` originally created by `createGlobalRef` (via `Box::into_raw`),
        // and that `deleteGlobalRef` is called at most once per handle (preventing double-frees).
        let _ = unsafe { Box::from_raw(handle as *mut jni::objects::GlobalRef) };
    }
}
