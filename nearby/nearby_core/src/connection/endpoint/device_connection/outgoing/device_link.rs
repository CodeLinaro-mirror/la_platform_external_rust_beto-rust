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

use crate::connection::endpoint::adhoc_network::{AdhocNetworkHandle, AdhocNetworkManager};
use crate::connection::endpoint::device_connection::outgoing::medium_select::{
    pick_best_connection_info, pick_best_migration_path,
};
use crate::connection::endpoint::device_connection::outgoing::migrating::{
    migrate_to_adhoc_wifi, AdhocWifiMigrationResult,
};
use crate::connection::endpoint::device_connection::outgoing::{
    ClientConnectionInfo, OutgoingDeviceLink, OutgoingDeviceLinkState,
};
use crate::connection::endpoint::protocol::{
    AdhocWifiMigrationInitiator, ServerInfo, SignalingChannel,
};
use crate::connection::ConnectionError;
use crate::medium::{
    ConnectionInfo, ConnectionMedium, MediumConnectionRequest, MediumError, MediumManager,
    MediumManagerExt,
};
use crate::ConnectionConstraints;
use async_trait::async_trait;
use log::{info, warn};
use std::mem;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub(crate) struct OutgoingDeviceLinkImpl {
    inner: Arc<AsyncMutex<DeviceLinkInner>>,
    state_receiver: watch::Receiver<OutgoingDeviceLinkState>,
}

struct DeviceLinkInner {
    state: InternalState,
    connection_info_list: Vec<ConnectionInfo>,
    medium_manager: Arc<dyn MediumManager>,
    adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
    migration_lock: Arc<AsyncMutex<()>>,
    state_sender: watch::Sender<OutgoingDeviceLinkState>,
}

#[async_trait]
impl OutgoingDeviceLink for OutgoingDeviceLinkImpl {
    fn new(
        medium_manager: Arc<dyn MediumManager>,
        adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
        migration_lock: Arc<AsyncMutex<()>>,
        connection_info_list: Vec<ConnectionInfo>,
    ) -> Self {
        let (state_sender, state_receiver) = watch::channel(OutgoingDeviceLinkState::None);
        let inner = DeviceLinkInner {
            state: InternalState::None,
            connection_info_list,
            medium_manager,
            adhoc_network_manager,
            migration_lock,
            state_sender,
        };
        Self { inner: Arc::new(AsyncMutex::new(inner)), state_receiver }
    }

    async fn update_constraints(
        &mut self,
        updated_connection_constraints: ConnectionConstraints,
    ) -> Result<(), ConnectionError> {
        let mut inner = self.inner.lock().await;
        let original_state = mem::replace(&mut inner.state, InternalState::None);
        match original_state {
            InternalState::None
            | InternalState::Failed { .. }
            | InternalState::PendingConnectionInfo { .. } => {
                match inner
                    .attempt_connect(updated_connection_constraints, None, Arc::clone(&self.inner))
                    .await
                {
                    Ok(new_state) => {
                        inner.update_state(new_state);
                        Ok(())
                    }
                    Err(e) => {
                        if matches!(e, ConnectionError::DeviceNotConnectable) {
                            inner.update_state(InternalState::PendingConnectionInfo {
                                connection_constraints: updated_connection_constraints,
                            });
                            // Don't error out, just wait.
                            Ok(())
                        } else {
                            inner.update_state(InternalState::Failed { e: e.clone() });
                            Err(e)
                        }
                    }
                }
            }
            InternalState::Connecting { connecting_context, .. } => {
                inner.state = InternalState::Connecting {
                    connection_constraints: updated_connection_constraints,
                    connecting_context,
                };
                Ok(())
            }
            InternalState::PhysicalLinkEstablished { established_connection_context, .. } => {
                inner.state = InternalState::PhysicalLinkEstablished {
                    connection_constraints: updated_connection_constraints,
                    established_connection_context,
                };
                Ok(())
            }
            InternalState::Connected {
                established_connection_context,
                migration_initiator,
                migrating_process,
                ..
            } => {
                let updated_state = inner
                    .check_constraints(
                        self.inner.clone(),
                        updated_connection_constraints,
                        established_connection_context,
                        migration_initiator,
                        migrating_process,
                    )
                    .await;
                inner.update_state(updated_state);
                Ok(())
            }
        }
    }

