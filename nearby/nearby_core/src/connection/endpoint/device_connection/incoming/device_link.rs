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

use crate::connection::endpoint::adhoc_network::{
    AdhocNetworkHandle, AdhocNetworkManager, NetworkRequest,
};
use crate::connection::endpoint::device_connection::incoming::{
    IncomingDeviceLink, IncomingDeviceLinkState,
};
use crate::connection::endpoint::protocol::{
    AdhocWifiMigrationResponder, BwmRejectReason, SignalingChannel, UpgradeCapability,
    UpgradeCredentials, UpgradeResponse,
};
use crate::medium::{
    ConnectionMedium, MediumCapability, MediumManager, NetworkClientConfig, NetworkHostConfig,
    NetworkRole, NetworkType,
};
use async_trait::async_trait;
use log::warn;
use rand::Rng;
use std::mem;
use std::sync::Arc;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

#[allow(unused)]
pub(crate) struct IncomingDeviceLinkImpl {
    inner: DeviceLinkInner,
    state_receiver: watch::Receiver<IncomingDeviceLinkState>,
}

#[allow(unused)]
#[derive(Clone)]
struct DeviceLinkInner {
    state: Arc<AsyncMutex<InternalState>>,
    medium_manager: Arc<dyn MediumManager>,
    adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
    migration_lock: Arc<AsyncMutex<()>>,
    state_sender: watch::Sender<IncomingDeviceLinkState>,
}

#[async_trait]
impl IncomingDeviceLink for IncomingDeviceLinkImpl {
    fn new(
        medium_manager: Arc<dyn MediumManager>,
        adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
        migration_lock: Arc<AsyncMutex<()>>,
    ) -> Self {
        let (state_sender, state_receiver) = watch::channel(IncomingDeviceLinkState::Inactive);
        let inner = DeviceLinkInner {
            state: Arc::new(AsyncMutex::new(InternalState::Inactive)),
            medium_manager,
            adhoc_network_manager,
            migration_lock,
            state_sender,
        };
        Self { inner, state_receiver }
    }

    async fn bind_signaling_channel(
        &mut self,
        connection_medium: ConnectionMedium,
        signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    ) {
        let mut state = self.inner.state.lock().await;
        let original_state = mem::replace(&mut *state, InternalState::Inactive);
        if let InternalState::Inactive = original_state {
            #[allow(clippy::expect_used)]
            let event_receiver = signaling_channel
                .lock()
                .await
                .event_receiver()
                .expect("First subscription, never fails");
            let (migration_responder, migration_event_receiver) =
                AdhocWifiMigrationResponder::new(signaling_channel.clone(), event_receiver);
            let migration_event_receiver = Arc::new(AsyncMutex::new(migration_event_receiver));
            let migrating_monitoring_task =
                self.inner.clone().monitor_upgrade_request(migration_event_receiver.clone());

            *state = InternalState::Connected {
                medium: connection_medium,
                migrating_state: MigratingState::Monitoring { migrating_monitoring_task },
                migration_responder,
                network_handle: None,
                migration_event_receiver,
            };
            self.inner.state_sender.send_modify(|m| *m = (&*state).into());
        } else {
            warn!("Should never reach here, since the signaling channel is already bound.");
            return;
        }
    }

    fn state_receiver(&self) -> watch::Receiver<IncomingDeviceLinkState> {
        self.state_receiver.clone()
    }

    async fn disconnect(&mut self) {
        let mut state = self.inner.state.lock().await;
        let original_state = mem::replace(&mut *state, InternalState::Inactive);
        if let InternalState::Connected { migrating_state, .. } = original_state {
            match migrating_state {
                MigratingState::Monitoring { migrating_monitoring_task } => {
                    migrating_monitoring_task.abort();
                }
                MigratingState::Migrating { cancellation_token, migration_task, .. } => {
                    cancellation_token.cancel();
                    let _ = migration_task.await;
                }
            }
        }
        self.inner.state_sender.send_modify(|m| *m = IncomingDeviceLinkState::Inactive);
    }
}

