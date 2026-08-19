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

use super::client::ClientPeerTransportImpl;
use super::server::ServerPeerTransportImpl;
use super::{
    AuthContext, AuthLevel, BroadcastRequester, ClientPeerTransport, HttpRequestReceiver,
    HttpRequestSender, IncomingPeerConnection, IncomingQuicConnection, QuicConnectionFactory,
    ServerPeerTransport, ServerSocketId, TransportError, TransportFactory,
};
use crate::medium::ServerSocket;
use crate::service_registration::ActiveServiceConfig;
use crate::DeviceInfo;
use async_trait::async_trait;
use identity_codec::api::Codec;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use tokio::sync::{mpsc, watch};
use unified_protocol_common::ServiceId;

use crate::session::SessionError;
use unified_protocol_common::NetworkIO;

/// Implementation of the [`TransportFactory`] trait.
pub(crate) struct TransportFactoryImpl {
    codec: Arc<dyn Codec>,
    active_service_config_receiver: watch::Receiver<HashMap<ServiceId, ActiveServiceConfig>>,
    quic_connection_factory: Arc<dyn QuicConnectionFactory>,
    incoming_tx: mpsc::Sender<IncomingPeerConnection>,
    incoming_rx: Option<mpsc::Receiver<IncomingPeerConnection>>,
    server_tasks: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
}

impl Drop for TransportFactoryImpl {
    fn drop(&mut self) {
        if let Ok(mut tasks) = self.server_tasks.lock() {
            for task in tasks.drain(..) {
                task.abort();
            }
        }
    }
}

impl TransportFactoryImpl {
    /// Creates a new `TransportFactoryImpl`.
    #[allow(dead_code)]
    pub(crate) fn new(
        codec: Arc<dyn Codec>,
        active_service_config_receiver: watch::Receiver<HashMap<ServiceId, ActiveServiceConfig>>,
        quic_connection_factory: Arc<dyn QuicConnectionFactory>,
    ) -> Self {
        let (incoming_tx, incoming_rx) = mpsc::channel(100);
        Self {
            codec,
            active_service_config_receiver,
            quic_connection_factory,
            incoming_tx,
            incoming_rx: Some(incoming_rx),
            server_tasks: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

#[async_trait]
impl TransportFactory for TransportFactoryImpl {
    fn get_client_peer_transport(
        &self,
        request_sender: Arc<dyn HttpRequestSender>,
    ) -> Box<dyn ClientPeerTransport> {
        Box::new(ClientPeerTransportImpl::new(request_sender))
    }

    fn get_server_peer_transport(
        &self,
        request_rx: HttpRequestReceiver,
    ) -> Box<dyn ServerPeerTransport> {
        Box::new(ServerPeerTransportImpl::new(request_rx))
    }

    async fn setup_transport_server(
        &self,
        socket_id: ServerSocketId,
        server_socket: ServerSocket,
    ) -> Result<(), TransportError> {
        let mut conn_rx = self.quic_connection_factory.listen_to_server_socket(server_socket);
        let incoming_tx = self.incoming_tx.clone();
        let codec = self.codec.clone();

        let task = tokio::spawn(async move {
            while let Some(quic_conn) = conn_rx.recv().await {
                let incoming_tx = incoming_tx.clone();
                let codec = codec.clone();

                let _incoming_connection_monitor_task = tokio::spawn(async move {
                    handle_incoming_connection_handshake(quic_conn, codec, socket_id, incoming_tx)
                        .await;
                });
            }
        });

        if let Ok(mut tasks) = self.server_tasks.lock() {
            tasks.retain(|t| !t.is_finished());
            tasks.push(task);
        }

        Ok(())
    }

    fn take_incoming_peer_connection_receiver(
        &mut self,
    ) -> Option<mpsc::Receiver<IncomingPeerConnection>> {
        self.incoming_rx.take()
    }
}

async fn handle_incoming_connection_handshake(
    quic_conn: Box<dyn IncomingQuicConnection>,
    codec: Arc<dyn Codec>,
    socket_id: ServerSocketId,
    incoming_tx: mpsc::Sender<IncomingPeerConnection>,
) {
    let control_channel = Arc::new(super::control::ControlChannel::new(None, None));
    let broadcast_requester = super::control::BroadcastRequesterImpl::new(control_channel);

    let broadcasts = match broadcast_requester.request_broadcasts(vec![]).await {
        Ok(b) => b,
        Err(e) => {
            log::warn!("setup_transport_server: Failed to request broadcast info: {e:?}");
            return;
        }
    };

    let Some(first_broadcast) = broadcasts.first() else {
        log::warn!("setup_transport_server: Peer returned empty broadcast info");
        return;
    };

    let (device_unique_id, device_info) = match codec.decode(&first_broadcast.broadcast_payload) {
        Ok(identity_codec::api::DecodingResult::Decoded {
            device_unique_id,
            visibility_scope,
            decoded_device_info,
            ..
        }) => {
            let info = DeviceInfo::new(
                0,
                decoded_device_info.device_name.raw_device_name().to_string(),
                decoded_device_info.device_name.is_truncated(),
                decoded_device_info.device_image_url,
                decoded_device_info.device_type,
                visibility_scope,
            );
            (device_unique_id, info)
        }
        Ok(_res) => {
            log::error!("setup_transport_server: cannot decode device info.");
            return;
        }
        Err(e) => {
            log::error!("setup_transport_server: Failed to decode broadcast payload: {e:?}");
            return;
        }
    };

    let incoming_peer = IncomingPeerConnection {
        device_unique_id,
        device_info,
        server_socket_id: socket_id,
        quic_connection: quic_conn,
    };

    let _ = incoming_tx.send(incoming_peer).await;
}
