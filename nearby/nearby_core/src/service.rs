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

use crate::analytics::init_logger;
use crate::broadcast::{BroadcastEngineImpl, BroadcastManager};
use crate::connection::{create_connection_manager, ConnectionManager};
use crate::discovery::{DeviceUniqueId, DiscoveredDeviceInfo, DiscoveryEngine, DiscoveryManager};

use crate::broadcast::manager::BroadcastManagerImpl;
use crate::discovery::engine::DiscoveryEngineImpl;
use crate::discovery::manager::DiscoveryManagerImpl;
use crate::medium::{ConnectionInfo, MediumManagerImpl};
use crate::ranging::manager::RangingManagerImpl;
use crate::system_state::{SystemStateProvider, SystemStateProviderImpl};
use crate::{
    BetoCoreClient, BetoCoreError, BroadcastHandle, BroadcastRequest, ConnectionHandle,
    ConnectionRequest, DiscoveryHandle, DiscoveryProtocol, DiscoveryRequest, NearbyDevice,
    UserResolvableError,
};
use async_trait::async_trait;
use ble::api::BleApi;
use crypto_provider::CryptoProvider;
use crypto_provider_default::CryptoProviderImpl;
use identity_codec::api::Codec;
use identity_manager::api::IdentityManager;
use identity_manager::types::DeviceInfo;
use ip_network::api::NetworkApi;
use log::{info, warn};
use mdns::api::MdnsApi;
use std::collections::{HashMap, HashSet};
use std::fmt::{Debug, Formatter};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::watch;
use tokio::sync::watch::{Receiver, Sender};
use tokio::sync::Mutex as AsyncMutex;
use wifi_aware::WifiAwareMedium;
use wifi_direct::WifiDirectMedium;
use wifi_utilities::WifiMediumUtilities;

static IDENTITY_MANAGER: OnceLock<Arc<dyn IdentityManager>> = OnceLock::new();

/// A singleton for the `BetoCoreService`.
/// This ensures that there is only one instance of the core service running.
static CORE_SERVICE: OnceLock<Arc<BetoCoreService>> = OnceLock::new();

/// Initializes the core service with the provided storage dependencies.
pub fn init_with_storage<P, CD>(prefs_storage: P, creds_storage: CD) -> Result<(), BetoCoreError>
where
    P: storage::PreferenceKeyValueStorage + 'static,
    CD: storage::DatabaseStorage + 'static,
{
    BetoCoreService::init_with_storage(prefs_storage, creds_storage)
}

struct ServiceDependencies {
    codec: Arc<dyn Codec>,
    ble_api: Arc<dyn BleApi>,
    mdns_api: Option<Arc<dyn MdnsApi>>,
    wifi_direct_api: Option<Arc<AsyncMutex<dyn WifiDirectMedium>>>,
    wifi_aware_api: Option<Arc<AsyncMutex<dyn WifiAwareMedium>>>,
    wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>>,
    network_api: Option<Arc<dyn NetworkApi>>,
}

fn create_dependencies<C: CryptoProvider + Sync + Send + 'static>(
    identity_manager: Arc<dyn IdentityManager>,
) -> ServiceDependencies {
    info!("Init analytics logger");
    init_logger();
    let codec: Arc<dyn Codec> = Arc::new(identity_codec::get_codec::<C>(identity_manager.clone()));

    info!("Create BLE");
    // SAFETY: It's a fatal error if BLE can't be initialized.
    #[allow(clippy::expect_used)]
    let ble_api: Arc<dyn BleApi> =
        Arc::from(ble::get(Duration::from_millis(2000)).expect("Failed to initialize ble library"));

    let mdns_api: Option<Arc<dyn MdnsApi>> = match mdns::get() {
        Ok(api) => Some(Arc::from(api)),
        Err(e) => {
            warn!("Failed to initialize mdns library: {e}");
            None
        }
    };

    let wifi_direct_api: Option<Arc<AsyncMutex<dyn WifiDirectMedium>>> = match wifi_direct::get() {
        Ok(api) => Some(api),
        Err(e) => {
            warn!("Failed to initialize Wi-Fi Direct library: {e}");
            None
        }
    };

    let wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>> = match wifi_utilities::get() {
        Ok(api) => Some(Arc::from(api)),
        Err(e) => {
            warn!("Failed to initialize Wi-Fi Utilities library: {e}");
            None
        }
    };
    let wifi_aware_api: Option<Arc<AsyncMutex<dyn WifiAwareMedium>>> = match wifi_aware::get() {
        Ok(api) => Some(api),
        Err(e) => {
            warn!("Failed to initialize Wi-Fi Aware library: {e}");
            None
        }
    };

    info!("Create IP Network API");
    let network_api: Option<Arc<dyn NetworkApi>> = match ip_network::get() {
        Ok(api) => Some(Arc::from(api)),
        Err(e) => {
            warn!("Failed to initialize IP network API: {e}");
            None
        }
    };
    ServiceDependencies {
        codec,
        ble_api,
        mdns_api,
        wifi_direct_api,
        wifi_aware_api,
        wifi_utilities_api,
        network_api,
    }
}

