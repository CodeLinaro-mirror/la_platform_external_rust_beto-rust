// Copyright 2026 Google LLC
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

use crate::discovery::engine::{DiscoveryEngineImpl, DiscoveryEngineStateManagerImpl};
use crate::discovery::manager::DiscoveryManagerImpl;
use crate::discovery::{DeviceUniqueId, DiscoveredDeviceInfo, DiscoveryEngine};
use crate::medium::{nfc::NfcProvider, MediumManager, MediumManagerImpl};
use crate::service::BetoCoreService;
use crate::service_registration::cache::{RecentServiceIdsCache, ServiceIdCache};
use crate::service_registration::engine::BroadcastEngineV2Impl;
use crate::service_registration::manager::ServiceRegistrationManagerImpl;
use crate::service_registration::state_manager::StateManagerV2;
use crate::session::create_session_manager;
use crate::system_state::SystemStateProvider;
use crate::BetoCoreError;
use ble::api::BleApi;
use crypto_provider_default::CryptoProviderImpl;
use identity_codec::api::Codec;
use identity_manager::api::{Authentication, IdentityManager};
use log::{info, warn};
use mdns::api::MdnsApi;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch::{Receiver, Sender};
use tokio::sync::{watch, Mutex as AsyncMutex};
use unified_protocol_common::{CommonFilePaths, FileIO, IOContext, NetworkIO};
use wifi_aware::WifiAwareMedium;
use wifi_direct::WifiDirectMedium;
use wifi_utilities::WifiMediumUtilities;

/// Dependencies required to initialize a BetoCoreService V2.
pub struct ServiceDependencies {
    /// Provider for system state information.
    pub system_state_provider: Arc<dyn SystemStateProvider>,
    /// Dependencies for physical mediums.
    pub medium_dependencies: MediumDependencies,
    /// Codec for V2 identity operations.
    pub codec: Arc<dyn Codec>,

    /// Identity manager for V2 operations.
    pub identity_manager: Arc<dyn IdentityManager>,
    /// Authenticator for TLS handshake.
    pub identity_authenticator: Arc<dyn Authentication>,
    /// Persistent LRU cache tracking recent Service IDs.
    pub cache: Arc<dyn ServiceIdCache>,
    /// Context for IO operations.
    pub io_context: IOContext,
}

impl ServiceDependencies {
    /// Create a new ServiceDependenciesV2.
    pub fn new<
        P: storage::PreferenceKeyValueStorage + 'static,
        D: storage::DatabaseStorage + 'static,
        K: keystore::KeyStore<CryptoProviderImpl> + 'static,
    >(
        system_state_provider: Arc<dyn SystemStateProvider>,
        medium_dependencies: MediumDependencies,
        io_dependencies: IODependencies,
        identity_dependencies: IdentityDependencies<P, D, K>,
    ) -> Result<Self, BetoCoreError> {
        let download_directory = PathBuf::from(&io_dependencies.download_directory);
        let local_app_data_dir = PathBuf::from(&io_dependencies.local_app_data_dir);

        let network_io: Arc<dyn NetworkIO> = Arc::from(io_dependencies.network_io);
        let file_io: Arc<dyn FileIO> = Arc::from(io_dependencies.file_io);
        let common_file_paths =
            Arc::new(CommonFilePaths::new(download_directory, local_app_data_dir));
        let io_context = IOContext::new(network_io, file_io, common_file_paths);

        let identity_manager_impl = Arc::new(
            identity_manager::get_identity_manager_with_storage::<CryptoProviderImpl, _, _, _>(
                identity_dependencies.preferences_storage,
                identity_dependencies.credentials_storage,
                identity_dependencies.keystore,
            )
            .map_err(|e| BetoCoreError::InitializationError(format!("{e:?}")))?,
        );
        let identity_manager: Arc<dyn IdentityManager> = identity_manager_impl.clone();
        let identity_authenticator: Arc<dyn Authentication> = identity_manager_impl;
        let codec: Arc<dyn Codec> =
            Arc::new(identity_codec::get_codec::<CryptoProviderImpl>(identity_manager.clone()));

        let cache: Arc<dyn ServiceIdCache> = Arc::new(RecentServiceIdsCache::default());
        Ok(Self {
            system_state_provider,
            medium_dependencies,
            codec,
            identity_manager,
            identity_authenticator,
            cache,
            io_context,
        })
    }
    /// Create a new ServiceDependenciesV2 for testing without initializing global IO.
    #[cfg(any(test, feature = "test-utils"))]
    pub fn new_for_testing(
        system_state_provider: Arc<dyn SystemStateProvider>,
        medium_dependencies: MediumDependencies,
        codec: Arc<dyn Codec>,

        identity_manager: Arc<dyn IdentityManager>,
        identity_authenticator: Arc<dyn Authentication>,
        io_context: IOContext,
    ) -> Self {
        Self {
            system_state_provider,
            medium_dependencies,
            codec,
            identity_manager,
            identity_authenticator,
            cache: Arc::new(RecentServiceIdsCache::default()),
            io_context,
        }
    }
}

