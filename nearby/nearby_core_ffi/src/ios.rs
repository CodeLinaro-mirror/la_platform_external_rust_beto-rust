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

use crate::api::D2DClient;
use crate::types::DeviceToDeviceErrorFfi;
use crate::RUNTIME;
use log::info;
use nearby_core::service::dependencies::{
    create_service, IODependencies, IdentityDependencies, MediumDependencies, ServiceDependencies,
};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tokio::runtime::Builder;
use tokio::sync::watch;

/// Initializes Beto Core for iOS or MacOS
///
/// SAFETY: The name should be unique enough.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn beto_core_api_init() {
    // Set fallback logger if no logger is set yet (fails silently if already set by app)
    _ = env_logger::try_init();
    if RUNTIME.get().is_some() {
        return;
    }
    #[allow(clippy::unwrap_used)]
    let runtime = Builder::new_multi_thread().enable_all().build().unwrap();
    _ = RUNTIME.set(runtime);
    nearby_core::init_telemetry_client(None);
}

struct IosSystemStateProvider {
    screen_state_receiver: watch::Receiver<nearby_core::system_state::ScreenState>,
}

impl IosSystemStateProvider {
    fn new() -> Self {
        let (_, rx) = watch::channel(nearby_core::system_state::ScreenState::Unlocked);
        Self { screen_state_receiver: rx }
    }
}

impl nearby_core::system_state::SystemStateProvider for IosSystemStateProvider {
    fn observe_screen_state(&self) -> watch::Receiver<nearby_core::system_state::ScreenState> {
        self.screen_state_receiver.clone()
    }
}

static SERVICE_V2: OnceLock<Arc<nearby_core::service::BetoCoreService>> = OnceLock::new();
static INIT_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Creates a new BetoCore client for V2 on Apple platforms.
#[uniffi::export]
pub fn create_d2d_client_v2(
    download_path: String,
    local_app_data_dir: String,
) -> Result<Arc<D2DClient>, DeviceToDeviceErrorFfi> {
    let Some(runtime) = RUNTIME.get() else {
        return Err(DeviceToDeviceErrorFfi::InitializationError(
            "Runtime not initialized. Call beto_core_api_init first.".to_string(),
        ));
    };
    let _guard = runtime.enter();

    if let Some(service) = SERVICE_V2.get() {
        return Ok(Arc::new(D2DClient::new(service.clone(), service.clone())));
    }
    let _lock = INIT_MUTEX
        .lock()
        .map_err(|_| DeviceToDeviceErrorFfi::InitializationError("Lock failed".into()))?;
    if let Some(service) = SERVICE_V2.get() {
        return Ok(Arc::new(D2DClient::new(service.clone(), service.clone())));
    }

    info!("Initializing SERVICE_V2 for Apple platforms");

    // Initialize NetworkIO
    let network_io = Box::new(unified_protocol_common::DefaultNetworkIO {});

    // Initialize FileIO
    let file_io = Box::new(unified_protocol_common::DefaultFileIO {});

    let io_dependencies =
        IODependencies::new(network_io, file_io, download_path, local_app_data_dir.clone());

    let prefs_path = PathBuf::from(&local_app_data_dir).join("preferences.json");
    let prefs_storage = storage::get_store(prefs_path);
    let creds_path = PathBuf::from(&local_app_data_dir).join("credentials.db");
    let creds_storage = storage::get_sqlite_database(creds_path).map_err(|e| {
        DeviceToDeviceErrorFfi::InitializationError(format!("Failed to create creds DB: {e:?}"))
    })?;

    let identity_dependencies = IdentityDependencies::new(
        prefs_storage,
        creds_storage,
        keystore::DefaultKeyStoreImpl::<crypto_provider_default::CryptoProviderImpl>::default(),
    );

    // Increase BLE initialization timeout to DEFAULT_BLE_REQUEST_TIMEOUT (1200ms) to prevent
    // CBPeripheralManager start_advertise timeouts on physical iOS hardware.
    let ble_api = ble::get(ble::api::DEFAULT_BLE_REQUEST_TIMEOUT).map_err(|e| {
        DeviceToDeviceErrorFfi::InitializationError(format!("Failed to get BLE: {e:?}"))
    })?;

    let medium_dependencies = MediumDependencies::new(
        Arc::from(ble_api),
        None, // iOS demo app discovery only scans on Unified Protocol (BLE), not mDNS
        None,
        None,
        None,
        None,
    );

    let system_state_provider = Arc::new(IosSystemStateProvider::new());

    let service_dependencies = ServiceDependencies::new(
        system_state_provider,
        medium_dependencies,
        io_dependencies,
        identity_dependencies,
    )
    .map_err(|e| DeviceToDeviceErrorFfi::InitializationError(e.to_string()))?;

    let service = Arc::new(create_service(service_dependencies));
    let _ = SERVICE_V2.set(service.clone());

    Ok(Arc::new(D2DClient::new(service.clone(), service.clone())))
}
