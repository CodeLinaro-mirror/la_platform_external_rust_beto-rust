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

use crate::connection::create_connection_manager;
use crate::discovery::engine_v2::{DiscoveryEngineStateManagerImpl, DiscoveryEngineV2Impl};
use crate::discovery::manager_v2::DiscoveryManagerV2Impl;
use crate::discovery::{DeviceUniqueId, DiscoveredDeviceInfoV2, DiscoveryEngineV2};
use crate::medium::{MediumManager, MediumManagerImpl};
use crate::service_registration::engine::BroadcastEngineV2Impl;
use crate::service_registration::manager::ServiceRegistrationManagerV2Impl;
use crate::service_registration::state_manager::StateManagerV2;
use crate::service_v2::BetoCoreServiceV2;
#[cfg(feature = "session_v2")]
use crate::session::create_session_manager;
use crate::system_state::SystemStateProvider;
use crate::BetoCoreError;
use ble::api::BleApi;
use crypto_provider_default::CryptoProviderImpl;
use identity_codec::api::Codec;
use identity_codec::api_v2::CodecV2;
use ip_network::api::NetworkApi;
use log::{info, warn};
use mdns::api::MdnsApi;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch::{Receiver, Sender};
use tokio::sync::{watch, Mutex as AsyncMutex};
use unified_protocol_common::{
    set_file_io, set_network_io, setup_common_file_paths, FileIO, NetworkIO,
};
use wifi_aware::WifiAwareMedium;
use wifi_direct::WifiDirectMedium;
use wifi_utilities::WifiMediumUtilities;

/// Dependencies required to initialize a BetoCoreService V2.
pub struct ServiceDependenciesV2 {
    /// Provider for system state information.
    pub system_state_provider: Arc<dyn SystemStateProvider>,
    /// Dependencies for physical mediums.
    pub medium_dependencies: MediumDependencies,
    /// Codec for V2 identity operations.
    pub codec_v2: Arc<dyn CodecV2>,
    /// Codec for legacy identity operations.
    pub codec: Arc<dyn Codec>,
}

impl ServiceDependenciesV2 {
    /// Create a new ServiceDependenciesV2.
    pub fn new<
        P: storage::PreferenceKeyValueStorage + 'static,
        D: storage::DatabaseStorage + 'static,
    >(
        system_state_provider: Arc<dyn SystemStateProvider>,
        medium_dependencies: MediumDependencies,
        io_dependencies: IODependencies,
        identity_dependencies: IdentityDependencies<P, D>,
    ) -> Result<Self, BetoCoreError> {
        let download_directory = PathBuf::from(&io_dependencies.download_directory);
        let local_app_data_dir = PathBuf::from(&io_dependencies.local_app_data_dir);
        setup_common_file_paths(download_directory, local_app_data_dir);
        #[cfg(feature = "encrypted_identity")]
        let identity_manager = Arc::new(
            identity_manager::get_identity_manager_with_storage::<CryptoProviderImpl, _, _>(
                identity_dependencies.preferences_storage,
                identity_dependencies.credentials_storage,
            )
            .map_err(|e| BetoCoreError::InitializationError(format!("{e:?}")))?,
        );
        #[cfg(not(feature = "encrypted_identity"))]
        let identity_manager = Arc::new(
            identity_manager::get_identity_manager_with_storage::<CryptoProviderImpl, _>(
                identity_dependencies.preferences_storage,
            )
            .map_err(|e| BetoCoreError::InitializationError(format!("{e:?}")))?,
        );
        let codec_v2: Arc<dyn CodecV2> =
            Arc::new(identity_codec::get_codec_v2::<CryptoProviderImpl>(identity_manager.clone()));
        let codec: Arc<dyn Codec> =
            Arc::new(identity_codec::get_codec::<CryptoProviderImpl>(identity_manager.clone()));
        set_file_io(io_dependencies.file_io).map_err(|_| {
            BetoCoreError::InitializationError("File IO initialized twice.".to_string())
        })?;
        set_network_io(io_dependencies.network_io).map_err(|_| {
            BetoCoreError::InitializationError("Network IO initialized twice.".to_string())
        })?;
        Ok(Self { system_state_provider, medium_dependencies, codec_v2, codec })
    }

    /// Create a new ServiceDependenciesV2 for testing without initializing global IO.
    #[cfg(any(test, feature = "test-util"))]
    pub fn new_for_testing(
        system_state_provider: Arc<dyn SystemStateProvider>,
        medium_dependencies: MediumDependencies,
        codec_v2: Arc<dyn CodecV2>,
        codec: Arc<dyn Codec>,
    ) -> Self {
        Self { system_state_provider, medium_dependencies, codec_v2, codec }
    }
}

/// Dependencies for identity management.
pub struct IdentityDependencies<
    P: storage::PreferenceKeyValueStorage + 'static,
    D: storage::DatabaseStorage + 'static,
> {
    /// Storage for preferences.
    pub preferences_storage: P,
    /// Storage for credentials.
    #[allow(dead_code)]
    pub credentials_storage: D,
}