fn create_service<C: CryptoProvider + Sync + 'static>(
    service_dependencies: ServiceDependencies,
) -> BetoCoreService {
    info!("Create Medium Manager");
    let medium_manager = Arc::new(MediumManagerImpl::new(
        service_dependencies.ble_api,
        service_dependencies.mdns_api,
        service_dependencies.wifi_direct_api,
        service_dependencies.wifi_aware_api,
        service_dependencies.wifi_utilities_api,
        service_dependencies.network_api,
    ));

    info!("Create System State Provider");
    let system_state_provider = Arc::new(SystemStateProviderImpl::new());

    info!("Create Broadcast Engine");
    let broadcast_engine = Arc::new(BroadcastEngineImpl::new(
        service_dependencies.codec.clone(),
        medium_manager.clone(),
        system_state_provider.clone(),
    ));

    let discovery_engine = Arc::new(DiscoveryEngineImpl::new(
        service_dependencies.codec.clone(),
        medium_manager.clone(),
        system_state_provider.observe_screen_state(),
    ));

    let (connection_info_sender, connection_info_listener) = watch::channel(HashMap::new());
    let device_info_list = discovery_engine.discovered_device_info_list();
    observe_connection_info(connection_info_sender, device_info_list);

    let registered_discovery_protocol_sender: Sender<HashSet<DiscoveryProtocol>> =
        Default::default();
    let connection_manager = Arc::new(create_connection_manager::<C>(
        service_dependencies.codec.clone(),
        medium_manager.clone(),
        connection_info_listener,
        registered_discovery_protocol_sender.subscribe(),
    ));

    let broadcast_manager = Arc::new(BroadcastManagerImpl::new(
        broadcast_engine.clone(),
        connection_manager.clone(),
        discovery_engine.clone(),
        registered_discovery_protocol_sender,
    ));

    let ranging_manager = Arc::new(RangingManagerImpl::new());

    let discovery_manager = Arc::new(DiscoveryManagerImpl::new(
        discovery_engine,
        ranging_manager,
        broadcast_engine.clone(),
    ));

    BetoCoreService::new(
        discovery_manager,
        broadcast_manager,
        connection_manager,
        system_state_provider,
    )
}

fn observe_connection_info(
    connection_info_sender: Sender<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
    mut device_info_list_watcher: Receiver<HashMap<DeviceUniqueId, DiscoveredDeviceInfo>>,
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
                warn!("ConnectionInfo event loop ended");
                break;
            }
        }
    });
}

/// The central service for Nearby Core functionality.
/// It manages the lifecycle of clients and holds the shared state through `Inner`.
pub struct BetoCoreService {
    /// The shared inner state containing all the managers.
    inner: ServiceInner,
    /// Keeps the system state provider so it has the same life time as the service.
    _system_state_provider: Arc<dyn SystemStateProvider>,
    /// An atomic counter to generate unique IDs for new clients.
    next_client_id: AtomicU64,
}

/// Holds the shared state and managers used by the `NearbyCoreService`.
#[derive(Clone)]
struct ServiceInner {
    /// Manages device discovery operations.
    discovery_manager: Arc<dyn DiscoveryManager>,
    /// Manages broadcasting operations.
    broadcast_manager: Arc<dyn BroadcastManager>,
    /// Manages connections to other devices.
    connection_manager: Arc<dyn ConnectionManager>,
    /// A channel to broadcast errors that require user intervention to resolve.
    user_resolvable_error: Sender<HashSet<UserResolvableError>>,
}