/// Dependencies for identity management.
pub struct IdentityDependencies<
    P: storage::PreferenceKeyValueStorage + 'static,
    D: storage::DatabaseStorage + 'static,
    K: keystore::KeyStore<crypto_provider_default::CryptoProviderImpl> + 'static,
> {
    /// Storage for preferences.
    pub preferences_storage: P,
    /// Storage for credentials.
    pub credentials_storage: D,
    /// Injected keystore.
    pub keystore: K,
}

impl<
        P: storage::PreferenceKeyValueStorage + 'static,
        D: storage::DatabaseStorage + 'static,
        K: keystore::KeyStore<crypto_provider_default::CryptoProviderImpl> + 'static,
    > IdentityDependencies<P, D, K>
{
    /// Create a new IdentityDependencies.
    pub fn new(preferences_storage: P, credentials_storage: D, keystore: K) -> Self {
        Self { preferences_storage, credentials_storage, keystore }
    }
}

/// Dependencies for IO operations.
pub struct IODependencies {
    /// Network IO implementation.
    pub network_io: Box<dyn NetworkIO>,
    /// File IO implementation.
    pub file_io: Box<dyn FileIO>,
    /// Download directory.
    pub download_directory: String,
    /// Local app data directory.
    pub local_app_data_dir: String,
}

impl IODependencies {
    /// Create a new IODependencies.
    pub fn new(
        network_io: Box<dyn NetworkIO>,
        file_io: Box<dyn FileIO>,
        download_directory: String,
        local_app_data_dir: String,
    ) -> Self {
        Self { network_io, file_io, download_directory, local_app_data_dir }
    }
}

/// Medium-related dependencies for V2.
#[derive(Clone)]
pub struct MediumDependencies {
    ble_api: Arc<dyn BleApi>,
    mdns_api: Option<Arc<dyn MdnsApi>>,
    wifi_direct_api: Option<Arc<AsyncMutex<dyn WifiDirectMedium>>>,
    wifi_aware_api: Option<Arc<AsyncMutex<dyn WifiAwareMedium>>>,
    wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>>,
    nfc_provider: Option<Arc<dyn NfcProvider>>,
}

impl MediumDependencies {
    /// Create a new MediumDependencies.
    pub fn new(
        ble_api: Arc<dyn BleApi>,
        mdns_api: Option<Arc<dyn MdnsApi>>,
        wifi_direct_api: Option<Arc<AsyncMutex<dyn WifiDirectMedium>>>,
        wifi_aware_api: Option<Arc<AsyncMutex<dyn WifiAwareMedium>>>,
        wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>>,
        nfc_provider: Option<Arc<dyn NfcProvider>>,
    ) -> Self {
        Self {
            ble_api,
            mdns_api,
            wifi_direct_api,
            wifi_aware_api,
            wifi_utilities_api,
            nfc_provider,
        }
    }

    fn create_medium_manager(&self, io_context: IOContext) -> MediumManagerImpl {
        MediumManagerImpl::new(
            self.ble_api.clone(),
            self.mdns_api.clone(),
            self.wifi_direct_api.clone(),
            self.wifi_aware_api.clone(),
            self.wifi_utilities_api.clone(),
            self.nfc_provider.clone(),
            io_context,
        )
    }

    /// Appends the Android GestureExchange NFC provider to these dependencies.
    #[cfg(target_os = "android")]
    pub fn with_ge_nfc_provider(mut self, ge_api: Arc<dyn nearby_nfc::GestureExchangeApi>) -> Self {
        self.nfc_provider = Some(Arc::new(
            crate::medium::android_ge_provider::GestureExchangeNfcProvider::new(ge_api),
        ));
        self
    }
}