    async fn bind_signaling_channel(
        &mut self,
        signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    ) {
        info!("Outgoing signaling channel bind");
        let mut inner = self.inner.lock().await;
        if let InternalState::PhysicalLinkEstablished {
            established_connection_context,
            connection_constraints,
        } = mem::replace(&mut inner.state, InternalState::None)
        {
            #[allow(clippy::expect_used)]
            let event_receiver = signaling_channel
                .lock()
                .await
                .event_receiver()
                .expect("First subscription, never fails");
            let migration_initiator =
                AdhocWifiMigrationInitiator::new(signaling_channel, event_receiver);
            let updated_state = inner
                .check_constraints_without_migrating(
                    self.inner.clone(),
                    connection_constraints,
                    established_connection_context,
                    migration_initiator,
                )
                .await;
            inner.update_state(updated_state);
        }
    }

    async fn notify_medium_failed(&mut self) {
        let mut inner = self.inner.lock().await;
        let original_state = mem::replace(&mut inner.state, InternalState::None);
        let InternalState::Connected {
            connection_constraints,
            migration_initiator,
            migrating_process,
            ..
        } = original_state
        else {
            warn!("Should never reach here, since there is no connection.");
            return;
        };

        match migrating_process {
            MigratingProcess::None => {}
            MigratingProcess::AdhocWifiSetup { cancellation_token, migration_task } => {
                cancellation_token.cancel();
                let _ = migration_task.await;
            }
            MigratingProcess::ConnectDirectly { connecting_context } => {
                connecting_context.cancellation_token.cancel();
                let _ = connecting_context.connection_task.await;
            }
        }
        let updated_state = inner
            .attempt_connect(connection_constraints, Some(migration_initiator), self.inner.clone())
            .await;
        match updated_state {
            Ok(updated_state) => {
                inner.update_state(updated_state);
            }
            Err(e) => {
                inner.update_state(InternalState::Failed { e });
            }
        }
    }

    async fn update_connection_info(&mut self, connection_info_list: Vec<ConnectionInfo>) {
        info!("Connection Info List is updated: {connection_info_list:?}");
        let mut inner = self.inner.lock().await;
        inner.connection_info_list = connection_info_list;
        let original_state = mem::replace(&mut inner.state, InternalState::None);
        let has_mdns_connection_info = inner
            .connection_info_list
            .iter()
            .any(|info| matches!(info, ConnectionInfo::Tcp { .. } | ConnectionInfo::Udp { .. }));

        match original_state {
            InternalState::None => {
                if inner.connection_info_list.is_empty() {
                    inner.update_state(InternalState::Failed {
                        e: ConnectionError::DeviceNotConnectable,
                    });
                }
            }
            InternalState::PendingConnectionInfo { connection_constraints } => {
                if !inner.connection_info_list.is_empty() {
                    let updated_state = inner
                        .attempt_connect(connection_constraints, None, self.inner.clone())
                        .await;
                    match updated_state {
                        Ok(state) => inner.update_state(state),
                        Err(e) => inner.update_state(InternalState::Failed { e }),
                    }
                } else {
                    inner.state = InternalState::PendingConnectionInfo { connection_constraints };
                }
            }
            InternalState::Failed { .. } => {
                if !inner.connection_info_list.is_empty() {
                    inner.update_state(InternalState::None);
                }
            }
            InternalState::Connecting { connection_constraints, connecting_context } => {
                if !has_mdns_connection_info {
                    inner.state =
                        InternalState::Connecting { connection_constraints, connecting_context };
                    return;
                };
                if !connecting_context.targeted_medium.high_bandwidth() {
                    connecting_context.cancellation_token.cancel();
                    let _ = connecting_context.connection_task.await;
                    let updated_state = inner
                        .attempt_connect(
                            connection_constraints,
                            connecting_context.broken_migration_initiator,
                            self.inner.clone(),
                        )
                        .await;
                    match updated_state {
                        Ok(updated_state) => {
                            inner.update_state(updated_state);
                        }
                        Err(e) => {
                            inner.update_state(InternalState::Failed { e });
                        }
                    }
                }
            }
            InternalState::PhysicalLinkEstablished { .. } => {
                inner.update_state(original_state);
            }
            InternalState::Connected {
                connection_constraints,
                established_connection_context,
                migration_initiator,
                migrating_process,
            } => {
                let updated_state = inner
                    .check_constraints(
                        self.inner.clone(),
                        connection_constraints,
                        established_connection_context,
                        migration_initiator,
                        migrating_process,
                    )
                    .await;

                inner.update_state(updated_state);
            }
        }
    }

