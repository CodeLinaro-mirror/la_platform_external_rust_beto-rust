// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! In-memory simulated device harness for nearby_core.

use crate::virtual_nfc::{VirtualNfcApi, VirtualNfcHub};
use ble::virtual_ble::VirtualBleApi;
use mdns::virtual_mdns::VirtualMdnsApi;
use nearby_core::service::dependencies::{IdentityDependencies, ServiceDependencies};
use nearby_core::service::BetoCoreService;
use nearby_core::{DeviceToDeviceInteractionClient, IdentityManagerClient};
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tempfile::TempDir;
use unified_protocol_common::{NetworkIO, UdpSocket};
use unified_protocol_common_virtual_network::{VirtualNetworkIO, VirtualNetworkRouting};
use wifi_aware::virtual_aware::VirtualWifiAwareMedium;
use wifi_direct::virtual_wfd::VirtualWifiDirectMedium;
use wifi_utilities::virtual_wifi::VirtualWifiUtilitiesApi;

static NEXT_DEVICE_ID: AtomicU64 = AtomicU64::new(1);

/// A simulated physical device that integrates and coordinates mock physical mediums
/// and a local instance of the BetoCoreService.
pub struct DeviceSimulator {
    ble: Arc<VirtualBleApi>,
    mdns: Arc<VirtualMdnsApi>,
    wifi_utilities: Arc<VirtualWifiUtilitiesApi>,
    wifi_aware: Option<Arc<VirtualWifiAwareMedium>>,
    wifi_direct: Option<Arc<VirtualWifiDirectMedium>>,
    nfc_api: Arc<std::sync::Mutex<Option<Arc<VirtualNfcApi>>>>,
    service: Option<Arc<BetoCoreService>>,
    temp_dir: TempDir,
    runtime: Option<Arc<tokio::runtime::Runtime>>,
    device_id: u64,
    mdns_routing: Arc<std::sync::Mutex<Option<Arc<VirtualNetworkRouting>>>>,
    wifi_direct_routing: Arc<std::sync::Mutex<Option<Arc<VirtualNetworkRouting>>>>,
    wifi_aware_routing: Arc<std::sync::Mutex<Option<Arc<VirtualNetworkRouting>>>>,
}

/// Configuration options for the `DeviceSimulator`.
#[derive(Debug, Clone, Copy)]
pub struct SimulatorConfig {
    pub supports_wfd: bool,
    pub supports_aware: bool,
    pub support_extended_adv: bool,
}

impl Default for SimulatorConfig {
    fn default() -> Self {
        Self { supports_wfd: true, supports_aware: true, support_extended_adv: true }
    }
}

