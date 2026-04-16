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

use crate::connection::endpoint::{
    AuthenticatedEndpointChannel, AuthenticatedRelationship, AuthenticationChannelResult,
    ChannelCloseSource, ConnectingOrQueuedEndpointChannel, ReadyEndpointChannel,
    UnConfirmedEndpointChannel, UnconfirmedRelationship,
};
use crate::connection::transfer::{IncomingPayloadTracker, OutgoingPayloadTracker};
use crate::connection::{ConnectionError, Result as ConnectionResult};
use crate::medium::{ConnectionMedium, MediumReader, MediumWriter, PhysicalSocket};
use crate::{
    AlreadySubscribed, DeviceInfo, IncomingPayloadType, IncomingTransferState,
    OutgoingTransferState, Payload, PayloadId,
};
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::{Receiver, Sender};
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(crate) struct FakeConnectingOrQueuedEndpointChannel {
    inner: Arc<Mutex<FakeConnectingOrQueuedEndpointChannelInner>>,
    queued: bool,
    cancellation_token: CancellationToken,
}

struct FakeConnectingOrQueuedEndpointChannelInner {
    /// Sender for the result of the connection attempt.
    result_sender: Option<oneshot::Sender<Result<AuthenticationChannelResult, ConnectionError>>>,
    /// Receiver for the result of the connection attempt.
    ///
    /// This receiver will receive a `ConnectionError` if the connection attempt fails.
    result_receiver:
        Option<oneshot::Receiver<Result<AuthenticationChannelResult, ConnectionError>>>,
}

#[async_trait]
impl ConnectingOrQueuedEndpointChannel for FakeConnectingOrQueuedEndpointChannel {
    async fn wait_until_connected(
        self: Box<Self>,
    ) -> Result<AuthenticationChannelResult, ConnectionError> {
        let result_receiver = {
            let mut inner = self.inner.lock().unwrap();
            inner.result_receiver.take().unwrap()
        };
        result_receiver.await.unwrap()
    }

    fn cancellation_token(&self) -> CancellationToken {
        self.cancellation_token.clone()
    }
    fn queued(&self) -> bool {
        self.queued
    }
}

impl FakeConnectingOrQueuedEndpointChannel {
    pub(crate) fn new(queued: bool) -> Self {
        let (result_sender, result_receiver) = oneshot::channel();
        Self {
            inner: Arc::new(Mutex::new(FakeConnectingOrQueuedEndpointChannelInner {
                result_sender: Some(result_sender),
                result_receiver: Some(result_receiver),
            })),
            queued,
            cancellation_token: CancellationToken::new(),
        }
    }

    pub(crate) async fn wait_for_cancellation(&self) {
        self.cancellation_token.cancelled().await;
    }

    pub(crate) async fn set_result(
        &self,
        result: Result<AuthenticationChannelResult, ConnectionError>,
    ) {
        if let Some(result_sender) = self.inner.lock().unwrap().result_sender.take() {
            let _ = result_sender.send(result);
        }
    }
}

#[derive(Clone)]
pub(crate) struct FakeUnconfirmedEndpointChannel {
    inner: Arc<FakeUnconfirmedEndpointChannelInner>,
}
struct FakeUnconfirmedEndpointChannelInner {
    device_info: Option<DeviceInfo>,
    shared_secret: Vec<u8>,
    pin_code: String,
    unconfirmed_relationship: UnconfirmedRelationship,
    handshake_data: Option<Vec<u8>>,
    accepted: Mutex<Option<bool>>,
    ready_channel: Mutex<Option<FakeReadyEndpointChannel>>,
}

#[async_trait]
impl UnConfirmedEndpointChannel for FakeUnconfirmedEndpointChannel {
    fn device_info(&self) -> &Option<DeviceInfo> {
        &self.inner.device_info
    }

    fn shared_secret(&self) -> &[u8] {
        &self.inner.shared_secret
    }

    fn pin_code(&self) -> &str {
        &self.inner.pin_code
    }

    fn relationship(&self) -> UnconfirmedRelationship {
        self.inner.unconfirmed_relationship
    }

    fn handshake_data(&self) -> Option<Vec<u8>> {
        self.inner.handshake_data.clone()
    }

    async fn accept(self: Box<Self>) -> ConnectionResult<Box<dyn ReadyEndpointChannel>> {
        *self.inner.accepted.lock().unwrap() = Some(true);
        let ready_channel = FakeReadyEndpointChannel::new();
        *self.inner.ready_channel.lock().unwrap() = Some(ready_channel.clone());
        Ok(Box::new(ready_channel))
    }