    fn state_receiver(&self) -> watch::Receiver<OutgoingDeviceLinkState> {
        self.state_receiver.clone()
    }

    async fn disconnect(&mut self) {
        let mut inner = self.inner.lock().await;
        match mem::replace(&mut inner.state, InternalState::None) {
            InternalState::Connecting { connecting_context, .. } => {
                connecting_context.cancellation_token.cancel();
                let _ = connecting_context.connection_task.await;
            }
            InternalState::Connected {
                migrating_process: MigratingProcess::ConnectDirectly { connecting_context },
                ..
            } => {
                connecting_context.cancellation_token.cancel();
                let _ = connecting_context.connection_task.await;
            }
            InternalState::Connected {
                migrating_process:
                    MigratingProcess::AdhocWifiSetup { migration_task, cancellation_token },
                ..
            } => {
                cancellation_token.cancel();
                let _ = migration_task.await;
            }
            _ => {}
        }
        inner.update_state(InternalState::None);
    }
}

impl DeviceLinkInner {
    async fn attempt_connect(
        &self,
        connection_constraints: ConnectionConstraints,
        broken_migration_initiator: Option<AdhocWifiMigrationInitiator>,
        inner: Arc<AsyncMutex<DeviceLinkInner>>,
    ) -> Result<InternalState, ConnectionError> {
        let connection_info = pick_best_connection_info(&self.connection_info_list)
            .ok_or(ConnectionError::DeviceNotConnectable)?;
        let connection_result = Self::connect_directly(connection_info, inner.clone());
        match connection_result {
            ConnectionResolution::Ready { medium, client_connection_info } => {
                if let Some(migration_initiator) = broken_migration_initiator {
                    match migration_initiator
                        .reconnect(client_connection_info.to_client_connection_method())
                        .await
                    {
                        Ok(_) => Ok(InternalState::Connected {
                            connection_constraints,
                            established_connection_context: EstablishedConnectionContext {
                                medium,
                                client_connection_info,
                                _adhoc_network_handle: None,
                            },
                            migrating_process: MigratingProcess::None,
                            migration_initiator,
                        }),
                        Err(e) => Ok(InternalState::Failed {
                            e: ConnectionError::ControlMessageError { description: e.to_string() },
                        }),
                    }
                } else {
                    Ok(InternalState::PhysicalLinkEstablished {
                        connection_constraints,
                        established_connection_context: EstablishedConnectionContext {
                            medium,
                            client_connection_info,
                            _adhoc_network_handle: None,
                        },
                    })
                }
            }
            ConnectionResolution::Connecting { medium, cancellation_token, connection_task } => {
                Ok(InternalState::Connecting {
                    connection_constraints,
                    connecting_context: ConnectingContext {
                        targeted_medium: medium,
                        cancellation_token,
                        broken_migration_initiator,
                        connection_task,
                    },
                })
            }
        }
    }

