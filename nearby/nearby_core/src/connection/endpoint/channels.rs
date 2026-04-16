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

//! This module provides implementations for the various endpoint channel traits.
//!
//! The endpoint channel traits represent the different states of a channel during
//! the connection lifecycle. The implementations in this module are responsible
//! for handling the logic for each state.

use crate::connection::endpoint::protocol::{
    IncomingTransferEvent, ProtocolAuthenticationResult, ServiceConnection,
};
use crate::connection::endpoint::transfer::{
    IncomingPayloadTrackerImpl, OutgoingPayloadTrackerImpl,
};
use crate::connection::endpoint::{
    AuthenticatedEndpointChannel, AuthenticatedRelationship, AuthenticationChannelResult,
    ChannelCloseSource, ConnectingOrQueuedEndpointChannel, ReadyEndpointChannel,
    UnConfirmedEndpointChannel, UnconfirmedRelationship,
};
use crate::connection::transfer::{IncomingPayloadTracker, OutgoingPayloadTracker};
use crate::connection::ConnectionError;
use crate::{AlreadySubscribed, DeviceInfo, IncomingTransferState, Payload};
use async_trait::async_trait;
use log::warn;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

impl From<(Box<dyn ServiceConnection>, ProtocolAuthenticationResult)>
    for AuthenticationChannelResult
{
    fn from(value: (Box<dyn ServiceConnection>, ProtocolAuthenticationResult)) -> Self {
        let (conn, auth) = value;
        match auth {
            ProtocolAuthenticationResult::Unconfirmed {
                device_info,
                relationship,
                pin_code,
                handshake_data,
            } => AuthenticationChannelResult::Unconfirmed(Box::new(
                UnconfirmedEndpointChannelImpl::new(
                    conn,
                    device_info,
                    relationship,
                    pin_code,
                    handshake_data,
                ),
            )),
            ProtocolAuthenticationResult::Authenticated {
                device_info,
                relationship,
                identity_provider,
                handshake_data,
            } => AuthenticationChannelResult::Authenticated(Box::new(
                AuthenticatedEndpointChannelImpl::new(
                    conn,
                    device_info,
                    relationship,
                    identity_provider,
                    handshake_data,
                ),
            )),
        }
    }
}

/// The buffer size for the channel that sends incoming payload trackers to the
/// client.
const INCOMING_PAYLOAD_TRACKER_BUFFER_SIZE: usize = 64;
const INCOMING_TRANSFER_EVENT_BUFFER_SIZE: usize = 128;

/// Implementation of `ConnectingOrQueuedEndpointChannel`.
///
/// This channel is used for outgoing connections that are in the process of
/// connecting or are queued.
pub(in crate::connection::endpoint) struct ConnectingOrQueuedEndpointChannelImpl {
    /// A cancellation token for the channel.
    cancellation_token: CancellationToken,
    /// Whether the channel is queued.
    queued: bool,
    /// A receiver for the result of the connection attempt.
    ///
    /// This receiver will receive a `ConnectionError` if the connection attempt fails.
    result_receiver: oneshot::Receiver<Result<AuthenticationChannelResult, ConnectionError>>,
}

#[async_trait]
impl ConnectingOrQueuedEndpointChannel for ConnectingOrQueuedEndpointChannelImpl {
    async fn wait_until_connected(
        self: Box<Self>,
    ) -> Result<AuthenticationChannelResult, ConnectionError> {
        // SAFETY: If the sender is dropped, it's a bug.
        #[allow(clippy::expect_used)]
        self.result_receiver.await.expect("Channel result sender dropped")
    }

    fn cancellation_token(&self) -> CancellationToken {
        self.cancellation_token.clone()
    }

    fn queued(&self) -> bool {
        self.queued
    }
}

impl ConnectingOrQueuedEndpointChannelImpl {
    /// Creates a new `ConnectingOrQueuedEndpointChannelImpl`.
    pub(in crate::connection::endpoint) fn new(
        cancellation_token: CancellationToken,
        queued: bool,
        result_receiver: oneshot::Receiver<Result<AuthenticationChannelResult, ConnectionError>>,
    ) -> Self {
        Self { cancellation_token, queued, result_receiver }
    }

