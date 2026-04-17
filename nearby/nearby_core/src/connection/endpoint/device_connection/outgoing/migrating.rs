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
use crate::connection::endpoint::protocol::{
    AdhocWifiMigrationInitiator, ClientConnectionMethod, ServerInfo, UpgradeCapability,
    UpgradeCredentials, UpgradeResponse,
};
use crate::medium::{MediumManager, MediumManagerExt, NetworkClientConfig, NetworkHostConfig};
use log::warn;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

pub(super) enum AdhocWifiMigrationResult {
    Success { handle: AdhocNetworkHandle, socket_addr: SocketAddr },
    Failure,
}

impl std::fmt::Debug for AdhocWifiMigrationResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdhocWifiMigrationResult::Success { handle, socket_addr } => f
                .debug_struct("Success")
                .field("medium", &handle.medium())
                .field("socket_addr", socket_addr)
                .finish(),
            AdhocWifiMigrationResult::Failure => write!(f, "Failure"),
        }
    }
}

pub(super) async fn migrate_to_adhoc_wifi(
    host_required: bool,
    task_token: CancellationToken,
    adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
    medium_manager: Arc<dyn MediumManager>,
    migration_initiator: AdhocWifiMigrationInitiator,
) -> AdhocWifiMigrationResult {
    let existing_network =
        AdhocNetworkManager::request_existing_network(adhoc_network_manager.clone()).await;

    let capability = if let Some(existing_network) = existing_network {
        match existing_network.request().clone() {
            NetworkRequest::Host(NetworkHostConfig::WifiDirect { ssid, password, frequency }) => {
                UpgradeCapability::HasExistingNetwork(UpgradeCredentials::WifiDirect {
                    ssid,
                    password,
                    frequency: frequency.unwrap_or(0),
                })
            }
            NetworkRequest::Client(_) => {
                warn!("Already a client in an adhoc network, giving up migration");
                return AdhocWifiMigrationResult::Failure;
            }
        }
    } else {
        let caps = medium_manager.get_local_medium_capabilities().await;
        UpgradeCapability::Supported { medium_capabilities: caps, supports_hosting: host_required }
    };

    let nonce = rand::random::<i64>();
    let (upgrade_response, socket_addr_rx) =
        match migration_initiator.request_migration(capability, nonce).await {
            Ok(res) => res,
            Err(e) => {
                warn!("Failed to request migration: {e:?}");
                return AdhocWifiMigrationResult::Failure;
            }
        };

    let handle = match upgrade_response {
        UpgradeResponse::Join => {
            if let Some(handle) =
                AdhocNetworkManager::request_existing_network(adhoc_network_manager.clone()).await
            {
                handle
            } else {
                warn!("Existing network disappeared for Join response");
                return AdhocWifiMigrationResult::Failure;
            }
        }
        UpgradeResponse::Host { credentials } => {
            let request = match credentials {
                UpgradeCredentials::WifiDirect { ssid, password, frequency } => {
                    NetworkRequest::Client(NetworkClientConfig::WifiDirect {
                        ssid,
                        password,
                        frequency,
                    })
                }
                _ => {
                    warn!("Unsupported credentials type in Host response");
                    return AdhocWifiMigrationResult::Failure;
                }
            };
            match AdhocNetworkManager::request_network(
                adhoc_network_manager.clone(),
                request,
                task_token.clone(),
            )
            .await
            {
                Ok(h) => h,
                Err(e) => {
                    warn!("Failed to join network: {e:?}");
                    return AdhocWifiMigrationResult::Failure;
                }
            }
        }
        UpgradeResponse::Client { credentials } => {
            let request = match credentials {
                UpgradeCredentials::WifiDirect { ssid, password, frequency } => {
                    NetworkRequest::Host(NetworkHostConfig::WifiDirect {
                        ssid,
                        password,
                        frequency: Some(frequency),
                    })
                }
                _ => {
                    warn!("Unsupported credentials type in Client response");
                    return AdhocWifiMigrationResult::Failure;
                }
            };
            match AdhocNetworkManager::request_network(
                adhoc_network_manager.clone(),
                request,
                task_token.clone(),
            )
            .await
            {
                Ok(h) => h,
                Err(e) => {
                    warn!("Failed to host network: {e:?}");
                    return AdhocWifiMigrationResult::Failure;
                }
            }
        }
        UpgradeResponse::Reject(reason) => {
            warn!("Migration rejected by peer: {reason:?}",);
            return AdhocWifiMigrationResult::Failure;
        }
    };

    let peer_socket_addr = match tokio::time::timeout(Duration::from_secs(10), socket_addr_rx).await
    {
        Ok(Ok(addr)) => addr,
        _ => {
            warn!("Timed out or failed waiting for peer socket address");
            return AdhocWifiMigrationResult::Failure;
        }
    };

    let local_ip = handle.network().lock().await.network_info().ip_address;
    let method = ClientConnectionMethod::ServerInfo(ServerInfo::Udp {
        server_socket_addr: peer_socket_addr,
        local_ip_addr: Some(local_ip),
    });

    if let Err(e) = migration_initiator.reconnect(method).await {
        warn!("Failed to reconnect after migration: {e:?}");
        return AdhocWifiMigrationResult::Failure;
    }

    AdhocWifiMigrationResult::Success { handle, socket_addr: peer_socket_addr }
}
