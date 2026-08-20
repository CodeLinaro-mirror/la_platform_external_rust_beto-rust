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

use super::{medium_priority, ClientSideDataLinkState, ConnectedState, InitialState};
use crate::medium::adhoc_network::{AdhocNetworkHandle, AdhocNetworkManager, NetworkRequest};
use crate::medium::{ConnectionInfo, ConnectionMedium, MediumManager, NetworkRole, NetworkType};
use crate::session::data_link::{
    AdhocWifiCapabilities, AdhocWifiCredentials, AdhocWifiInviteResult, AdhocWifiNegotiationResult,
    ClientSocket, ConnectionConstraints, ConnectionId, DataLinkError, GroupOwnerPreference,
    LowPowerMigrationResult, MediumMigrationInitiator, UdpClientSocket, WifiDirectCapabilities,
};
use identity_manager::types::BroadcastSessionId;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{oneshot, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;
use unified_protocol_common::IOContext;

/// Bundles common state context and communication channels shared across all state phases.
///
/// `StateContext` provides the necessary dependencies and shared state for the
/// client-side data link state machine to evaluate transitions and request
/// I/O operations.
#[allow(dead_code)]
pub(in crate::session::data_link) struct StateContext {
    /// Access to physical mediums for connection attempts.
    pub(in crate::session::data_link) medium_manager: Arc<dyn MediumManager>,
    /// Manages the lifecycle of shared ad-hoc networks (e.g., Wi-Fi Direct).
    pub(in crate::session::data_link) adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
    /// Lock to synchronize access to ad-hoc Wi-Fi resources.
    pub(in crate::session::data_link) adhoc_wifi_lock: Arc<AsyncMutex<()>>,
    /// A structure that holds all the IO related stuff.
    pub(in crate::session::data_link) io_context: IOContext,
    /// Atomic counter for generating unique connection identifiers.
    pub(in crate::session::data_link) next_connection_id: Arc<std::sync::atomic::AtomicU64>,
}

impl StateContext {
    pub(in crate::session::data_link) fn new(
        medium_manager: Arc<dyn MediumManager>,
        adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
        io_context: IOContext,
    ) -> Self {
        let adhoc_wifi_lock = adhoc_network_manager.adhoc_wifi_lock();
        Self {
            medium_manager,
            adhoc_network_manager,
            adhoc_wifi_lock,
            io_context,
            next_connection_id: Arc::new(Default::default()),
        }
    }

    pub(super) fn find_best_connection_info(
        connection_info_list: &[ConnectionInfo],
    ) -> Option<ConnectionInfo> {
        connection_info_list.iter().max_by_key(|i| medium_priority(i.medium())).cloned()
    }

    /// Notifies the server side to start broadcasting with a temporary session ID.
    ///
    /// This is typically used for low-power discovery/connection scenarios.
    pub(in crate::session::data_link) async fn notify_broadcast(
        &self,
        initiator: &dyn MediumMigrationInitiator,
    ) -> Result<BroadcastSessionId, DataLinkError> {
        match initiator.request_low_power_mediums(None).await {
            Ok(LowPowerMigrationResult::TempSessionId(session_id)) => Ok(session_id),
            Ok(LowPowerMigrationResult::Reject) => Err(DataLinkError::ConnectionFailure(
                "Low power migration request rejected by peer".to_string(),
            )),
            Err(e) => Err(DataLinkError::ConnectionFailure(e.to_string())),
        }
    }

    /// Attempts to establish a direct connection using the provided information.
    ///
    /// Returns the established [`ClientSocket`] on success.
    /// Timeout duration for establishing physical L2CAP or GATT connections.
    ///
    /// When an unresponsive target or radio contention stalls socket creation,
    /// this timeout fires after 2 seconds. The Data Link layer explicitly cancels
    /// the token (`cancellation_token.cancel()`) to abort `connectSocket` in the
    /// underlying Bluetooth stack, allowing the medium queue to advance non-blockingly.
    ///
    /// Note: This timeout is intentionally enforced in the Session/Data Link layer
    /// rather than the generic Medium layer (`medium_manager.connect`). The Medium layer
    /// is a shared transport primitive used across different Nearby protocols that may
    /// require different SLAs (e.g. standard 30s GATT timeouts for offline syncs).
    /// By calling `cancellation_token.cancel()` when `CONNECT_TIMEOUT` expires here,
    /// the Medium layer receives the exact same cancellation signal via its token,
    /// aborting `connectSocket` in Android's BLE stack without hardcoding a ceiling
    /// into lower-level medium drivers.
    pub(crate) const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

    pub(in crate::session::data_link) async fn connect_directly(
        &self,
        connection_info: ConnectionInfo,
        cancellation_token: CancellationToken,
    ) -> Result<ClientSocket, DataLinkError> {
        match connection_info {
            ConnectionInfo::Udp { ip_addr: _, port: _ } => {
                // TODO: use NetworkApi to create UdpSocket
                Err(DataLinkError::ConnectionFailure("UDP connection not implemented".to_string()))
            }
            ConnectionInfo::BleL2cap { identifier, psm } => {
                let request = crate::medium::MediumConnectionRequest::BleL2cap { identifier, psm };
                let connect_future =
                    self.medium_manager.connect(request, cancellation_token.clone());
                let physical_socket =
                    match tokio::time::timeout(Self::CONNECT_TIMEOUT, connect_future).await {
                        Ok(res) => {
                            res.map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?
                        }
                        Err(_) => {
                            cancellation_token.cancel();
                            return Err(DataLinkError::ConnectionFailure(
                                "BLE L2CAP connection timed out after 5s".to_string(),
                            ));
                        }
                    };
                Ok(ClientSocket::Custom(Arc::from(physical_socket)))
            }
            ConnectionInfo::BleGatt { identifier } => {
                let request = crate::medium::MediumConnectionRequest::BleGatt { identifier };
                let connect_future =
                    self.medium_manager.connect(request, cancellation_token.clone());
                let physical_socket =
                    match tokio::time::timeout(Self::CONNECT_TIMEOUT, connect_future).await {
                        Ok(res) => {
                            res.map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?
                        }
                        Err(_) => {
                            cancellation_token.cancel();
                            return Err(DataLinkError::ConnectionFailure(
                                "BLE GATT connection timed out after 5s".to_string(),
                            ));
                        }
                    };
                Ok(ClientSocket::Custom(Arc::from(physical_socket)))
            }
            ConnectionInfo::Nfc => {
                let request = crate::medium::MediumConnectionRequest::Nfc;
                let physical_socket = self
                    .medium_manager
                    .connect(request, cancellation_token)
                    .await
                    .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?;
                Ok(ClientSocket::Custom(Arc::from(physical_socket)))
            }
            ConnectionInfo::WifiAware { peer_handle, port } => {
                log::info!(
                    "connect_directly: establishing Wifi Aware connection to peer {peer_handle:?}"
                );
                let config = NetworkRequest::WifiAwareDataPathInitiator {
                    peer_handle,
                    service_name: crate::medium::WIFI_AWARE_SERVICE_NAME.to_string(),
                    password: Some(crate::medium::WIFI_AWARE_PAIRING_PASSPHRASE.to_string()),
                    port,
                };
                let handle = self
                    .adhoc_network_manager
                    .request_network(config, cancellation_token)
                    .await
                    .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?;

                let remote_addr =
                    handle.network().lock().await.peer_socket_address().ok_or_else(|| {
                        DataLinkError::ConnectionFailure(
                            "Peer socket address not available".to_string(),
                        )
                    })?;

                log::info!(
                    "connect_directly: successfully established NDP, peer addr is {remote_addr:?}"
                );

                let local_addr = handle.network().lock().await.network_info().get_socket_address(0);
                let udp_socket = self
                    .io_context
                    .network_io()
                    .bind_and_connect(local_addr, remote_addr)
                    .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?;

                Ok(ClientSocket::Udp(UdpClientSocket::new(
                    udp_socket,
                    ConnectionMedium::WifiAware,
                    Some(handle),
                )))
            }
        }
    }

    pub(in crate::session::data_link) async fn negotiate_adhoc_wifi(
        &self,
        initiator: &dyn MediumMigrationInitiator,
        nonce: i64,
        prefers_group_owner: bool,
        cancellation_token: CancellationToken,
    ) -> Result<ClientSocket, DataLinkError> {
        let _wifi_lock = self.adhoc_wifi_lock.lock().await;
        let existing_handle = self.adhoc_network_manager.request_existing_wfd_network().await;
        if let Some(handle) = existing_handle {
            if matches!(handle.request(), Some(NetworkRequest::WifiDirectClient { .. })) {
                // We already connected with other device as client.
                return Err(DataLinkError::ResourceBusy);
            }
            self.invite_join_adhoc_wifi(initiator, handle, nonce, cancellation_token).await
        } else {
            self.setup_adhoc_wifi(initiator, nonce, prefers_group_owner, cancellation_token).await
        }
    }

    /// Sets up a new ad-hoc Wi-Fi network and waits for the peer to join.
    ///
    /// Returns the established [`ClientSocket`] representing the local server side.
    async fn setup_adhoc_wifi(
        &self,
        initiator: &dyn MediumMigrationInitiator,
        nonce: i64,
        prefers_group_owner: bool,
        cancellation_token: CancellationToken,
    ) -> Result<ClientSocket, DataLinkError> {
        log::info!("setup_adhoc_wifi: starting adhoc wifi setup on initiator with nonce={nonce}, prefers_group_owner={prefers_group_owner}");
        let usable_frequencies = self
            .medium_manager
            .get_available_wifi_frequencies(NetworkType::WifiDirect, Some(NetworkRole::Host))
            .await
            .unwrap_or_default();

        let connected_ap_frequency =
            self.medium_manager.get_connected_ap_frequency().await.unwrap_or_default();
        let capabilities = AdhocWifiCapabilities {
            wifi_direct_capabilities: Some(WifiDirectCapabilities {
                usable_frequencies,
                group_owner_preference: if prefers_group_owner {
                    GroupOwnerPreference::Preferred
                } else {
                    GroupOwnerPreference::NotPreferred
                },
                connected_ap_frequency,
            }),
            wifi_aware_capabilities: None,
        };

        match initiator
            .request_adhoc_wifi(
                capabilities,
                nonce,
                prefers_group_owner,
                cancellation_token.clone(),
            )
            .await
        {
            Ok(AdhocWifiNegotiationResult::Accept {
                credentials,
                initiator_as_host,
                server_info_receiver,
            }) => {
                log::info!("setup_adhoc_wifi: peer accepted adhoc wifi request: initiator_as_host={initiator_as_host}, credentials={credentials:?}");
                let handle = if initiator_as_host {
                    match credentials {
                        AdhocWifiCredentials::WifiDirect { ssid, password, frequency } => {
                            let config = NetworkRequest::WifiDirectHost {
                                ssid,
                                password,
                                frequency: Some(frequency),
                            };
                            log::info!("setup_adhoc_wifi: requesting adhoc network manager to host WifiDirect: {config:?}");
                            self.adhoc_network_manager
                                .request_network(config, cancellation_token)
                                .await
                                .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?
                        }
                        AdhocWifiCredentials::WifiAware { service_name, password, port } => {
                            log::info!("setup_adhoc_wifi: starting wifi aware publishing");
                            let publish_config = wifi_aware::WifiAwarePublishConfig {
                                service_name: service_name.clone(),
                                service_info: vec![],
                                port: Some(port),
                                password: password.clone(),
                                pairing_config: Some(wifi_aware::WifiAwarePairingConfig {
                                    is_pairing_enabled: true,
                                    is_pairing_match_filter_supported: false,
                                    peer_device_alias: None,
                                }),
                            };
                            let _publish_handle = self
                                .adhoc_network_manager
                                .start_wifi_aware_publishing(
                                    publish_config,
                                    cancellation_token.clone(),
                                )
                                .await
                                .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?;

                            let config = NetworkRequest::WifiAwareDataPathResponder {
                                service_name: service_name.clone(),
                                password,
                                port,
                            };
                            log::info!("setup_adhoc_wifi: requesting adhoc network manager to accept WifiAware: {config:?}");
                            self.adhoc_network_manager
                                .request_network(config, cancellation_token)
                                .await
                                .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?
                        }
                    }
                } else {
                    match credentials {
                        AdhocWifiCredentials::WifiDirect { ssid, password, frequency } => {
                            let config =
                                NetworkRequest::WifiDirectClient { ssid, password, frequency };
                            log::info!("setup_adhoc_wifi: requesting adhoc network manager to join WifiDirect: {config:?}");
                            self.adhoc_network_manager
                                .request_network(config, cancellation_token)
                                .await
                                .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?
                        }
                        AdhocWifiCredentials::WifiAware { service_name, password, port } => {
                            log::info!(
                                "setup_adhoc_wifi: starting wifi aware subscribing for discovery"
                            );
                            let subscribe_config = wifi_aware::WifiAwareSubscribeConfig {
                                service_name: service_name.clone(),
                                service_info: None,
                            };
                            let mut subscribe_handle = self
                                .adhoc_network_manager
                                .start_wifi_aware_subscribing(
                                    subscribe_config,
                                    cancellation_token.clone(),
                                )
                                .await
                                .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?;

                            let mut discovered_rx = subscribe_handle
                                .discovered_peers()
                                .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?;

                            log::info!("setup_adhoc_wifi: waiting for peer to be discovered...");
                            let peer_handle = tokio::select! {
                                _ = cancellation_token.cancelled() => {
                                    return Err(DataLinkError::ConnectionFailure("Operation cancelled".to_string()));
                                }
                                p = discovered_rx.recv() => {
                                    p.ok_or_else(|| DataLinkError::ConnectionFailure("Discovered peers channel closed".to_string()))?
                                }
                            };
                            log::info!("setup_adhoc_wifi: peer discovered! Stopping subscription and requesting network connection...");
                            let _ = subscribe_handle.stop_subscribing().await;

                            let config = NetworkRequest::WifiAwareDataPathInitiator {
                                peer_handle,
                                service_name,
                                password,
                                port,
                            };
                            log::info!("setup_adhoc_wifi: requesting adhoc network manager to connect WifiAware: {config:?}");
                            self.adhoc_network_manager
                                .request_network(config, cancellation_token)
                                .await
                                .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?
                        }
                    }
                };

                self.connect_to_peer_server(server_info_receiver, &handle).await
            }
            Ok(AdhocWifiNegotiationResult::Reject) => {
                log::warn!("setup_adhoc_wifi: peer rejected ad-hoc Wi-Fi negotiation");
                Err(DataLinkError::ConnectionFailure(
                    "Ad-hoc Wi-Fi negotiation rejected by peer".to_string(),
                ))
            }
            Err(e) => {
                log::error!("setup_adhoc_wifi: ad-hoc Wi-Fi negotiation failed with error: {e:?}");
                Err(DataLinkError::ConnectionFailure(e.to_string()))
            }
        }
    }

    /// Invites the peer to join an existing ad-hoc Wi-Fi network.
    ///
    /// Returns the established [`ClientSocket`] once the connection is established.
    async fn invite_join_adhoc_wifi(
        &self,
        initiator: &dyn MediumMigrationInitiator,
        handle: AdhocNetworkHandle,
        nonce: i64,
        cancellation_token: CancellationToken,
    ) -> Result<ClientSocket, DataLinkError> {
        let credentials = match handle.request() {
            Some(req) => req.credentials(),
            None => {
                return Err(DataLinkError::ConnectionFailure(
                    "Inviting to join existing incoming WifiAware network not supported"
                        .to_string(),
                ));
            }
        };
        log::info!("invite_join_adhoc_wifi: inviting peer to join existing adhoc network with credentials={credentials:?} and nonce={nonce}");
        match initiator.invite_join_existing_network(credentials, nonce, cancellation_token).await {
            Ok(AdhocWifiInviteResult::Join { server_info_receiver }) => {
                log::info!(
                    "invite_join_adhoc_wifi: peer accepted invitation to join existing network"
                );
                self.connect_to_peer_server(server_info_receiver, &handle).await
            }
            Ok(AdhocWifiInviteResult::Reject) => {
                log::warn!(
                    "invite_join_adhoc_wifi: peer rejected invitation to join existing network"
                );
                Err(DataLinkError::ConnectionFailure(
                    "Invite to join ad-hoc Wi-Fi rejected by peer".to_string(),
                ))
            }
            Err(e) => {
                log::error!("invite_join_adhoc_wifi: invitation failed with error: {e:?}");
                Err(DataLinkError::ConnectionFailure(e.to_string()))
            }
        }
    }

    async fn connect_to_peer_server(
        &self,
        server_info_receiver: oneshot::Receiver<SocketAddr>,
        handle: &AdhocNetworkHandle,
    ) -> Result<ClientSocket, DataLinkError> {
        log::info!("connect_to_peer_server: waiting to receive peer socket address on server_info_receiver...");
        let remote_addr = server_info_receiver
            .await
            .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?;

        let local_addr = handle.network().lock().await.network_info().get_socket_address(0);
        log::info!("connect_to_peer_server: received peer socket address={remote_addr:?}. Binding local socket on {local_addr:?} and connecting to peer...");
        let udp_socket = self
            .io_context
            .network_io()
            .bind_and_connect(local_addr, remote_addr)
            .map_err(|e| DataLinkError::ConnectionFailure(e.to_string()))?;

        log::info!("connect_to_peer_server: successfully connected UDP client socket to peer on {remote_addr:?}");
        Ok(ClientSocket::Udp(UdpClientSocket::new(
            udp_socket,
            handle.medium(),
            Some(handle.clone()),
        )))
    }
}

/// Represents the collection of established physical sockets and the currently active socket information.
#[derive(Clone)]
pub(in crate::session::data_link) struct ActiveSockets {
    sockets: HashMap<ConnectionId, ClientSocket>,
    active_connection_id: ConnectionId,
    active_medium: ConnectionMedium,
}

impl ActiveSockets {
    pub(in crate::session::data_link) fn new(
        sockets: HashMap<ConnectionId, ClientSocket>,
        active_connection_id: ConnectionId,
        active_medium: ConnectionMedium,
    ) -> Self {
        Self { sockets, active_connection_id, active_medium }
    }
    fn is_adhoc_wifi_medium(medium: ConnectionMedium) -> bool {
        matches!(
            medium,
            ConnectionMedium::WifiDirect { .. }
                | ConnectionMedium::WifiAware
                | ConnectionMedium::WifiHotspot
        )
    }
}

/// Identifies a distinct connection/migration path in the data link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::session::data_link) enum MigrationPath {
    AdhocWifi,
    BleFallback,
}