impl BetoCoreService {
    pub fn new(
        discovery_manager: Arc<dyn DiscoveryManager>,
        broadcast_manager: Arc<dyn BroadcastManager>,
        connection_manager: Arc<dyn ConnectionManager>,
        system_state_provider: Arc<dyn SystemStateProvider>,
    ) -> Self {
        Self {
            inner: ServiceInner {
                discovery_manager,
                broadcast_manager,
                connection_manager,
                user_resolvable_error: Default::default(),
            },
            _system_state_provider: system_state_provider,
            next_client_id: Default::default(),
        }
    }

    /// Initializes the `BetoCoreService` with the provided storage dependencies.
    /// This initializes both the `IdentityManager` and the core service itself.
    /// This must be called before `get()` is called for the first time.
    #[allow(dead_code, unused_variables)]
    pub fn init_with_storage<P, CD>(
        prefs_storage: P,
        creds_storage: CD,
    ) -> Result<(), BetoCoreError>
    where
        P: storage::PreferenceKeyValueStorage + 'static,
        CD: storage::DatabaseStorage + 'static,
    {
        #[cfg(feature = "encrypted_identity")]
        let im = Arc::new(
            identity_manager::get_identity_manager_with_storage::<CryptoProviderImpl, _, _>(
                prefs_storage,
                creds_storage,
            )
            .map_err(|e| BetoCoreError::InitializationError(format!("IM Error: {e:?}")))?,
        );

        #[cfg(not(feature = "encrypted_identity"))]
        let im = Arc::new(
            identity_manager::get_identity_manager_with_storage::<CryptoProviderImpl, _>(
                prefs_storage,
            )
            .map_err(|e| BetoCoreError::InitializationError(format!("IM Error: {e:?}")))?,
        );

        let _ = IDENTITY_MANAGER.set(im.clone());
        let service = Arc::new(create_service::<CryptoProviderImpl>(create_dependencies::<
            CryptoProviderImpl,
        >(im)));
        CORE_SERVICE.set(service).map_err(|_| {
            BetoCoreError::InitializationError("Service already initialized".to_string())
        })
    }

    #[allow(dead_code)]
    #[cfg(any(test, feature = "test-util"))]
    pub(crate) fn init_for_testing(service: Arc<BetoCoreService>) {
        let _ = CORE_SERVICE.set(service);
    }