    fn connect_directly(
        connection_info: ConnectionInfo,
        inner: Arc<AsyncMutex<DeviceLinkInner>>,
    ) -> ConnectionResolution {
        match &connection_info {
            ConnectionInfo::Tcp { ip_addr, port } => {
                let server_socket_addr = SocketAddr::new(*ip_addr, *port);
                ConnectionResolution::Ready {
                    medium: connection_info.medium(),
                    client_connection_info: ClientConnectionInfo::ServerInfo(ServerInfo::Tcp {
                        server_socket_addr,
                        local_ip_addr: None,
                    }),
                }
            }
            ConnectionInfo::Udp { ip_addr, port } => {
                let server_socket_addr = SocketAddr::new(*ip_addr, *port);
                ConnectionResolution::Ready {
                    medium: connection_info.medium(),
                    client_connection_info: ClientConnectionInfo::ServerInfo(ServerInfo::Udp {
                        server_socket_addr,
                        local_ip_addr: None,
                    }),
                }
            }
            ConnectionInfo::BleGatt { .. } | ConnectionInfo::BleL2cap { .. } => {
                let request = match &connection_info {
                    ConnectionInfo::BleGatt { identifier } => {
                        MediumConnectionRequest::BleGatt { identifier: *identifier }
                    }
                    ConnectionInfo::BleL2cap { identifier, psm } => {
                        MediumConnectionRequest::BleL2cap { identifier: *identifier, psm: *psm }
                    }
                    _ => unreachable!(),
                };
                let cancellation_token = CancellationToken::new();
                let task_token = cancellation_token.clone();
                let inner_clone = inner.clone();
                let info_clone = connection_info.clone();
                let connection_task = tokio::spawn(async move {
                    let medium_manager = { inner_clone.lock().await.medium_manager.clone() };
                    let connection_result = medium_manager.connect(request, task_token).await;
                    match connection_result {
                        Ok(socket) => {
                            Self::on_physical_link_established(
                                inner_clone,
                                info_clone.medium(),
                                ClientConnectionInfo::Socket(socket.into()),
                            )
                            .await;
                        }
                        Err(e) => {
                            Self::on_physical_link_establishing_failed(inner_clone, info_clone, e)
                                .await;
                        }
                    }
                });

                ConnectionResolution::Connecting {
                    medium: connection_info.medium(),
                    cancellation_token,
                    connection_task,
                }
            }
        }
    }

    async fn on_physical_link_established(
        inner: Arc<AsyncMutex<DeviceLinkInner>>,
        medium: ConnectionMedium,
        client_connection_info: ClientConnectionInfo,
    ) {
        let mut inner_lock = inner.lock().await;
        let original_state = mem::replace(&mut inner_lock.state, InternalState::None);
        match original_state {
            InternalState::Connecting { connection_constraints, connecting_context } => {
                if let Some(migration_initiator) = connecting_context.broken_migration_initiator {
                    info!("[DeviceLink] Re-establishing signaling channel to {client_connection_info:?} via {medium:?}");
                    match migration_initiator
                        .reconnect(client_connection_info.to_client_connection_method())
                        .await
                    {
                        Ok(_) => {
                            info!("[DeviceLink] Signaling channel re-established successfully");
                            let updated_state = inner_lock
                                .check_constraints_without_migrating(
                                    inner.clone(),
                                    connection_constraints,
                                    EstablishedConnectionContext {
                                        medium,
                                        client_connection_info,
                                        _adhoc_network_handle: None,
                                    },
                                    migration_initiator,
                                )
                                .await;

                            inner_lock.update_state(updated_state);
                        }
                        Err(e) => {
                            warn!("[DeviceLink] Signaling channel re-establishment failed: {e:?}");
                            inner_lock.update_state(InternalState::Failed {
                                e: ConnectionError::ControlMessageError {
                                    description: e.to_string(),
                                },
                            });
                        }
                    }
                } else {
                    info!("[DeviceLink] Physical link established via {medium:?}");
                    inner_lock.update_state(InternalState::PhysicalLinkEstablished {
                        connection_constraints,
                        established_connection_context: EstablishedConnectionContext {
                            medium,
                            client_connection_info,
                            _adhoc_network_handle: None,
                        },
                    });
                }
            }
            InternalState::Connected {
                connection_constraints,
                established_connection_context,
                migration_initiator,
                migrating_process: MigratingProcess::ConnectDirectly { .. },
            } => {
                if migration_initiator
                    .reconnect(client_connection_info.to_client_connection_method())
                    .await
                    .is_ok()
                {
                    let updated_state = inner_lock
                        .check_constraints_without_migrating(
                            inner.clone(),
                            connection_constraints,
                            EstablishedConnectionContext {
                                medium,
                                client_connection_info,
                                _adhoc_network_handle: None,
                            },
                            migration_initiator,
                        )
                        .await;

                    inner_lock.update_state(updated_state);
                } else {
                    inner_lock.update_state(InternalState::Connected {
                        connection_constraints,
                        established_connection_context,
                        migration_initiator,
                        migrating_process: MigratingProcess::None,
                    });
                }
            }
            _ => {}
        }
    }