/// Context containing the established connection state and active socket details.
/// Shared between `ConnectedState`, `WifiMigratingState`, and `BleFallbackState`.
#[derive(Clone)]
pub(in crate::session::data_link) struct ActiveLinkContext {
    pub(in crate::session::data_link) context: Arc<StateContext>,
    pub(in crate::session::data_link) constraints: ConnectionConstraints,
    pub(in crate::session::data_link) connection_info_list: Vec<ConnectionInfo>,
    pub(in crate::session::data_link) migration_initiator: Arc<dyn MediumMigrationInitiator>,
    pub(super) migration_failures: HashMap<MigrationPath, usize>,
    active_sockets: ActiveSockets,
}

impl ActiveLinkContext {
    pub(in crate::session::data_link) fn new(
        context: Arc<StateContext>,
        constraints: ConnectionConstraints,
        connection_info_list: Vec<ConnectionInfo>,
        migration_initiator: Arc<dyn MediumMigrationInitiator>,
        active_sockets: ActiveSockets,
    ) -> Self {
        Self {
            context,
            constraints,
            connection_info_list,
            migration_initiator,
            migration_failures: HashMap::new(),
            active_sockets,
        }
    }

    pub(in crate::session::data_link) fn record_migration_failure(&mut self, path: MigrationPath) {
        *self.migration_failures.entry(path).or_insert(0) += 1;
    }