    #[cfg(any(test, feature = "test-util"))]
    pub fn create_service_for_connection_testing<
        PC: crate::connection::endpoint::channel_manager::CommunicationProtocolImplCreator,
    >(
        medium_manager: Arc<dyn crate::medium::MediumManager>,
        _identity_manager: Arc<dyn identity_manager::api::IdentityManager>,
    ) -> (
        BetoCoreService,
        watch::Sender<
            HashMap<crate::discovery::DeviceUniqueId, Vec<crate::medium::ConnectionInfo>>,
        >,
    ) {
        crate::analytics::init_logger();
        let mut codec = identity_codec::api::MockCodec::new();
        // Allow encoding for discovery
        let _ = codec.expect_encode_with_visibility().returning(|_| {
            Ok(identity_codec::types::AdvertisementServiceData { data: vec![0x00] })
        });
        let _ = codec.expect_discovery_credentials_changed().returning(|| {
            Box::pin(async {
                tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
                Ok(())
            })
        });
        // Allow decoding any advertisement for testing
        let _ = codec.expect_decode_with_visibility().returning(|data, _| {
            use common::data_elements::CoreDataElement;
            use identity_codec::types::{DecodedDeviceInfo, DecodedResult, DeviceUniqueId};
            use identity_manager::types::StableDeviceId;
            use unified_protocol_common::VisibilityScope;

            // Choose ID based on first byte of content
            let id_byte = data.first().cloned().unwrap_or(1);
            let mut id_array = [0u8; 16];
            id_array[0] = id_byte;

            Ok(DecodedResult::V1 {
                device_unique_id: DeviceUniqueId::Stable(StableDeviceId::new(id_array)),
                decoded_info_list: vec![DecodedDeviceInfo {
                    device_name: format!("test-{id_byte}"),
                    is_name_truncated: false,
                    device_image_url: None,
                    form_factor: crate::DeviceType::Phone,
                    identity_handle: None,
                    visibility_scope: VisibilityScope::Everyone,
                    data_elements: vec![CoreDataElement::ServiceIds(vec![crate::ServiceId::from(
                        1,
                    )])],
                }],
                invalid_sections_count: 0,
            })
        });
        let codec: Arc<dyn identity_codec::api::Codec> = Arc::new(codec);

        let mut system_state_provider = crate::system_state::MockSystemStateProvider::default();
        let _ = system_state_provider.expect_observe_screen_state().returning(|| {
            let (_, rx) = watch::channel(crate::system_state::ScreenState::Unlocked);
            rx
        });
        let system_state_provider = Arc::new(system_state_provider);

        let broadcast_engine = Arc::new(crate::broadcast::BroadcastEngineImpl::new(
            codec.clone(),
            medium_manager.clone(),
            system_state_provider.clone(),
        ));

        let discovery_engine = Arc::new(crate::discovery::engine::DiscoveryEngineImpl::new(
            codec.clone(),
            medium_manager.clone(),
            system_state_provider.observe_screen_state(),
        ));

        let (connection_info_sender, connection_info_listener) = watch::channel(HashMap::new());

        let registered_discovery_protocol_sender: watch::Sender<HashSet<crate::DiscoveryProtocol>> =
            Default::default();
        let connection_manager =
            Arc::new(crate::connection::create_connection_manager_with_creator::<PC>(
                codec.clone(),
                medium_manager.clone(),
                connection_info_listener,
                registered_discovery_protocol_sender.subscribe(),
            ));

        let broadcast_manager = Arc::new(crate::broadcast::manager::BroadcastManagerImpl::new(
            broadcast_engine.clone(),
            connection_manager.clone(),
            discovery_engine.clone(),
            registered_discovery_protocol_sender,
        ));

        let ranging_manager = Arc::new(crate::ranging::manager::RangingManagerImpl::new());

        let discovery_manager = Arc::new(crate::discovery::manager::DiscoveryManagerImpl::new(
            discovery_engine,
            ranging_manager,
            broadcast_engine.clone(),
        ));

        (
            BetoCoreService::new(
                discovery_manager,
                broadcast_manager,
                connection_manager,
                system_state_provider,
            ),
            connection_info_sender,
        )
    }

    #[cfg(any(test, feature = "test-util"))]
    pub fn create_service_for_testing(
        medium_manager: Arc<dyn crate::medium::MediumManager>,
        _identity_manager: Arc<dyn identity_manager::api::IdentityManager>,
    ) -> BetoCoreService {
        crate::analytics::init_logger();
        let mut codec = identity_codec::api::MockCodec::new();
        // Allow encoding for discovery
        let _ = codec.expect_encode_with_visibility().returning(|_| {
            Ok(identity_codec::types::AdvertisementServiceData { data: vec![0x00] })
        });
        let _ = codec.expect_discovery_credentials_changed().returning(|| {
            Box::pin(async {
                tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
                Ok(())
            })
        });
        // Allow decoding any advertisement for testing
        let _ = codec.expect_decode_with_visibility().returning(|data, _| {
            use common::data_elements::CoreDataElement;
            use identity_codec::types::{DecodedDeviceInfo, DecodedResult, DeviceUniqueId};
            use identity_manager::types::StableDeviceId;
            use unified_protocol_common::{FormFactor, VisibilityScope};

            // Choose ID based on first byte of content
            let id_byte = data.first().cloned().unwrap_or(1);
            let mut id_array = [0u8; 16];
            id_array[0] = id_byte;

            Ok(DecodedResult::V1 {
                device_unique_id: DeviceUniqueId::Stable(StableDeviceId::new(id_array)),
                decoded_info_list: vec![DecodedDeviceInfo {
                    device_name: format!("test-{id_byte}"),
                    is_name_truncated: false,
                    device_image_url: None,
                    form_factor: FormFactor::Phone,
                    identity_handle: None,
                    visibility_scope: VisibilityScope::Everyone,
                    data_elements: vec![CoreDataElement::ServiceIds(vec![crate::ServiceId::from(
                        1,
                    )])],
                }],
                invalid_sections_count: 0,
            })
        });
        let codec: Arc<dyn identity_codec::api::Codec> = Arc::new(codec);

        let mut system_state_provider = crate::system_state::MockSystemStateProvider::default();
        let _ = system_state_provider.expect_observe_screen_state().returning(|| {
            let (_, rx) = watch::channel(crate::system_state::ScreenState::Unlocked);
            rx
        });
        let system_state_provider = Arc::new(system_state_provider);

        let broadcast_engine = Arc::new(crate::broadcast::BroadcastEngineImpl::new(
            codec.clone(),
            medium_manager.clone(),
            system_state_provider.clone(),
        ));

        let discovery_engine = Arc::new(crate::discovery::engine::DiscoveryEngineImpl::new(
            codec.clone(),
            medium_manager.clone(),
            system_state_provider.observe_screen_state(),
        ));

        let (_connection_info_sender, connection_info_listener) = watch::channel(HashMap::new());
        // Do not call discovery_engine.discovered_device_info_list() here if DiscoveryManagerImpl does it.
        // Instead, we will rely on the real production wiring if possible.

        let registered_discovery_protocol_sender: Sender<HashSet<DiscoveryProtocol>> =
            Default::default();
        let connection_manager =
            Arc::new(crate::connection::create_connection_manager::<CryptoProviderImpl>(
                codec.clone(),
                medium_manager.clone(),
                connection_info_listener,
                registered_discovery_protocol_sender.subscribe(),
            ));

        let broadcast_manager = Arc::new(crate::broadcast::manager::BroadcastManagerImpl::new(
            broadcast_engine.clone(),
            connection_manager.clone(),
            discovery_engine.clone(),
            registered_discovery_protocol_sender,
        ));

        let ranging_manager = Arc::new(crate::ranging::manager::RangingManagerImpl::new());

        let discovery_manager = Arc::new(crate::discovery::manager::DiscoveryManagerImpl::new(
            discovery_engine,
            ranging_manager,
            broadcast_engine.clone(),
        ));

        BetoCoreService::new(
            discovery_manager,
            broadcast_manager,
            connection_manager,
            system_state_provider,
        )
    }