    pub(in crate::connection::endpoint) fn create(
    ) -> (Self, oneshot::Sender<Result<AuthenticationChannelResult, ConnectionError>>) {
        let cancellation_token = CancellationToken::new();
        let (connection_result_sender, connection_result_receiver) = oneshot::channel();
        let channel = Self::new(cancellation_token, false, connection_result_receiver);
        (channel, connection_result_sender)
    }
}

/// Implementation of `UnConfirmedEndpointChannel`.
///
/// This channel is used for connections that have been authenticated but require
/// user confirmation.
pub(in crate::connection::endpoint) struct UnconfirmedEndpointChannelImpl {
    /// The underlying virtual connection.
    endpoint_connection: Box<dyn ServiceConnection>,
    /// The remote device.
    device_info: Option<DeviceInfo>,
    /// The relationship with the remote device.
    relationship: UnconfirmedRelationship,
    /// The pin code for user confirmation.
    pin_code: String,
    /// The handshake data.
    handshake_data: Option<Vec<u8>>,
}

#[async_trait]
impl UnConfirmedEndpointChannel for UnconfirmedEndpointChannelImpl {
    fn device_info(&self) -> &Option<DeviceInfo> {
        &self.device_info
    }

    fn shared_secret(&self) -> &[u8] {
        &[]
    }
    fn pin_code(&self) -> &str {
        self.pin_code.as_str()
    }
    fn relationship(&self) -> UnconfirmedRelationship {
        self.relationship
    }
    fn handshake_data(&self) -> Option<Vec<u8>> {
        self.handshake_data.clone()
    }

    async fn accept(
        mut self: Box<Self>,
    ) -> crate::connection::Result<Box<dyn ReadyEndpointChannel>> {
        self.endpoint_connection.accept().await?;
        Ok(Box::new(ReadyEndpointChannelImpl::new(self.endpoint_connection)))
    }

    async fn reject(mut self: Box<Self>, channel_close_source: ChannelCloseSource) {
        if let Err(e) = self.endpoint_connection.reject(channel_close_source).await {
            warn!("Failed to reject endpoint: {e}");
        }
    }
}
impl UnconfirmedEndpointChannelImpl {
    /// Creates a new `UnconfirmedEndpointChannelImpl`.
    pub(in crate::connection::endpoint) fn new(
        endpoint_connection: Box<dyn ServiceConnection>,
        device_info: Option<DeviceInfo>,
        relationship: UnconfirmedRelationship,
        pin_code: String,
        handshake_data: Option<Vec<u8>>,
    ) -> Self {
        Self { endpoint_connection, device_info, relationship, pin_code, handshake_data }
    }
}

/// Implementation of `AuthenticatedEndpointChannel`.
///
/// This channel is used for connections that have been successfully
/// authenticated.
pub(in crate::connection::endpoint) struct AuthenticatedEndpointChannelImpl {
    /// The underlying virtual connection.
    endpoint_connection: Box<dyn ServiceConnection>,
    /// The remote device.
    device_info: Option<DeviceInfo>,
    /// The relationship with the remote device.
    relationship: AuthenticatedRelationship,
    /// The identity provider.
    identity_provider: Option<String>,
    /// The handshake data.
    handshake_data: Option<Vec<u8>>,
}

#[async_trait]
impl AuthenticatedEndpointChannel for AuthenticatedEndpointChannelImpl {
    fn device_info(&self) -> &Option<DeviceInfo> {
        &self.device_info
    }

    fn relationship(&self) -> AuthenticatedRelationship {
        self.relationship
    }

    fn shared_secret(&self) -> &[u8] {
        &[]
    }

    fn provider(&self) -> Option<String> {
        self.identity_provider.clone()
    }

    fn handshake_data(&self) -> Option<Vec<u8>> {
        self.handshake_data.clone()
    }

    async fn accept(
        mut self: Box<Self>,
    ) -> crate::connection::Result<Box<dyn ReadyEndpointChannel>> {
        self.endpoint_connection.accept().await?;
        Ok(Box::new(ReadyEndpointChannelImpl::new(self.endpoint_connection)))
    }