impl DeviceLinkInner {
    #[allow(unused)]
    fn monitor_upgrade_request(
        self,
        migration_event_receiver: Arc<AsyncMutex<mpsc::Receiver<UpgradeCapability>>>,
    ) -> JoinHandle<()> {
        tokio::task::spawn(async move {
            let mut event_receiver = migration_event_receiver.lock().await;
            while let Some(capability) = event_receiver.recv().await {
                let mut state = self.state.lock().await;
                let original_state = mem::replace(&mut *state, InternalState::Inactive);
                if let InternalState::Connected {
                    medium,
                    migration_responder,
                    migrating_state: MigratingState::Monitoring { .. },
                    network_handle,
                    migration_event_receiver,
                } = original_state
                {
                    let cancellation_token = CancellationToken::new();
                    let migration_task = self.clone().start_migration_negotiation(
                        cancellation_token.child_token(),
                        migration_responder.clone(),
                        capability,
                    );
                    *state = InternalState::Connected {
                        medium,
                        migration_responder,
                        migrating_state: MigratingState::Migrating {
                            cancellation_token,
                            migration_task,
                        },
                        migration_event_receiver,
                        network_handle,
                    };
                    break;
                }
            }
        })
    }

    fn start_migration_negotiation(
        self,
        cancellation_token: CancellationToken,
        migration_responder: AdhocWifiMigrationResponder,
        capability: UpgradeCapability,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let _migration_lock = self.migration_lock.lock().await;
            let Some((handle, target_medium)) =
                self.attempt_migration(cancellation_token, &migration_responder, capability).await
            else {
                self.clone().update_state(migration_responder, None, None).await;
                return;
            };

            self.clone().update_state(migration_responder, Some(handle), Some(target_medium)).await;
        })
    }

    async fn attempt_migration(
        &self,
        cancellation_token: CancellationToken,
        migration_responder: &AdhocWifiMigrationResponder,
        capability: UpgradeCapability,
    ) -> Option<(AdhocNetworkHandle, ConnectionMedium)> {
        let existing_handle =
            AdhocNetworkManager::request_existing_network(self.adhoc_network_manager.clone()).await;

        let (handle, target_medium) = match capability {
            UpgradeCapability::Supported { medium_capabilities, supports_hosting } => {
                if let Some(handle) = existing_handle {
                    if supports_hosting {
                        None
                    } else {
                        self.check_existing_wifi_network(handle, migration_responder).await
                    }
                } else {
                    self.setup_adhoc_wifi_network(
                        cancellation_token,
                        migration_responder,
                        medium_capabilities,
                    )
                    .await
                }
            }
            UpgradeCapability::HasExistingNetwork(credentials) => {
                if existing_handle.is_none() {
                    self.join_network(cancellation_token, credentials, migration_responder).await
                } else {
                    None
                }
            }
        }?;
        let Ok(socket_addr) = handle.host_server().await else {
            return None;
        };

        if migration_responder.send_socket_addr(socket_addr).await.is_err() {
            return None;
        }
        Some((handle, target_medium))
    }

    async fn update_state(
        self,
        migration_responder: AdhocWifiMigrationResponder,
        network_handle: Option<AdhocNetworkHandle>,
        new_medium: Option<ConnectionMedium>,
    ) {
        let mut state = self.state.lock().await;
        if new_medium.is_none()
            && migration_responder
                .respond_migration(UpgradeResponse::Reject(BwmRejectReason::Busy))
                .await
                .is_err()
        {
            warn!("Failed to notify the initiator migration failure.")
        }
        let original_state = mem::replace(&mut *state, InternalState::Inactive);
        if let InternalState::Connected {
            medium,
            migrating_state: MigratingState::Migrating { .. },
            migration_responder,
            migration_event_receiver,
            ..
        } = original_state
        {
            let migrating_monitoring_task =
                self.clone().monitor_upgrade_request(migration_event_receiver.clone());
            *state = InternalState::Connected {
                medium: new_medium.unwrap_or(medium),
                migrating_state: MigratingState::Monitoring { migrating_monitoring_task },
                migration_responder,
                network_handle,
                migration_event_receiver,
            };
            self.state_sender.send_modify(|m| *m = (&*state).into());
        } else {
            *state = original_state;
        }
    }

    async fn setup_adhoc_wifi_network(
        &self,
        cancellation_token: CancellationToken,
        migration_responder: &AdhocWifiMigrationResponder,
        medium_capabilities: Vec<MediumCapability>,
    ) -> Option<(AdhocNetworkHandle, ConnectionMedium)> {
        let wifi_direct_config =
            select_wifi_direct_config(self.medium_manager.clone(), medium_capabilities).await?;
        migration_responder
            .respond_migration(UpgradeResponse::Client {
                credentials: UpgradeCredentials::WifiDirect {
                    ssid: wifi_direct_config.ssid.clone(),
                    password: wifi_direct_config.password.clone(),
                    frequency: wifi_direct_config.frequency,
                },
            })
            .await
            .ok()?;
        let request = NetworkRequest::Client(NetworkClientConfig::WifiDirect {
            ssid: wifi_direct_config.ssid.clone(),
            password: wifi_direct_config.password.clone(),
            frequency: wifi_direct_config.frequency,
        });
        AdhocNetworkManager::request_network(
            self.adhoc_network_manager.clone(),
            request,
            cancellation_token,
        )
        .await
        .ok()
        .map(|handle| (handle, ConnectionMedium::WifiDirect { network_role: NetworkRole::Client }))
    }

    async fn check_existing_wifi_network(
        &self,
        existing_handle: AdhocNetworkHandle,
        migration_responder: &AdhocWifiMigrationResponder,
    ) -> Option<(AdhocNetworkHandle, ConnectionMedium)> {
        let NetworkRequest::Host(NetworkHostConfig::WifiDirect { ssid, password, frequency }) =
            existing_handle.request()
        else {
            return None;
        };
        migration_responder
            .respond_migration(UpgradeResponse::Host {
                credentials: UpgradeCredentials::WifiDirect {
                    ssid: ssid.clone(),
                    password: password.clone(),
                    frequency: frequency.unwrap_or(0),
                },
            })
            .await
            .ok()?;
        Some((existing_handle, ConnectionMedium::WifiDirect { network_role: NetworkRole::Host }))
    }

    async fn join_network(
        &self,
        cancellation_token: CancellationToken,
        remote_credentials: UpgradeCredentials,
        migration_responder: &AdhocWifiMigrationResponder,
    ) -> Option<(AdhocNetworkHandle, ConnectionMedium)> {
        let UpgradeCredentials::WifiDirect { ssid, password, frequency } = remote_credentials
        else {
            return None;
        };

        migration_responder.respond_migration(UpgradeResponse::Join).await.ok()?;

        AdhocNetworkManager::request_network(
            self.adhoc_network_manager.clone(),
            NetworkRequest::Client(NetworkClientConfig::WifiDirect { ssid, password, frequency }),
            cancellation_token,
        )
        .await
        .ok()
        .map(|handle| (handle, ConnectionMedium::WifiDirect { network_role: NetworkRole::Client }))
    }
}