    /// Returns the singleton instance of the `NearbyCoreService`.
    pub(crate) fn get() -> Arc<BetoCoreService> {
        CORE_SERVICE
            .get_or_init(|| {
                let identity_manager = if let Some(im) = IDENTITY_MANAGER.get() {
                    info!("Identity manager already initialized");
                    im.clone()
                } else {
                    info!("Create default identity manager");
                    #[allow(clippy::expect_used)]
                    let im = Arc::new(
                        identity_manager::get_identity_manager_with_default_storage::<
                            CryptoProviderImpl,
                        >()
                        .expect("Failed to get identity manager."),
                    );
                    let _ = IDENTITY_MANAGER.set(im.clone());
                    im
                };

                // SAFETY: It's a fatal error if identity manager can't be created.
                #[allow(clippy::expect_used)]
                Arc::new(create_service::<CryptoProviderImpl>(create_dependencies::<
                    CryptoProviderImpl,
                >(identity_manager)))
            })
            .clone()
    }

    /// Creates a new client instance with a unique ID.
    pub fn new_client(&self) -> Arc<dyn BetoCoreClient> {
        let client_id = self.next_client_id.fetch_add(1, Ordering::SeqCst);
        Arc::new(BetoCoreClientImpl { client_id, inner: self.inner.clone() })
    }
}

/// The implementation of the `BetoCoreClient` trait.
/// This is the primary interface for applications to interact with the Beto Core.
#[derive(Clone)]
pub struct BetoCoreClientImpl {
    /// The unique identifier for this client instance.
    client_id: u64,
    /// A clone of the service's inner state, used to access managers.
    inner: ServiceInner,
}

impl Debug for BetoCoreClientImpl {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        // Note: `inner` is not included because `Inner` does not implement `Debug`.
        f.debug_struct("BetoCoreClientImpl").field("client_id", &self.client_id).finish()
    }
}

#[async_trait]
impl BetoCoreClient for BetoCoreClientImpl {
    async fn start_broadcast(
        &self,
        request: BroadcastRequest,
    ) -> Result<Box<dyn BroadcastHandle>, BetoCoreError> {
        info!("[NEARBY_FLOW] BetoCoreClient: start_broadcast requested: {request:?}");
        // Delegates the request to the broadcast manager.
        self.inner
            .broadcast_manager
            .new_handle(request)
            .await
            .map_err(|e| BetoCoreError::BroadcastFailure(e.to_string()))
    }