    async fn disconnect(mut self: Box<Self>, channel_close_source: ChannelCloseSource) {
        if self.endpoint_connection.disconnect(channel_close_source).await.is_err() {
            warn!("Failed to send disconnect signal to endpoint.");
        }
    }
}

impl AuthenticatedEndpointChannelImpl {
    /// Creates a new `AuthenticatedEndpointChannelImpl`.
    pub(in crate::connection::endpoint) fn new(
        endpoint_connection: Box<dyn ServiceConnection>,
        device_info: Option<DeviceInfo>,
        relationship: AuthenticatedRelationship,
        identity_provider: Option<String>,
        handshake_data: Option<Vec<u8>>,
    ) -> Self {
        Self { endpoint_connection, device_info, relationship, identity_provider, handshake_data }
    }
}

/// Implementation of `ReadyEndpointChannel`.
///
/// This channel is used for connections that are ready to send and receive
/// payloads.
#[allow(unused)]
pub(in crate::connection::endpoint) struct ReadyEndpointChannelImpl {
    /// The underlying virtual connection.
    ///
    /// This is wrapped in an `Arc<Mutex<Option<...>>>` to allow for shared ownership
    /// and safe mutable access across different tasks, particularly for managing
    /// the connection's lifecycle and payload transfers. The `Option` allows
    /// the connection to be taken out during disconnection.
    endpoint_connection: Arc<Mutex<Option<Box<dyn ServiceConnection>>>>,
    /// A receiver for incoming payload trackers. This is an `Option` so it can be
    /// taken by the client, ensuring that there is only one subscriber.
    incoming_payload_tracker_receiver: Option<mpsc::Receiver<Box<dyn IncomingPayloadTracker>>>,
    /// The task that monitors for incoming payloads and creates trackers for them.
    incoming_payload_monitoring_task: JoinHandle<()>,
}

impl Drop for ReadyEndpointChannelImpl {
    fn drop(&mut self) {
        // When the `ReadyEndpointChannelImpl` is dropped, we need to abort the
        // monitoring task to prevent it from running indefinitely.
        self.incoming_payload_monitoring_task.abort();
    }
}

#[async_trait]
impl ReadyEndpointChannel for ReadyEndpointChannelImpl {
    fn shared_secret(&self) -> &[u8] {
        &[]
    }

    fn incoming_payload_trackers(
        &mut self,
    ) -> Result<mpsc::Receiver<Box<dyn IncomingPayloadTracker>>, AlreadySubscribed> {
        self.incoming_payload_tracker_receiver.take().ok_or(AlreadySubscribed {})
    }

    /// Sends a payload over the channel.
    ///
    /// This method initiates the transfer of a payload and returns an
    /// `OutgoingPayloadTracker` to monitor its progress. It interacts with the
    /// underlying `ServiceConnection` to send the payload and determine if it was queued.
    fn send(&mut self, payload: Payload) -> Box<dyn OutgoingPayloadTracker> {
        let payload_id = payload.id;
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut virtual_connection =
            self.endpoint_connection.lock().expect("Ready channel lock poisoned");
        // SAFETY: The connection should always exist, unless the channel is dropped.
        #[allow(clippy::expect_used)]
        let virtual_connection =
            virtual_connection.as_mut().expect("The connection has been taken.");
        let queued = !virtual_connection.send(payload);
        let tracker = OutgoingPayloadTrackerImpl::new(
            self.endpoint_connection.clone(),
            payload_id,
            queued,
            virtual_connection.outgoing_transfer_events(),
        );
        Box::new(tracker)
    }

    async fn disconnect(mut self: Box<Self>, channel_close_source: ChannelCloseSource) {
        // Take ownership of the virtual connection to ensure it's disconnected only once.
        let endpoint_connection = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut endpoint_connection =
                self.endpoint_connection.lock().expect("Ready channel lock poisoned");
            // SAFETY: The connection can't be disconnected twice.
            #[allow(clippy::expect_used)]
            endpoint_connection.take().expect("The connection has been taken.")
        };
        if endpoint_connection.disconnect(channel_close_source).await.is_err() {
            warn!("Failed to send disconnect signal to endpoint.");
        }
    }
}