#[derive(Clone)]
struct WifiDirectConfig {
    ssid: String,
    password: String,
    frequency: u32,
}

async fn select_wifi_direct_config(
    medium_manager: Arc<dyn MediumManager>,
    remote_medium_capabilities: Vec<MediumCapability>,
) -> Option<WifiDirectConfig> {
    let (usable_channels, current_ap_frequency) = remote_medium_capabilities
        .iter()
        .map(|c| match c {
            MediumCapability::WifiDirect { usable_channels, current_ap_frequency } => {
                (usable_channels, current_ap_frequency)
            }
        })
        .next()?;
    let frequency = medium_manager
        .select_optimal_wifi_frequency(
            NetworkType::WifiDirect,
            usable_channels,
            *current_ap_frequency,
        )
        .await
        .ok()?;
    let (ssid, password) = generate_wifi_direct_credentials();
    Some(WifiDirectConfig { ssid, password, frequency })
}

fn generate_wifi_direct_credentials() -> (String, String) {
    let random_suffix: String = rand::thread_rng()
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(4)
        .map(char::from)
        .collect();
    let ssid = format!("DIRECT-UP-{random_suffix}");

    let password: String = rand::thread_rng()
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(10)
        .map(char::from)
        .collect();
    (ssid, password)
}

enum InternalState {
    Inactive,
    Connected {
        medium: ConnectionMedium,
        migrating_state: MigratingState,
        migration_responder: AdhocWifiMigrationResponder,
        network_handle: Option<AdhocNetworkHandle>,
        migration_event_receiver: Arc<AsyncMutex<mpsc::Receiver<UpgradeCapability>>>,
    },
}

impl From<&InternalState> for IncomingDeviceLinkState {
    fn from(value: &InternalState) -> Self {
        match value {
            InternalState::Inactive => IncomingDeviceLinkState::Inactive,
            InternalState::Connected { medium, .. } => {
                IncomingDeviceLinkState::Connected { medium: *medium }
            }
        }
    }
}

#[allow(dead_code)]
enum MigratingState {
    Monitoring { migrating_monitoring_task: JoinHandle<()> },
    Migrating { cancellation_token: CancellationToken, migration_task: JoinHandle<()> },
}