    async fn reject(self: Box<Self>, _channel_close_source: ChannelCloseSource) {
        *self.inner.accepted.lock().unwrap() = Some(false);
    }
}

impl FakeUnconfirmedEndpointChannel {
    pub(crate) fn new(
        device_info: Option<DeviceInfo>,
        shared_secret: Vec<u8>,
        pin_code: String,
        unconfirmed_relationship: UnconfirmedRelationship,
        handshake_data: Option<Vec<u8>>,
    ) -> Self {
        Self {
            inner: Arc::new(FakeUnconfirmedEndpointChannelInner {
                device_info,
                shared_secret,
                pin_code,
                unconfirmed_relationship,
                handshake_data,
                accepted: Default::default(),
                ready_channel: Mutex::new(None),
            }),
        }
    }

    pub(crate) fn is_accepted(&self) -> bool {
        *self.inner.accepted.lock().unwrap() == Some(true)
    }

    pub(crate) fn is_rejected(&self) -> bool {
        *self.inner.accepted.lock().unwrap() == Some(false)
    }

    pub(crate) fn ready_channel(&self) -> FakeReadyEndpointChannel {
        self.inner.ready_channel.lock().unwrap().take().unwrap()
    }
}

#[derive(Clone)]
pub(crate) struct FakeAuthenticatedEndpointChannel {
    inner: Arc<FakeAuthenticatedEndpointChannelInner>,
}

struct FakeAuthenticatedEndpointChannelInner {
    device_info: Option<DeviceInfo>,
    shared_secret: Vec<u8>,
    relationship: AuthenticatedRelationship,
    provider: Option<String>,
    handshake_data: Option<Vec<u8>>,
    ready_channel: Mutex<Option<FakeReadyEndpointChannel>>,
}

#[async_trait]
impl AuthenticatedEndpointChannel for FakeAuthenticatedEndpointChannel {
    fn device_info(&self) -> &Option<DeviceInfo> {
        &self.inner.device_info
    }

    fn relationship(&self) -> AuthenticatedRelationship {
        self.inner.relationship
    }

    fn shared_secret(&self) -> &[u8] {
        &self.inner.shared_secret
    }

    fn provider(&self) -> Option<String> {
        self.inner.provider.clone()
    }

    fn handshake_data(&self) -> Option<Vec<u8>> {
        self.inner.handshake_data.clone()
    }

    async fn accept(self: Box<Self>) -> ConnectionResult<Box<dyn ReadyEndpointChannel>> {
        let ready_channel = FakeReadyEndpointChannel::new();
        *self.inner.ready_channel.lock().unwrap() = Some(ready_channel.clone());
        Ok(Box::new(ready_channel))
    }

    async fn disconnect(self: Box<Self>, _channel_close_source: ChannelCloseSource) {}
}

impl FakeAuthenticatedEndpointChannel {
    pub(crate) fn new(
        device_info: Option<DeviceInfo>,
        shared_secret: Vec<u8>,
        relationship: AuthenticatedRelationship,
        provider: Option<String>,
        handshake_data: Option<Vec<u8>>,
    ) -> Self {
        Self {
            inner: Arc::new(FakeAuthenticatedEndpointChannelInner {
                device_info,
                shared_secret,
                relationship,
                provider,
                handshake_data,
                ready_channel: Mutex::new(None),
            }),
        }
    }

    pub(crate) fn ready_channel(&self) -> FakeReadyEndpointChannel {
        self.inner.ready_channel.lock().unwrap().take().unwrap()
    }
}

#[derive(Clone)]
pub(crate) struct FakeReadyEndpointChannel {
    inner: Arc<FakeReadyEndpointChannelInner>,
    outgoing_payload_tracker: FakeOutgoingPayloadTracker,
}

struct FakeReadyEndpointChannelInner {
    disconnect_source: Mutex<Option<ChannelCloseSource>>,
    incoming_payload_tracker_sender: AsyncMutex<Sender<Box<dyn IncomingPayloadTracker>>>,
    incoming_payload_tracker_receiver: Mutex<Option<Receiver<Box<dyn IncomingPayloadTracker>>>>,
}

#[async_trait]
impl ReadyEndpointChannel for FakeReadyEndpointChannel {
    fn shared_secret(&self) -> &[u8] {
        &[1, 2]
    }

    fn incoming_payload_trackers(
        &mut self,
    ) -> Result<Receiver<Box<dyn IncomingPayloadTracker>>, AlreadySubscribed> {
        self.inner
            .incoming_payload_tracker_receiver
            .lock()
            .unwrap()
            .take()
            .ok_or(AlreadySubscribed {})
    }

