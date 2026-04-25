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

use crate::connection::endpoint::protocol::up::messages;
use crate::connection::endpoint::protocol::up::protocol::SharedHttpClient;
use crate::connection::endpoint::protocol::up::utils;
use crate::connection::endpoint::protocol::{
    BwmNegotiationEvent, ClientConnectionMethod, DeviceLinkStatus, ProtocolImplError,
    SignalingChannel, UpgradeCapability, UpgradeResponse,
};
use crate::connection::ConnectionError;
use crate::{AlreadySubscribed, ConnectionConstraints, DiscoveryProtocol};
use async_trait::async_trait;
use http3::v1::Http3Server;
use http3::PeerInfo;
use identity_manager::types::BroadcastSessionId;
use log::info;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

/// The UP signaling channel implementation using HTTP/3 control messages.
pub(crate) enum UpSignalingChannel {
    /// Client-side implementation.
    /// Holds a shared HTTP client to send control messages.
    /// `event_rx` is used to receive control messages (like bandwidth upgrade requests) from the server.
    Client {
        client: SharedHttpClient,
        event_rx: std::sync::Mutex<Option<mpsc::Receiver<BwmNegotiationEvent>>>,
        event_tx: mpsc::Sender<BwmNegotiationEvent>,
        broadcast_session_id: Option<BroadcastSessionId>,
        status_tx: watch::Sender<DeviceLinkStatus>,
        status_rx: watch::Receiver<DeviceLinkStatus>,
    },
    /// Server-side implementation.
    /// Holds a shared HTTP server and peer info to send control messages to a specific client.
    /// `event_rx` is used to receive control messages from the client.
    Server {
        server: Arc<dyn Http3Server>,
        peer_info: PeerInfo,
        event_rx: std::sync::Mutex<Option<mpsc::Receiver<BwmNegotiationEvent>>>,
        status_rx: watch::Receiver<DeviceLinkStatus>,
    },
}
#[async_trait]
impl SignalingChannel for UpSignalingChannel {
    /// Sends an upgrade request control message.
    /// Serializes the `UpgradeCapability` and sends it using the underlying HTTP/3 connection.
    async fn send_upgrade_request(
        &self,
        capability: UpgradeCapability,
        nonce: i64,
    ) -> Result<(), ConnectionError> {
        let msg = messages::serialize_upgrade_request(capability, nonce);
        match self {
            UpSignalingChannel::Client { client, .. } => {
                let client = client.lock().await;
                client.client.send_control_message(&msg).await.map_err(|e| {
                    ConnectionError::ControlMessageError { description: e.to_string() }
                })
            }
            UpSignalingChannel::Server { server, peer_info, .. } => server
                .send_control_message(peer_info.clone(), &msg)
                .await
                .map_err(|e| ConnectionError::ControlMessageError { description: e.to_string() }),
        }
    }

    /// Sends an upgrade response control message.
    /// Serializes the `UpgradeResponse` and sends it using the underlying HTTP/3 connection.
    async fn send_upgrade_response(
        &self,
        response: UpgradeResponse,
    ) -> Result<(), ConnectionError> {
        let msg = messages::serialize_upgrade_response(response);
        match self {
            UpSignalingChannel::Client { client, .. } => {
                let client = client.lock().await;
                client.client.send_control_message(&msg).await.map_err(|e| {
                    ConnectionError::ControlMessageError { description: e.to_string() }
                })
            }
            UpSignalingChannel::Server { server, peer_info, .. } => server
                .send_control_message(peer_info.clone(), &msg)
                .await
                .map_err(|e| ConnectionError::ControlMessageError { description: e.to_string() }),
        }
    }

    /// Sends a medium joined control message.
    /// Serializes the `SocketAddr` and sends it using the underlying HTTP/3 connection.
    async fn send_medium_joined(&self, socket_addr: SocketAddr) -> Result<(), ConnectionError> {
        let msg = messages::serialize_medium_joined(socket_addr);
        match self {
            UpSignalingChannel::Client { client, .. } => {
                let client = client.lock().await;
                client.client.send_control_message(&msg).await.map_err(|e| {
                    ConnectionError::ControlMessageError { description: e.to_string() }
                })
            }
            UpSignalingChannel::Server { server, peer_info, .. } => server
                .send_control_message(peer_info.clone(), &msg)
                .await
                .map_err(|e| ConnectionError::ControlMessageError { description: e.to_string() }),
        }
    }

    /// Returns a receiver for bandwidth negotiation events.
    /// This method allows only one subscriber. Subsequent calls will return `AlreadySubscribed`.
    fn event_receiver(&self) -> Result<mpsc::Receiver<BwmNegotiationEvent>, AlreadySubscribed> {
        match self {
            UpSignalingChannel::Client { event_rx, .. }
            | UpSignalingChannel::Server { event_rx, .. } => {
                let mut lock = event_rx.lock().map_err(|_| AlreadySubscribed {})?;
                lock.take().ok_or(AlreadySubscribed {})
            }
        }
    }