    async fn on_physical_link_establishing_failed(
        inner: Arc<AsyncMutex<DeviceLinkInner>>,
        connection_info: ConnectionInfo,
        e: MediumError,
    ) {
        let mut inner = inner.lock().await;
        let original_state = mem::replace(&mut inner.state, InternalState::None);
        match original_state {
            InternalState::Connecting { .. } => {
                inner.update_state(InternalState::Failed {
                    e: ConnectionError::ConnectionFailed {
                        info: connection_info,
                        description: e.to_string(),
                    },
                });
            }
            InternalState::Connected {
                connection_constraints,
                established_connection_context,
                migration_initiator,
                migrating_process: MigratingProcess::ConnectDirectly { connecting_context },
            } => {
                warn!(
                    "Connecting through {:?} failed. Stay on original medium {:?}.",
                    connecting_context.targeted_medium, established_connection_context.medium
                );
                inner.update_state(InternalState::Connected {
                    connection_constraints,
                    established_connection_context,
                    migration_initiator,
                    migrating_process: MigratingProcess::None,
                });
            }
            _ => {
                inner.state = original_state;
            }
        }
    }

    async fn check_constraints(
        &self,
        inner: Arc<AsyncMutex<DeviceLinkInner>>,
        connection_constraints: ConnectionConstraints,
        established_connection_context: EstablishedConnectionContext,
        migration_initiator: AdhocWifiMigrationInitiator,
        migrating_process: MigratingProcess,
    ) -> InternalState {
        match migrating_process {
            MigratingProcess::None => {
                self.check_constraints_without_migrating(
                    inner,
                    connection_constraints,
                    established_connection_context,
                    migration_initiator,
                )
                .await
            }
            MigratingProcess::AdhocWifiSetup { cancellation_token, migration_task } => {
                if established_connection_context.medium.meet_constraints(connection_constraints) {
                    cancellation_token.cancel();
                    let _ = migration_task.await;
                    self.check_constraints_without_migrating(
                        inner,
                        connection_constraints,
                        established_connection_context,
                        migration_initiator,
                    )
                    .await
                } else {
                    // Keeps the migration process.
                    InternalState::Connected {
                        connection_constraints,
                        established_connection_context,
                        migration_initiator,
                        migrating_process: MigratingProcess::AdhocWifiSetup {
                            cancellation_token,
                            migration_task,
                        },
                    }
                }
            }
            MigratingProcess::ConnectDirectly { connecting_context } => {
                if connecting_context.targeted_medium.meet_constraints(connection_constraints)
                    && (connecting_context.targeted_medium.high_bandwidth()
                        || !self.connection_info_list.iter().any(|info| {
                            matches!(info, ConnectionInfo::Udp { .. } | ConnectionInfo::Tcp { .. })
                        }))
                {
                    // Keep the migration process.
                    InternalState::Connected {
                        connection_constraints,
                        established_connection_context,
                        migration_initiator,
                        migrating_process: MigratingProcess::ConnectDirectly { connecting_context },
                    }
                } else {
                    connecting_context.cancellation_token.cancel();
                    let _ = connecting_context.connection_task.await;
                    self.check_constraints_without_migrating(
                        inner,
                        connection_constraints,
                        established_connection_context,
                        migration_initiator,
                    )
                    .await
                }
            }
        }
    }