impl ReadyEndpointChannelImpl {
    /// Creates a new `ReadyEndpointChannelImpl`.
    ///
    /// Initializes the `ReadyEndpointChannelImpl` with a `VirtualConnection`
    /// wrapped in `Arc<Mutex<Option<...>>>` for safe concurrent access and
    /// proper lifecycle management.
    pub(in crate::connection::endpoint) fn new(
        mut endpoint_connection: Box<dyn ServiceConnection>,
    ) -> Self {
        let (incoming_payload_tracker_sender, incoming_payload_tracker_receiver) =
            mpsc::channel(INCOMING_PAYLOAD_TRACKER_BUFFER_SIZE);
        // SAFETY: This is the only place we subscribe to the incoming transfer notification.
        #[allow(clippy::expect_used)]
        let incoming_transfer_event_receiver =
            endpoint_connection.on_incoming_transfer_event().expect("Never fails");
        let endpoint_connection = Arc::new(Mutex::new(Some(endpoint_connection)));
        let incoming_payload_monitoring_task = Self::monitor_incoming_transfer_events(
            endpoint_connection.clone(),
            incoming_transfer_event_receiver,
            incoming_payload_tracker_sender,
        );

        Self {
            endpoint_connection,
            incoming_payload_tracker_receiver: Some(incoming_payload_tracker_receiver),
            incoming_payload_monitoring_task,
        }
    }

    /// Spawns a task to monitor for incoming payloads and creates trackers for them.
    ///
    /// This function listens for incoming payload notifications on the
    /// `incoming_transfer_start_receiver`. When a notification is received, it
    /// creates an `IncomingPayloadTrackerImpl` and sends it to the client via
    /// the `incoming_payload_tracker_sender`.
    fn monitor_incoming_transfer_events(
        endpoint_connection: Arc<Mutex<Option<Box<dyn ServiceConnection>>>>,
        mut incoming_transfer_event_receiver: mpsc::Receiver<IncomingTransferEvent>,
        incoming_payload_tracker_sender: mpsc::Sender<Box<dyn IncomingPayloadTracker>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut sender_map = HashMap::new();
            while let Some(event) = incoming_transfer_event_receiver.recv().await {
                match event {
                    IncomingTransferEvent::TransferStart(payload_id, incoming_payload_type) => {
                        let (tx, rx) = broadcast::channel(INCOMING_TRANSFER_EVENT_BUFFER_SIZE);
                        let _ = sender_map.insert(payload_id, tx);
                        let tracker = IncomingPayloadTrackerImpl::new(
                            endpoint_connection.clone(),
                            payload_id,
                            rx,
                            incoming_payload_type,
                        );
                        if incoming_payload_tracker_sender.send(Box::new(tracker)).await.is_err() {
                            warn!("Failed to send new IncomingPayloadTracker to user (ReadyEndpointChannel receiver closed). Monitoring task exiting.");
                            return;
                        }
                    }
                    IncomingTransferEvent::TransferEvent(payload_id, transfer_state) => {
                        if !transfer_state.is_final_state() {
                            if let Some(tx) = sender_map.get_mut(&payload_id) {
                                if tx.send((payload_id, transfer_state)).is_err() {
                                    warn!(
                                        "IncomingPayloadTracker dropped by user for payload {payload_id:?}."
                                    );
                                    let _ = sender_map.remove(&payload_id);
                                }
                            }
                        } else if let Some(tx) = sender_map.remove(&payload_id) {
                            if tx.send((payload_id, transfer_state)).is_err() {
                                warn!(
                                    "IncomingPayloadTracker dropped by user for payload {payload_id:?}."
                                );
                                let _ = sender_map.remove(&payload_id);
                            }
                        };
                    }
                }
            }
            warn!("Incoming transfer event receiver closed. Monitoring task exiting.");
        })
    }
}

impl IncomingTransferState {
    fn is_final_state(&self) -> bool {
        match &self {
            IncomingTransferState::Transferring { .. } => false,
            IncomingTransferState::TransferFailed => true,
            IncomingTransferState::PayloadReceived { .. } => true,
        }
    }
}