    async fn disconnect(&self) -> Result<(), ConnectionError> {
        todo!()
    }

    /// Reconnects the signaling channel (Client-side only).
    /// Establishes a new HTTP/3 connection using the provided `ClientConnectionMethod` and updates
    /// the shared client instance.
    async fn reconnect(
        &self,
        client_connection_method: ClientConnectionMethod,
    ) -> Result<(), ProtocolImplError> {
        info!("UpSignalingChannel::reconnect called");
        if let UpSignalingChannel::Client {
            client: shared_client,
            event_rx: _event_rx,
            event_tx,
            broadcast_session_id,
            status_tx,
            ..
        } = self
        {
            let mut client = utils::create_http3_client(client_connection_method).await?;

            let _tls_binder = utils::wait_for_connection(&mut client).await?;

            let client_arc: Arc<dyn http3::v1::Http3Client> = Arc::from(client);
            {
                let mut shared_client_lock = shared_client.lock().await;
                if let Some(handle) = shared_client_lock.monitor_handle.take() {
                    handle.abort();
                }
                shared_client_lock.client = client_arc.clone();
                shared_client_lock.response_senders.clear();
                shared_client_lock.buffered_responses.clear();
            }

            let (control_tx, mut control_rx) = mpsc::channel(100);

            // Spawn a new background task to handle events from the NEW HTTP/3 client.
            let monitor_handle = utils::spawn_client_monitor(
                client_arc.clone(),
                shared_client.clone(),
                control_tx,
                status_tx.clone(),
            );

            let _ = status_tx.send(DeviceLinkStatus::Connected);

            {
                let mut shared_client_lock = shared_client.lock().await;
                shared_client_lock.monitor_handle = Some(monitor_handle);
            }

            let bwm_tx = event_tx.clone();

            // Send SessionMigrationRequest to server to migrate the connection.
            if let Some(broadcast_session_id) = broadcast_session_id {
                info!("UpSignalingChannel: Reconnecting with session_id: {broadcast_session_id:?}");

                let msg =
                    messages::serialize_session_migration_request(broadcast_session_id.as_bytes());
                client_arc.send_control_message(&msg).await.map_err(|e| {
                    ProtocolImplError::IoError(format!("Failed to send migration request: {e}"))
                })?;

                // Wait for SessionMigrationResponse
                let migration_result =
                    tokio::time::timeout(std::time::Duration::from_secs(5), async {
                        loop {
                            match control_rx.recv().await {
                                Some(messages::UpControlEvent::SessionMigrationResponse {
                                    success,
                                }) => {
                                    if success {
                                        break Ok(());
                                    } else {
                                        break Err(ProtocolImplError::IoError(
                                            "Session migration failed".into(),
                                        ));
                                    }
                                }
                                Some(messages::UpControlEvent::BwmNegotiationEvent(bwm_event)) => {
                                    let _ = bwm_tx.send(bwm_event).await;
                                }
                                Some(messages::UpControlEvent::PinComparisonEvent(_)) => {
                                    // Ignore the pin comparison event because we don't do it in upgrade channel again.
                                }
                                Some(event) => {
                                    log::warn!(
                                        "Received unexpected event during migration: {event:?}"
                                    );
                                }
                                None => {
                                    break Err(ProtocolImplError::IoError(
                                        "Control channel closed during migration".into(),
                                    ));
                                }
                            }
                        }
                    })
                    .await;

                match migration_result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => return Err(e),
                    Err(_) => {
                        return Err(ProtocolImplError::IoError(
                            "Session migration failed due to timeout".into(),
                        ));
                    }
                }
            }

            // Spawn a task to filter and forward BWM events from the control channel.
            // This task cleans itself up automatically:
            // 1. Upstream disconnects: `control_rx.recv()` returns None if the HTTP/3 connection drops
            //    or if `reconnect()` aborts the monitor handle, dropping the `control_tx` sender.
            // 2. Downstream disconnects: `bwm_tx.send()` fails if the application drops the `bwm_rx`
            //    receiver (e.g. `SignalingChannel` is dropped), causing the loop to break.
            #[allow(clippy::let_underscore_future)]
            let _ = tokio::spawn(async move {
                while let Some(event) = control_rx.recv().await {
                    if let messages::UpControlEvent::BwmNegotiationEvent(bwm_event) = event {
                        if bwm_tx.send(bwm_event).await.is_err() {
                            break;
                        }
                    }
                }
            });

            Ok(())
        } else {
            Err(ProtocolImplError::IoError("Only client can reconnect".to_string()))
        }
    }

    async fn request_connection_constraints_change(
        &mut self,
        _discovery_protocol: DiscoveryProtocol,
        _connection_constraints: ConnectionConstraints,
    ) -> Result<(), ProtocolImplError> {
        todo!()
    }

    fn status(&self) -> watch::Receiver<DeviceLinkStatus> {
        match self {
            UpSignalingChannel::Client { status_rx, .. } => status_rx.clone(),
            UpSignalingChannel::Server { status_rx, .. } => status_rx.clone(),
        }
    }
}