/// Creates a new BetoCoreServiceV2 instance with the provided dependencies.
pub fn create_service(service_dependencies: ServiceDependencies) -> BetoCoreService {
    crate::analytics::init_logger();
    info!("Create Medium Manager for V2");
    let medium_manager = Arc::new(
        service_dependencies
            .medium_dependencies
            .create_medium_manager(service_dependencies.io_context.clone()),
    );

    info!("Create System State Provider for V2");
    let system_state_provider = service_dependencies.system_state_provider;

    info!("Create Broadcast Engine V2");
    let state_manager =
        StateManagerV2::new(service_dependencies.codec.clone(), medium_manager.clone());
    let broadcast_engine = Arc::new(BroadcastEngineV2Impl::new(
        state_manager,
        medium_manager.clone(),
        system_state_provider.clone(),
        service_dependencies.codec.clone(),
    ));

    info!("Create Discovery Engine V2");
    let (registered_service_ids_sender, registered_service_ids_listener) =
        watch::channel(HashSet::new());
    let state_manager = DiscoveryEngineStateManagerImpl::new(
        service_dependencies.codec.clone(),
        HashSet::from_iter(medium_manager.supported_discovery_mediums().iter().copied()),
    );
    let discovery_engine = Arc::new(DiscoveryEngineImpl::new(
        state_manager,
        service_dependencies.codec.clone(),
        medium_manager.clone(),
        system_state_provider.observe_screen_state(),
        registered_service_ids_listener,
        service_dependencies.cache.clone(),
    ));

    let (connection_info_sender, connection_info_listener) = watch::channel(HashMap::new());
    let device_info_list = discovery_engine.discovered_device_info_list();
    observe_connection_info_v2(connection_info_sender, device_info_list);

    let discovery_manager = Arc::new(DiscoveryManagerImpl::new(
        discovery_engine.clone(),
        broadcast_engine.clone(),
        service_dependencies.codec.clone(),
    ));

    #[allow(unused_variables)]
    let (active_service_config_sender, active_service_config_receiver) =
        watch::channel(HashMap::new());
    let registration_manager = Arc::new(ServiceRegistrationManagerImpl::new(
        broadcast_engine.clone(),
        discovery_engine.clone(),
        active_service_config_sender,
        registered_service_ids_sender,
        service_dependencies.cache.clone(),
        service_dependencies.codec.clone(),
    ));

    #[cfg(feature = "v0_3")]
    let session_manager = create_session_manager(
        medium_manager.clone(),
        broadcast_engine.clone(),
        discovery_engine.clone(),
        connection_info_listener,
        active_service_config_receiver,
        service_dependencies.codec.clone(),
        service_dependencies.io_context.clone(),
    );

    #[cfg(not(feature = "v0_3"))]
    let session_manager = create_session_manager(
        medium_manager.clone(),
        connection_info_listener,
        active_service_config_receiver,
        service_dependencies.identity_authenticator.clone(),
        service_dependencies.io_context.clone(),
    );

    BetoCoreService::new(
        discovery_manager,
        registration_manager,
        session_manager,
        system_state_provider,
        service_dependencies.identity_manager.clone(),
    )
}

fn observe_connection_info_v2(
    connection_info_sender: Sender<HashMap<DeviceUniqueId, Vec<crate::medium::ConnectionInfo>>>,
    mut device_info_list_watcher: Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>>,
) {
    // SAFETY: Tokio spawn runs automatically.
    #[allow(clippy::let_underscore_future)]
    let _ = tokio::spawn(async move {
        loop {
            {
                let device_info_list = device_info_list_watcher.borrow_and_update();
                info!(
                    "observe_connection_info_v2: received update with {} devices",
                    device_info_list.len()
                );
                let _ = connection_info_sender.send_if_modified(|m| {
                    let connection_info_list: HashMap<_, _> = device_info_list
                        .iter()
                        .map(|(device_id, device_info)| {
                            (device_id.clone(), device_info.connection_info_list.clone())
                        })
                        .collect();
                    if *m != connection_info_list {
                        *m = connection_info_list;
                        true
                    } else {
                        false
                    }
                });
            }
            if device_info_list_watcher.changed().await.is_err() {
                warn!("ConnectionInfo event loop ended for V2");
                break;
            }
        }
    });
}