impl DeviceSimulator {
    /// Creates a new `DeviceSimulator` instance with a unique monotonic device ID using the given configuration.
    pub fn new(config: SimulatorConfig) -> Self {
        let device_id = NEXT_DEVICE_ID.fetch_add(1, Ordering::SeqCst);
        let ble = Arc::new(VirtualBleApi::new(device_id, 5, config.support_extended_adv, true));
        let mdns = Arc::new(VirtualMdnsApi::new());
        let wifi_utilities = Arc::new(VirtualWifiUtilitiesApi::new());

        wifi_utilities.set_wifi_enabled(true);
        wifi_utilities.set_p2p_supported(config.supports_wfd);
        wifi_utilities.set_aware_supported(config.supports_aware);

        let wifi_aware = if config.supports_aware {
            Some(Arc::new(VirtualWifiAwareMedium::new(device_id)))
        } else {
            None
        };

        let wifi_direct = if config.supports_wfd {
            Some(Arc::new(VirtualWifiDirectMedium::new(device_id)))
        } else {
            None
        };

        let temp_dir = TempDir::new().expect("Failed to create temporary directory");

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();

        let rt = Arc::new(runtime);

        Self {
            ble,
            mdns,
            wifi_utilities,
            wifi_aware,
            wifi_direct,
            nfc_api: Arc::new(std::sync::Mutex::new(None)),
            service: None,
            temp_dir,
            runtime: Some(rt.clone()),
            device_id,
            mdns_routing: Arc::new(std::sync::Mutex::new(None)),
            wifi_direct_routing: Arc::new(std::sync::Mutex::new(None)),
            wifi_aware_routing: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    /// Links this device simulator to a VirtualNfcHub.
    pub fn set_nfc_hub(&self, hub: Arc<VirtualNfcHub>) {
        let api = Arc::new(VirtualNfcApi::new(self.device_id, hub));
        *self.nfc_api.lock().unwrap() = Some(api);
    }

    /// Sets the active virtual network routings for this device simulator.
    pub fn set_routings(
        &self,
        mdns_routing: Arc<VirtualNetworkRouting>,
        wifi_direct_routing: Option<Arc<VirtualNetworkRouting>>,
        wifi_aware_routing: Option<Arc<VirtualNetworkRouting>>,
    ) {
        *self.mdns_routing.lock().unwrap() = Some(mdns_routing);
        *self.wifi_direct_routing.lock().unwrap() = wifi_direct_routing;
        *self.wifi_aware_routing.lock().unwrap() = wifi_aware_routing;
    }

    /// Lazily initializes and returns the Device-to-Device interaction client.
    pub fn get_d2d_client(&mut self) -> Arc<dyn DeviceToDeviceInteractionClient> {
        if self.service.is_none() {
            let _guard = self.runtime.as_ref().unwrap().enter();
            let dependencies = self.create_service_dependencies();
            self.service =
                Some(Arc::new(nearby_core::service::dependencies::create_service(dependencies)));
        }
        let service = self.service.as_ref().unwrap().clone();
        service as Arc<dyn DeviceToDeviceInteractionClient>
    }

    /// Lazily initializes and returns the Identity Manager client.
    pub fn get_identity_manager_client(&mut self) -> Arc<dyn IdentityManagerClient> {
        if self.service.is_none() {
            let _guard = self.runtime.as_ref().unwrap().enter();
            let dependencies = self.create_service_dependencies();
            self.service =
                Some(Arc::new(nearby_core::service::dependencies::create_service(dependencies)));
        }
        self.service.as_ref().unwrap().clone() as Arc<dyn IdentityManagerClient>
    }

    /// Exposes the tokio runtime instance of this simulator.
    pub fn runtime(&self) -> Arc<tokio::runtime::Runtime> {
        self.runtime.as_ref().unwrap().clone()
    }

    /// Returns the unique device identifier of this simulator.
    pub fn device_id(&self) -> u64 {
        self.device_id
    }

    /// Exposes the virtual BLE API instance of this simulator.
    pub fn ble(&self) -> Arc<VirtualBleApi> {
        self.ble.clone()
    }

    /// Exposes the virtual mDNS API instance of this simulator.
    pub fn mdns(&self) -> Arc<VirtualMdnsApi> {
        self.mdns.clone()
    }

    /// Exposes the virtual Wi-Fi Utilities API instance of this simulator.
    pub fn wifi_utilities(&self) -> Arc<VirtualWifiUtilitiesApi> {
        self.wifi_utilities.clone()
    }

    /// Exposes the virtual Wi-Fi Aware API instance of this simulator, if supported.
    pub fn wifi_aware(&self) -> Option<Arc<VirtualWifiAwareMedium>> {
        self.wifi_aware.clone()
    }

    /// Exposes the virtual Wi-Fi Direct API instance of this simulator, if supported.
    pub fn wifi_direct(&self) -> Option<Arc<VirtualWifiDirectMedium>> {
        self.wifi_direct.clone()
    }

    fn create_service_dependencies(&self) -> ServiceDependencies {
        let (_screen_state_tx, screen_state_rx) =
            tokio::sync::watch::channel(nearby_core::system_state::ScreenState::Unlocked);

        let system_state_provider = Arc::new(FakeSystemStateProvider { screen_state_rx });

        let ble_api: Arc<dyn ble::api::BleApi> = self.ble.clone();
        let mdns_api: Option<Arc<dyn mdns::api::MdnsApi>> = Some(self.mdns.clone());
        let wifi_direct_api = self.wifi_direct.clone().map(|wfd| {
            Arc::new(tokio::sync::Mutex::new((*wfd).clone()))
                as Arc<tokio::sync::Mutex<dyn wifi_direct::WifiDirectMedium>>
        });
        let wifi_aware_api = self.wifi_aware.clone().map(|aware| {
            Arc::new(tokio::sync::Mutex::new((*aware).clone()))
                as Arc<tokio::sync::Mutex<dyn wifi_aware::WifiAwareMedium>>
        });
        let wifi_utilities_api: Option<Arc<dyn wifi_utilities::WifiMediumUtilities>> =
            Some(self.wifi_utilities.clone());

        let nfc_provider: Option<Arc<dyn nearby_core::medium::nfc::NfcProvider>> =
            self.nfc_api.lock().unwrap().as_ref().map(|api| {
                Arc::new(nearby_core::medium::native_nfc_provider::NativeNfcProvider::new(
                    api.clone(),
                )) as Arc<dyn nearby_core::medium::nfc::NfcProvider>
            });

        let medium_dependencies = nearby_core::service::dependencies::MediumDependencies::new(
            ble_api,
            mdns_api,
            wifi_direct_api,
            wifi_aware_api,
            wifi_utilities_api,
            nfc_provider,
        );

        let mdns_routing = self.mdns_routing.lock().unwrap().clone().expect(
            "Device must be registered in environment before creating service dependencies",
        );
        let wifi_direct_routing = self.wifi_direct_routing.lock().unwrap().clone();
        let wifi_aware_routing = self.wifi_aware_routing.lock().unwrap().clone();
        let network_io = Box::new(DeviceNetworkIO {
            device_id: self.device_id,
            mdns_routing,
            wifi_direct_routing,
            wifi_aware_routing,
        });
        let file_io = Box::new(unified_protocol_common::DefaultFileIO {});
        let temp_path = self.temp_dir.path();
        let download_directory = temp_path.join("downloads").to_string_lossy().into_owned();
        let local_app_data_dir = temp_path.join("local_app_data").to_string_lossy().into_owned();
        std::fs::create_dir_all(&download_directory).unwrap();
        std::fs::create_dir_all(&local_app_data_dir).unwrap();

        let io_dependencies = nearby_core::service::dependencies::IODependencies::new(
            network_io,
            file_io,
            download_directory,
            local_app_data_dir.clone(),
        );

        let prefs_path = std::path::PathBuf::from(&local_app_data_dir).join("preferences.json");
        let prefs_storage = storage::PlatformStorageImpl::new(prefs_path);

        let db_path = std::path::PathBuf::from(&local_app_data_dir).join("credentials.db");
        let creds_storage = storage::PlatformDatabaseImpl::new(db_path).unwrap();

        let keystore =
            keystore::DefaultKeyStoreImpl::<crypto_provider_default::CryptoProviderImpl>::default();

        let identity_dependencies =
            IdentityDependencies::new(prefs_storage, creds_storage, keystore);

        ServiceDependencies::new(
            system_state_provider,
            medium_dependencies,
            io_dependencies,
            identity_dependencies,
        )
        .expect("Failed to create ServiceDependencies")
    }
}

struct FakeSystemStateProvider {
    screen_state_rx: tokio::sync::watch::Receiver<nearby_core::system_state::ScreenState>,
}

impl nearby_core::system_state::SystemStateProvider for FakeSystemStateProvider {
    fn observe_screen_state(
        &self,
    ) -> tokio::sync::watch::Receiver<nearby_core::system_state::ScreenState> {
        self.screen_state_rx.clone()
    }
}

impl Drop for DeviceSimulator {
    fn drop(&mut self) {
        if let Some(rt) = self.runtime.take() {
            if tokio::runtime::Handle::try_current().is_ok() {
                let _task = tokio::task::spawn_blocking(move || {
                    drop(rt);
                });
            } else {
                drop(rt);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct DeviceNetworkIO {
    device_id: u64,
    mdns_routing: Arc<VirtualNetworkRouting>,
    wifi_direct_routing: Option<Arc<VirtualNetworkRouting>>,
    wifi_aware_routing: Option<Arc<VirtualNetworkRouting>>,
}

impl NetworkIO for DeviceNetworkIO {
    fn bind_udp_socket(&self, addr: SocketAddr) -> Result<Arc<dyn UdpSocket>, io::Error> {
        if !addr.ip().is_unspecified() {
            if self.mdns_routing.allocated_ips.lock().unwrap().contains_key(&addr.ip()) {
                return VirtualNetworkIO::new(self.mdns_routing.clone(), self.device_id)
                    .bind_udp_socket(addr);
            }
            if let Some(wfd) = &self.wifi_direct_routing {
                if wfd.allocated_ips.lock().unwrap().contains_key(&addr.ip()) {
                    return VirtualNetworkIO::new(wfd.clone(), self.device_id)
                        .bind_udp_socket(addr);
                }
            }
            if let Some(aware) = &self.wifi_aware_routing {
                if aware.allocated_ips.lock().unwrap().contains_key(&addr.ip()) {
                    return VirtualNetworkIO::new(aware.clone(), self.device_id)
                        .bind_udp_socket(addr);
                }
            }
            return Err(io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                "IP address not allocated to any virtual interface",
            ));
        }
        VirtualNetworkIO::new(self.mdns_routing.clone(), self.device_id).bind_udp_socket(addr)
    }

    fn bind_and_connect(
        &self,
        local_addr: SocketAddr,
        remote_addr: SocketAddr,
    ) -> Result<Arc<dyn UdpSocket>, io::Error> {
        if !local_addr.ip().is_unspecified() {
            if self.mdns_routing.allocated_ips.lock().unwrap().contains_key(&local_addr.ip()) {
                return VirtualNetworkIO::new(self.mdns_routing.clone(), self.device_id)
                    .bind_and_connect(local_addr, remote_addr);
            }
            if let Some(wfd) = &self.wifi_direct_routing {
                if wfd.allocated_ips.lock().unwrap().contains_key(&local_addr.ip()) {
                    return VirtualNetworkIO::new(wfd.clone(), self.device_id)
                        .bind_and_connect(local_addr, remote_addr);
                }
            }
            if let Some(aware) = &self.wifi_aware_routing {
                if aware.allocated_ips.lock().unwrap().contains_key(&local_addr.ip()) {
                    return VirtualNetworkIO::new(aware.clone(), self.device_id)
                        .bind_and_connect(local_addr, remote_addr);
                }
            }
            return Err(io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                "Local IP address not allocated to any virtual interface",
            ));
        }

        if self.mdns_routing.allocated_ips.lock().unwrap().contains_key(&remote_addr.ip()) {
            return VirtualNetworkIO::new(self.mdns_routing.clone(), self.device_id)
                .bind_and_connect(local_addr, remote_addr);
        }
        if let Some(wfd) = &self.wifi_direct_routing {
            if wfd.allocated_ips.lock().unwrap().contains_key(&remote_addr.ip()) {
                return VirtualNetworkIO::new(wfd.clone(), self.device_id)
                    .bind_and_connect(local_addr, remote_addr);
            }
        }
        if let Some(aware) = &self.wifi_aware_routing {
            if aware.allocated_ips.lock().unwrap().contains_key(&remote_addr.ip()) {
                return VirtualNetworkIO::new(aware.clone(), self.device_id)
                    .bind_and_connect(local_addr, remote_addr);
            }
        }

        VirtualNetworkIO::new(self.mdns_routing.clone(), self.device_id)
            .bind_and_connect(local_addr, remote_addr)
    }
}