    async fn check_constraints_without_migrating(
        &self,
        inner: Arc<AsyncMutex<DeviceLinkInner>>,
        connection_constraints: ConnectionConstraints,
        mut established_connection_context: EstablishedConnectionContext,
        migration_initiator: AdhocWifiMigrationInitiator,
    ) -> InternalState {
        let migration_path = pick_best_migration_path(
            &self.connection_info_list,
            connection_constraints,
            established_connection_context.medium,
        );

        let current_medium = established_connection_context.medium;
        info!("[DeviceLink] Constraint check: {current_medium:?}, constraints={connection_constraints:?}, path={migration_path:?}");

        let migrating_process = match migration_path {
            MediumMigrationPath::NoAction => MigratingProcess::None,
            MediumMigrationPath::ConnectDirectly => {
                match pick_best_connection_info(&self.connection_info_list) {
                    Some(connection_info) => {
                        let connection_resolution =
                            Self::connect_directly(connection_info, inner.clone());
                        match connection_resolution {
                            ConnectionResolution::Ready { medium, client_connection_info } => {
                                info!("[DeviceLink] Direct connect ready. Reconnecting signaling channel to {client_connection_info:?} via {medium:?}");
                                if migration_initiator
                                    .reconnect(client_connection_info.to_client_connection_method())
                                    .await
                                    .is_ok()
                                {
                                    info!("[DeviceLink] Signaling channel reconnected on new medium {medium:?}");
                                    established_connection_context.medium = medium;
                                } else {
                                    warn!("[DeviceLink] Signaling channel reconnect failed during direct migration");
                                }
                                MigratingProcess::None
                            }
                            ConnectionResolution::Connecting {
                                medium,
                                cancellation_token,
                                connection_task,
                            } => {
                                info!("[DeviceLink] Direct migration in progress via {medium:?}");
                                MigratingProcess::ConnectDirectly {
                                    connecting_context: ConnectingContext {
                                        targeted_medium: medium,
                                        cancellation_token,
                                        broken_migration_initiator: None,
                                        connection_task,
                                    },
                                }
                            }
                        }
                    }

                    None => {
                        warn!("[DeviceLink] Migration path is ConnectDirectly, but no connection info available");
                        MigratingProcess::None
                    }
                }
            }
            MediumMigrationPath::MigrateToAdhocWifi { host_required } => {
                let local_caps = self.medium_manager.get_local_medium_capabilities().await;
                if local_caps.is_empty() {
                    warn!("[DeviceLink] Adhoc migration required, but local medium capabilities are empty");
                    MigratingProcess::None
                } else {
                    info!("[DeviceLink] Starting Adhoc WiFi migration (host_required={host_required})");
                    let (cancellation_token, migration_task) = self.migrate_to_adhoc_wifi(
                        host_required,
                        inner.clone(),
                        migration_initiator.clone(),
                    );
                    MigratingProcess::AdhocWifiSetup { cancellation_token, migration_task }
                }
            }
        };
        InternalState::Connected {
            connection_constraints,
            established_connection_context,
            migration_initiator,
            migrating_process,
        }
    }

    fn migrate_to_adhoc_wifi(
        &self,
        host_required: bool,
        inner: Arc<AsyncMutex<DeviceLinkInner>>,
        migration_initiator: AdhocWifiMigrationInitiator,
    ) -> (CancellationToken, JoinHandle<()>) {
        let cancellation_token = CancellationToken::new();
        let task_token = cancellation_token.child_token();
        let medium_manager = self.medium_manager.clone();
        let adhoc_network_manager = self.adhoc_network_manager.clone();
        let migration_lock = self.migration_lock.clone();
        let migration_task = tokio::spawn(async move {
            // To support one-to-many concurrent Adhoc Wi-Fi networking, we need to use the lock
            // to guarantee that only one process is working on the migration.
            info!("[DeviceLink] Adhoc migration task spawned. Waiting for migration lock...");
            let _lock = migration_lock.lock().await;
            info!("[DeviceLink] Migration lock acquired. Calling migrate_to_adhoc_wifi helper...");
            let migration_result = migrate_to_adhoc_wifi(
                host_required,
                task_token,
                adhoc_network_manager,
                medium_manager,
                migration_initiator.clone(),
            )
            .await;
            info!("[DeviceLink] Adhoc migration result: {migration_result:?}");
            let mut inner_lock = inner.lock().await;
            let original_state = mem::replace(&mut inner_lock.state, InternalState::None);
            let updated_state = if let InternalState::Connected {
                connection_constraints,
                established_connection_context,
                migration_initiator,
                migrating_process: MigratingProcess::AdhocWifiSetup { .. },
            } = original_state
            {
                if let AdhocWifiMigrationResult::Success { handle, socket_addr } = migration_result
                {
                    info!(
                        "[DeviceLink] Adhoc migration SUCCESS. Updating state with new IP context."
                    );
                    let local_ip = handle.network().lock().await.network_info().ip_address;
                    let established_connection_context = EstablishedConnectionContext {
                        medium: handle.medium(),
                        client_connection_info: ClientConnectionInfo::ServerInfo(ServerInfo::Udp {
                            server_socket_addr: socket_addr,
                            local_ip_addr: Some(local_ip),
                        }),
                        _adhoc_network_handle: Some(handle),
                    };

                    InternalState::Connected {
                        connection_constraints,
                        established_connection_context,
                        migration_initiator,
                        migrating_process: MigratingProcess::None,
                    }
                } else {
                    warn!("[DeviceLink] Adhoc migration helper did not return Success. Falling back to original state.");
                    InternalState::Connected {
                        connection_constraints,
                        established_connection_context,
                        migration_initiator,
                        migrating_process: MigratingProcess::None,
                    }
                }
            } else {
                info!("[DeviceLink] State changed during migration, discarding result.");
                original_state
            };
            inner_lock.update_state(updated_state);
        });
        (cancellation_token, migration_task)
    }