    pub(in crate::session::data_link) fn is_migration_path_disabled(
        &self,
        path: MigrationPath,
    ) -> bool {
        let count = self.migration_failures.get(&path).cloned().unwrap_or(0);
        count >= 1 // Failure threshold = 1
    }

    pub(in crate::session::data_link) fn reset_migration_failures(&mut self) {
        self.migration_failures.clear();
    }

    pub(super) fn sockets(&self) -> &HashMap<ConnectionId, ClientSocket> {
        &self.active_sockets.sockets
    }

    pub(super) fn active_connection_id(&self) -> ConnectionId {
        self.active_sockets.active_connection_id
    }

    pub(super) fn active_medium(&self) -> ConnectionMedium {
        self.active_sockets.active_medium
    }

    pub(super) fn insert_socket(&mut self, connection_id: ConnectionId, socket: ClientSocket) {
        let _ = self.active_sockets.sockets.insert(connection_id, socket);
    }

    pub(super) fn remove_socket(&mut self, connection_id: ConnectionId) -> Option<ClientSocket> {
        self.active_sockets.sockets.remove(&connection_id)
    }

    pub(super) fn set_active_socket(
        &mut self,
        connection_id: ConnectionId,
        medium: ConnectionMedium,
    ) {
        self.active_sockets.active_connection_id = connection_id;
        self.active_sockets.active_medium = medium;

        // Proactively drop inactive power-hungry ad-hoc Wi-Fi sockets to conserve battery
        self.active_sockets.sockets.retain(|&id, s| {
            id == connection_id || !ActiveSockets::is_adhoc_wifi_medium(s.medium())
        });
    }

    pub(super) fn handle_socket_broken(
        &mut self,
        connection_id: ConnectionId,
    ) -> Option<Box<dyn ClientSideDataLinkState>> {
        let _ = self.remove_socket(connection_id);
        if connection_id == self.active_connection_id() {
            let best_socket =
                self.sockets().iter().max_by_key(|(_, s)| medium_priority(s.medium()));
            if let Some((&new_id, socket)) = best_socket {
                let medium = socket.medium();
                self.set_active_socket(new_id, medium);
                let constraints = self.constraints;
                return Some(
                    Box::new(ConnectedState::new_with_context(self.clone()))
                        .update_connection_constraints(constraints),
                );
            }
            let constraints = self.constraints;
            return Some(
                Box::new(InitialState::new_with_optional_error(
                    self.context.clone(),
                    Some(DataLinkError::ConnectionFailure("Active socket broken".to_string())),
                ))
                .update_connection_constraints(constraints),
            );
        }
        None
    }
}