impl<P: storage::PreferenceKeyValueStorage + 'static, D: storage::DatabaseStorage + 'static>
    IdentityDependencies<P, D>
{
    /// Create a new IdentityDependencies.
    pub fn new(preferences_storage: P, credentials_storage: D) -> Self {
        Self { preferences_storage, credentials_storage }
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
    network_api: Option<Arc<dyn NetworkApi>>,
}

impl MediumDependencies {
    /// Create a new MediumDependencies.
    pub fn new(
        ble_api: Arc<dyn BleApi>,
        mdns_api: Option<Arc<dyn MdnsApi>>,
        wifi_direct_api: Option<Arc<AsyncMutex<dyn WifiDirectMedium>>>,
        wifi_aware_api: Option<Arc<AsyncMutex<dyn WifiAwareMedium>>>,
        wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>>,
        network_api: Option<Arc<dyn NetworkApi>>,
    ) -> Self {
        Self { ble_api, mdns_api, wifi_direct_api, wifi_aware_api, wifi_utilities_api, network_api }
    }

    fn create_medium_manager(&self) -> MediumManagerImpl {
        MediumManagerImpl::new(
            self.ble_api.clone(),
            self.mdns_api.clone(),
            self.wifi_direct_api.clone(),
            self.wifi_aware_api.clone(),
            self.wifi_utilities_api.clone(),
            self.network_api.clone(),
        )
    }
}

/// Creates a new BetoCoreServiceV2 instance with the provided dependencies.
pub fn create_service_v2(service_dependencies: ServiceDependenciesV2) -> BetoCoreServiceV2 {
    crate::analytics::init_logger();
    info!("Create Medium Manager for V2");
    let medium_manager = Arc::new(service_dependencies.medium_dependencies.create_medium_manager());

    info!("Create System State Provider for V2");
    let system_state_provider = service_dependencies.system_state_provider;

    info!("Create Broadcast Engine V2");
    let state_manager =
        StateManagerV2::new(service_dependencies.codec_v2.clone(), medium_manager.clone());
    let broadcast_engine = Arc::new(BroadcastEngineV2Impl::new(
        state_manager,
        medium_manager.clone(),
        system_state_provider.clone(),
        service_dependencies.codec_v2.clone(),
    ));

    info!("Create Discovery Engine V2");
    let state_manager = DiscoveryEngineStateManagerImpl::new(
        service_dependencies.codec_v2.clone(),
        HashSet::from_iter(medium_manager.supported_discovery_mediums().iter().copied()),
    );
    let discovery_engine = Arc::new(DiscoveryEngineV2Impl::new(
        state_manager,
        service_dependencies.codec_v2.clone(),
        medium_manager.clone(),
        system_state_provider.observe_screen_state(),
    ));

    let (connection_info_sender, connection_info_listener) = watch::channel(HashMap::new());
    let device_info_list = discovery_engine.discovered_device_info_list();
    observe_connection_info_v2(connection_info_sender, device_info_list);

    let (registered_discovery_protocol_sender, registered_discovery_protocol_listener) =
        watch::channel(HashSet::new());
    let _connection_manager = Arc::new(create_connection_manager::<CryptoProviderImpl>(
        service_dependencies.codec.clone(),
        medium_manager.clone(),
        connection_info_listener,
        registered_discovery_protocol_listener,
    ));

    let discovery_manager =
        Arc::new(DiscoveryManagerV2Impl::new(discovery_engine.clone(), broadcast_engine.clone()));

    let (active_service_config_sender, _) = watch::channel(HashMap::new());
    let registration_manager = Arc::new(ServiceRegistrationManagerV2Impl::new(
        broadcast_engine.clone(),
        discovery_engine.clone(),
        active_service_config_sender,
        registered_discovery_protocol_sender,
    ));

    #[cfg(feature = "session_v2")]
    let (client_session_manager, server_session_manager) =
        create_session_manager(medium_manager.clone());

    #[cfg(feature = "session_v1")]
    let session_manager_v1 =
        crate::session::session_manager_v1::SessionManagerImplV1::new(_connection_manager.clone());

    BetoCoreServiceV2::new(
        discovery_manager,
        registration_manager,
        #[cfg(feature = "session_v1")]
        session_manager_v1,
        #[cfg(feature = "session_v2")]
        client_session_manager,
        #[cfg(feature = "session_v2")]
        server_session_manager,
        system_state_provider,
    )
}

fn observe_connection_info_v2(
    connection_info_sender: Sender<HashMap<DeviceUniqueId, Vec<crate::medium::ConnectionInfo>>>,
    mut device_info_list_watcher: Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfoV2>>,
) {
    // SAFETY: Tokio spawn runs automatically.
    #[allow(clippy::let_underscore_future)]
    let _ = tokio::spawn(async move {
        loop {
            {
                let device_info_list = device_info_list_watcher.borrow_and_update();
                connection_info_sender.send_modify(|m| {
                    let connection_info_list: HashMap<_, _> = device_info_list
                        .iter()
                        .map(|(device_id, device_info)| {
                            (device_id.clone(), device_info.connection_info_list.clone())
                        })
                        .collect();
                    if *m != connection_info_list {
                        *m = connection_info_list;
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
