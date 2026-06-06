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

#![allow(
    dead_code,
    unused_variables,
    clippy::type_complexity,
    clippy::let_underscore_future,
    clippy::unwrap_used
)]

use crate::connection::endpoint::protocol::up::messages::UP_DATA_PATH;
use crate::connection::endpoint::protocol::up::protocol::SharedHttpClient;
use crate::connection::endpoint::protocol::up::sender::UpPayloadSender;
use crate::connection::endpoint::protocol::{
    IncomingTransferEvent, ServiceConnection, SignalingChannel,
};
use crate::connection::endpoint::ChannelCloseSource;
use crate::connection::ConnectionError;
use crate::{AlreadySubscribed, DiscoveryProtocol, OutgoingTransferState, Payload, PayloadId};
use async_trait::async_trait;
use common::data_elements::ServiceId;
use log::{error, info};
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex as AsyncMutex};

pub(crate) enum UpServiceConnectionRole {
    Client { client: SharedHttpClient, disconnect_cb: Option<Box<dyn FnOnce() + Send + Sync>> },
    Server,
}

pub(crate) struct UpServiceConnection {
    incoming_payload_receiver: Option<mpsc::Receiver<IncomingTransferEvent>>,
    control_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    outgoing_transfer_sender: broadcast::Sender<(PayloadId, OutgoingTransferState)>,
    discovery_protocol: DiscoveryProtocol,
    service_id: ServiceId,
    channel_close_tx: oneshot::Sender<ChannelCloseSource>,
    channel_close_rx: std::sync::Mutex<Option<oneshot::Receiver<ChannelCloseSource>>>,
    role: UpServiceConnectionRole,
}

impl UpServiceConnection {
    pub(crate) fn new_client(
        client: SharedHttpClient,
        control_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
        outgoing_transfer_sender: broadcast::Sender<(PayloadId, OutgoingTransferState)>,
        discovery_protocol: DiscoveryProtocol,
        service_id: ServiceId,
        disconnect_cb: Box<dyn FnOnce() + Send + Sync>,
    ) -> Self {
        info!("UpServiceConnection::new_client called for service_id: {service_id:?}");
        let (channel_close_tx, channel_close_rx) = oneshot::channel();
        // Client cannot receive payload from server in the current implementation, so we return a dummy receiver.
        let (_, incoming_payload_receiver) = mpsc::channel(1);
        Self {
            incoming_payload_receiver: Some(incoming_payload_receiver),
            control_channel,
            outgoing_transfer_sender,
            discovery_protocol,
            service_id,
            channel_close_tx,
            channel_close_rx: std::sync::Mutex::new(Some(channel_close_rx)),
            role: UpServiceConnectionRole::Client { client, disconnect_cb: Some(disconnect_cb) },
        }
    }

    pub(crate) fn new_server(
        incoming_payload_receiver: Option<mpsc::Receiver<IncomingTransferEvent>>,
        control_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
        discovery_protocol: DiscoveryProtocol,
        service_id: ServiceId,
    ) -> Self {
        info!("UpServiceConnection::new_server called for service_id: {service_id:?}");
        let (channel_close_tx, channel_close_rx) = oneshot::channel();
        // Server cannot transfer payload to client the current implementation, so we return a dummy receiver.
        let (outgoing_transfer_sender, _) = broadcast::channel(1);
        Self {
            incoming_payload_receiver,
            control_channel,
            outgoing_transfer_sender,
            discovery_protocol,
            service_id,
            channel_close_tx,
            channel_close_rx: std::sync::Mutex::new(Some(channel_close_rx)),
            role: UpServiceConnectionRole::Server,
        }
    }
}

#[async_trait]
impl ServiceConnection for UpServiceConnection {
    fn discovery_protocol(&self) -> &DiscoveryProtocol {
        &self.discovery_protocol
    }

    fn associated_signaling_channel(&self) -> Arc<AsyncMutex<Box<dyn SignalingChannel>>> {
        self.control_channel.clone()
    }

    // TODO
    async fn accept(&mut self) -> Result<(), ConnectionError> {
        Ok(())
    }

    // TODO
    async fn reject(
        self: Box<Self>,
        _channel_close_source: ChannelCloseSource,
    ) -> Result<(), ConnectionError> {
        Ok(())
    }

    fn send(&mut self, payload: Payload) -> bool {
        match &self.role {
            UpServiceConnectionRole::Client { client, .. } => {
                info!(
                    "UpServiceConnection: Sending payload {:?} to service {:?}",
                    payload.id(),
                    self.service_id
                );
                let uri = format!("{UP_DATA_PATH}/{}", hex::encode(self.service_id.to_bytes()));
                let client = client.clone();
                let outgoing_transfer_sender = self.outgoing_transfer_sender.clone();
                // We detach the task so we don't block. We drop the JoinHandle to ignore the result.
                drop(tokio::spawn(async move {
                    let sender =
                        UpPayloadSender::new(client, payload, outgoing_transfer_sender, uri);
                    sender.send().await;
                }));
                true
            }
            UpServiceConnectionRole::Server => {
                error!("Server cannot push data to client in UP");
                false
            }
        }
    }

    // TODO
    fn cancel(&mut self, _payload_id: PayloadId) {
        info!("UpServiceConnection::cancel called with payload_id: {_payload_id:?}");
        // Not implemented
    }

    fn outgoing_transfer_events(&self) -> broadcast::Receiver<(PayloadId, OutgoingTransferState)> {
        info!("UpServiceConnection::outgoing_transfer_events called");
        self.outgoing_transfer_sender.subscribe()
    }

    fn on_incoming_transfer_event(
        &mut self,
    ) -> Result<mpsc::Receiver<IncomingTransferEvent>, AlreadySubscribed> {
        info!("UpServiceConnection::on_incoming_transfer_event called");
        self.incoming_payload_receiver.take().ok_or(AlreadySubscribed {})
    }

    async fn disconnect(
        mut self: Box<Self>,
        channel_close_source: ChannelCloseSource,
    ) -> Result<(), ConnectionError> {
        info!("UpServiceConnection::disconnect called with source: {channel_close_source:?}");
        match &mut self.role {
            UpServiceConnectionRole::Client { disconnect_cb, .. } => {
                if let Some(cb) = disconnect_cb.take() {
                    cb();
                }
            }
            _ => {
                // Server doesn't close physical connection when a single service disconnects
            }
        }
        let _ = self.channel_close_tx.send(channel_close_source);
        Ok(())
    }

    fn on_closed(&self) -> Result<oneshot::Receiver<ChannelCloseSource>, AlreadySubscribed> {
        info!("UpServiceConnection::on_closed called");
        self.channel_close_rx.lock().unwrap().take().ok_or(AlreadySubscribed {})
    }
}