    /// Returns a clone of the internal `outgoing_payload_tracker`.
    fn send(&mut self, _payload: Payload) -> Box<dyn OutgoingPayloadTracker> {
        Box::new(self.outgoing_payload_tracker.clone())
    }

    async fn disconnect(self: Box<Self>, channel_close_source: ChannelCloseSource) {
        *self.inner.disconnect_source.lock().unwrap() = Some(channel_close_source);
    }
}

impl FakeReadyEndpointChannel {
    pub(crate) fn new() -> Self {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        Self {
            inner: Arc::new(FakeReadyEndpointChannelInner {
                disconnect_source: Mutex::new(None),
                incoming_payload_tracker_sender: AsyncMutex::new(tx),
                incoming_payload_tracker_receiver: Mutex::new(Some(rx)),
            }),
            outgoing_payload_tracker: FakeOutgoingPayloadTracker::new(),
        }
    }

    pub(crate) fn channel_close_source(&self) -> Option<ChannelCloseSource> {
        self.inner.disconnect_source.lock().unwrap().clone()
    }

    pub(crate) fn outgoing_payload_tracker(&self) -> FakeOutgoingPayloadTracker {
        self.outgoing_payload_tracker.clone()
    }

    pub(crate) async fn push_incoming_payload_tracker(
        &self,
        incoming_payload_tracker: Box<dyn IncomingPayloadTracker>,
    ) {
        self.inner
            .incoming_payload_tracker_sender
            .lock()
            .await
            .send(incoming_payload_tracker)
            .await
            .unwrap();
    }
}

#[derive(Clone)]
pub(crate) struct FakeOutgoingPayloadTracker {
    cancelled: Arc<Mutex<bool>>,
    state_sender: watch::Sender<OutgoingTransferState>,
}

#[async_trait]
impl OutgoingPayloadTracker for FakeOutgoingPayloadTracker {
    /// Sets the internal `cancelled` flag to true.
    fn cancel(self: Box<Self>) {
        *self.cancelled.lock().unwrap() = true;
    }

    fn state(&self) -> watch::Receiver<OutgoingTransferState> {
        self.state_sender.subscribe()
    }
}

impl FakeOutgoingPayloadTracker {
    pub(crate) fn new() -> Self {
        let (state_sender, _) = watch::channel(OutgoingTransferState::Queued);
        Self { cancelled: Arc::new(Mutex::new(false)), state_sender }
    }
    pub(crate) fn change_state(&self, new_state: OutgoingTransferState) {
        self.state_sender.send(new_state).unwrap();
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        *self.cancelled.lock().unwrap()
    }
}

#[derive(Clone)]
pub(crate) struct FakeIncomingPayloadTracker {
    cancelled: Arc<Mutex<bool>>,
    state_sender: watch::Sender<IncomingTransferState>,
    payload_id: PayloadId,
    payload_type: IncomingPayloadType,
}

#[async_trait]
impl IncomingPayloadTracker for FakeIncomingPayloadTracker {
    /// Sets the internal `cancelled` flag to true.
    fn cancel(self: Box<Self>) {
        *self.cancelled.lock().unwrap() = true;
    }

    fn state(&self) -> watch::Receiver<IncomingTransferState> {
        self.state_sender.subscribe()
    }

    fn payload_id(&self) -> PayloadId {
        self.payload_id
    }

    fn payload_type(&self) -> &IncomingPayloadType {
        &self.payload_type
    }
}

impl FakeIncomingPayloadTracker {
    pub(crate) fn new(payload_id: PayloadId, payload_type: IncomingPayloadType) -> Self {
        let (state_sender, _) =
            watch::channel(IncomingTransferState::Transferring { bytes_received: 0 });
        Self { cancelled: Arc::new(Mutex::new(false)), state_sender, payload_id, payload_type }
    }
    pub(crate) fn change_state(&self, new_state: IncomingTransferState) {
        self.state_sender.send(new_state).unwrap();
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        *self.cancelled.lock().unwrap()
    }
}

#[derive(Clone)]
pub(crate) struct FakePhysicalSocket {
    closed: Arc<Mutex<bool>>,
}

#[async_trait]
impl PhysicalSocket for FakePhysicalSocket {
    fn medium(&self) -> ConnectionMedium {
        ConnectionMedium::BleL2cap
    }

    fn reader(&self) -> MediumReader {
        todo!()
    }

    fn writer(&self) -> MediumWriter {
        todo!()
    }
}

impl FakePhysicalSocket {
    pub(crate) fn new() -> Self {
        Self { closed: Arc::new(Mutex::new(false)) }
    }
}