    async fn start_discovery(
        &self,
        request: DiscoveryRequest,
    ) -> Result<Box<dyn DiscoveryHandle>, BetoCoreError> {
        info!("[NEARBY_FLOW] BetoCoreClient: start_discovery requested: {request:?}");
        // Delegates the request to the discovery manager.
        self.inner
            .discovery_manager
            .new_handle(request)
            .await
            .map_err(|e| BetoCoreError::DiscoveryFailure(e.to_string()))
    }

    async fn connect(
        &self,
        device: &NearbyDevice,
        connection_request: ConnectionRequest,
    ) -> Result<Box<dyn ConnectionHandle>, BetoCoreError> {
        info!("[NEARBY_FLOW] BetoCoreClient: connect requested to device: {}", device.device_id);
        // First, look up the necessary connection prerequisites from the discovery manager.
        let discovery_manager = &self.inner.discovery_manager;
        let prerequisites = discovery_manager
            .lookup_connection_prerequisites(device)
            .ok_or(BetoCoreError::PhysicalDeviceLookup(device.device_id))?;
        // Then, initiate the connection using the connection manager.
        self.inner
            .connection_manager
            .initiate_outgoing_connection(
                prerequisites.device_unique_id,
                prerequisites.protocol,
                prerequisites.identity_handle,
                connection_request,
            )
            .await
            .map_err(|e| BetoCoreError::ConnectionFailure(e.to_string()))
    }

    /// Returns a receiver for observing user-resolvable errors.
    fn user_resolvable_error(&self) -> Receiver<HashSet<UserResolvableError>> {
        self.inner.user_resolvable_error.subscribe()
    }

    fn broadcast_session_id(&self) -> Receiver<Option<Vec<u8>>> {
        // TODO: This is a dummy implementation for broadcast_session_id
        // should get real broadcast_session_id from identity_manager when ready.
        let (_, rx) = watch::channel(None);
        rx
    }
}

/// Register an identity provider with an identity provider configuration.
/// The identity provider will be automatically unregistered when the underlying implementation
/// drops the IdentityProviderEvent sender channel received on registration.
#[cfg(feature = "encrypted_identity")]
pub fn register_identity_provider(
    provider: Box<dyn identity_provider::api::IdentityProvider>,
    config: identity_manager::types::IdentityProviderConfig,
) {
    #[allow(clippy::expect_used)]
    #[cfg(feature = "encrypted_identity")]
    IDENTITY_MANAGER
        .get()
        .expect("Identity Manager must be initialized")
        .register_identity_provider(provider, config);
    #[cfg(not(feature = "encrypted_identity"))]
    let _ = (provider, config);
}

/// Update the device information for metadata generation.
pub async fn update_device_info(device_info: DeviceInfo) -> Result<(), BetoCoreError> {
    #[allow(clippy::expect_used)]
    IDENTITY_MANAGER
        .get()
        .expect("Identity Manager must be initialized")
        .update_device_info(device_info)
        .await?;
    Ok(())
}

#[allow(unused)]
#[cfg(any(test, feature = "test-util"))]
pub fn create_service_for_testing(
    codec: Arc<dyn Codec>,
    ble_api: Arc<dyn BleApi>,
    mdns_api: Option<Arc<dyn MdnsApi>>,
    wifi_direct_api: Option<Arc<AsyncMutex<dyn WifiDirectMedium>>>,
    wifi_aware_api: Option<Arc<AsyncMutex<dyn WifiAwareMedium>>>,
    wifi_utilities_api: Option<Arc<dyn WifiMediumUtilities>>,
    network_api: Option<Arc<dyn NetworkApi>>,
) -> BetoCoreService {
    let dependencies = ServiceDependencies {
        codec,
        ble_api,
        mdns_api,
        wifi_direct_api,
        wifi_aware_api,
        wifi_utilities_api,
        network_api,
    };
    create_service::<CryptoProviderImpl>(dependencies)
}

#[cfg(any(test, feature = "test-util"))]
pub(crate) fn set_identity_manager(identity_manager: Arc<dyn IdentityManager>) {
    let _ = IDENTITY_MANAGER.set(identity_manager);
}