    fn update_state(&mut self, state: InternalState) {
        let previous_state = &self.state;
        info!("[DeviceLink] Internal state transition: {previous_state:?} -> {state:?}");
        self.state_sender.send_modify(|m| *m = (&state).into());
        self.state = state;
    }
}

#[derive(Debug)]
struct EstablishedConnectionContext {
    medium: ConnectionMedium,
    client_connection_info: ClientConnectionInfo,
    _adhoc_network_handle: Option<AdhocNetworkHandle>,
}

#[derive(Debug)]
struct ConnectingContext {
    targeted_medium: ConnectionMedium,
    cancellation_token: CancellationToken,
    broken_migration_initiator: Option<AdhocWifiMigrationInitiator>,
    connection_task: JoinHandle<()>,
}

#[derive(Debug)]
enum MigratingProcess {
    None,
    AdhocWifiSetup { cancellation_token: CancellationToken, migration_task: JoinHandle<()> },
    ConnectDirectly { connecting_context: ConnectingContext },
}

#[derive(Debug)]
enum InternalState {
    None,
    Failed {
        e: ConnectionError,
    },
    PendingConnectionInfo {
        connection_constraints: ConnectionConstraints,
    },
    Connecting {
        connection_constraints: ConnectionConstraints,
        connecting_context: ConnectingContext,
    },
    PhysicalLinkEstablished {
        connection_constraints: ConnectionConstraints,
        established_connection_context: EstablishedConnectionContext,
    },
    Connected {
        connection_constraints: ConnectionConstraints,
        established_connection_context: EstablishedConnectionContext,
        migration_initiator: AdhocWifiMigrationInitiator,
        migrating_process: MigratingProcess,
    },
}
impl From<&InternalState> for OutgoingDeviceLinkState {
    fn from(value: &InternalState) -> Self {
        match value {
            InternalState::None => OutgoingDeviceLinkState::None,
            InternalState::PendingConnectionInfo { .. } => OutgoingDeviceLinkState::None,
            InternalState::Failed { e } => OutgoingDeviceLinkState::Failed { e: e.clone() },
            InternalState::Connecting { .. } => OutgoingDeviceLinkState::Connecting,
            InternalState::PhysicalLinkEstablished {
                established_connection_context:
                    EstablishedConnectionContext { medium, client_connection_info, .. },
                ..
            } => OutgoingDeviceLinkState::PhysicalLinkEstablished {
                medium: *medium,
                client_connection_info: client_connection_info.clone(),
            },
            InternalState::Connected {
                established_connection_context:
                    EstablishedConnectionContext { medium, client_connection_info, .. },
                migrating_process,
                ..
            } => OutgoingDeviceLinkState::Connected {
                medium: *medium,
                client_connection_info: client_connection_info.clone(),
                best_effort: matches!(migrating_process, MigratingProcess::None),
            },
        }
    }
}

#[allow(unused)]
enum ConnectionResolution {
    Ready {
        medium: ConnectionMedium,
        client_connection_info: ClientConnectionInfo,
    },
    Connecting {
        medium: ConnectionMedium,
        cancellation_token: CancellationToken,
        connection_task: JoinHandle<()>,
    },
}

#[derive(Debug)]
pub(super) enum MediumMigrationPath {
    /// No action is needed; the current medium satisfies all constraints.
    NoAction,
    /// A direct connection (e.g., via mDNS discovered IP) is available and preferred.
    ConnectDirectly,
    /// A migration (upgrade) to an ad-hoc network (e.g., WiFi Direct) is required.
    MigrateToAdhocWifi { host_required: bool },
}
