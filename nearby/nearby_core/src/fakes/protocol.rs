#![cfg(any(test, feature = "test-util"))]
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

use crate::connection::CommunicationProtocol;
use crate::connection::{
    AuthenticatedRelationship, BwmNegotiationEvent, ChannelCloseSource, ClientConnectionMethod,
    CommunicationProtocolImpl, ConnectionError, DeviceLinkStatus, IncomingTransferEvent,
    ProtocolAuthenticationResult, ProtocolImplError, Server, ServiceConnection, SignalingChannel,
    UpgradeCapability, UpgradeResponse,
};
use crate::discovery::IdentityHandle;
use crate::medium::{Network, ServerSocket};
use crate::{
    AlreadySubscribed, ConnectionConstraints, DiscoveryProtocol, OutgoingTransferState, Payload,
    PayloadId,
};
use async_trait::async_trait;
use identity_codec::api::Codec;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, mpsc, oneshot, watch, Mutex as AsyncMutex};

/// Shared state to track signaling events across reconnects.
#[derive(Clone)]
pub struct SharedMockState {
    pub sent_upgrade_requests: Arc<Mutex<Vec<(UpgradeCapability, i64)>>>,
    pub event_tx: Arc<Mutex<mpsc::Sender<BwmNegotiationEvent>>>,
    pub status_tx: watch::Sender<DeviceLinkStatus>,
    pub close_tx: Arc<Mutex<Option<oneshot::Sender<ChannelCloseSource>>>>,
}

impl SharedMockState {
    pub fn new(event_tx: mpsc::Sender<BwmNegotiationEvent>) -> Self {
        let (status_tx, _) = watch::channel(DeviceLinkStatus::Connected);
        Self {
            sent_upgrade_requests: Arc::new(Mutex::new(Vec::new())),
            event_tx: Arc::new(Mutex::new(event_tx)),
            status_tx,
            close_tx: Arc::new(Mutex::new(None)),
        }
    }
}

pub struct MockSignalingChannel {
    pub shared: SharedMockState,
    pub event_rx: Mutex<Option<mpsc::Receiver<BwmNegotiationEvent>>>,
}

impl MockSignalingChannel {
    pub fn new(shared: SharedMockState) -> (Self, mpsc::Sender<BwmNegotiationEvent>) {
        let (tx, rx) = mpsc::channel(100);
        *shared.event_tx.lock().unwrap() = tx.clone();
        (Self { shared, event_rx: Mutex::new(Some(rx)) }, tx)
    }
}

#[async_trait]
impl SignalingChannel for MockSignalingChannel {
    async fn send_upgrade_request(
        &self,
        capability: UpgradeCapability,
        nonce: i64,
    ) -> Result<(), ConnectionError> {
        self.shared.sent_upgrade_requests.lock().unwrap().push((capability, nonce));
        Ok(())
    }

    async fn send_upgrade_response(&self, _r: UpgradeResponse) -> Result<(), ConnectionError> {
        Ok(())
    }
    async fn send_medium_joined(&self, _s: SocketAddr) -> Result<(), ConnectionError> {
        Ok(())
    }
    fn event_receiver(&self) -> Result<mpsc::Receiver<BwmNegotiationEvent>, AlreadySubscribed> {
        self.event_rx.lock().unwrap().take().ok_or(AlreadySubscribed {})
    }
    async fn disconnect(&self) -> Result<(), ConnectionError> {
        Ok(())
    }
    async fn reconnect(&self, _m: ClientConnectionMethod) -> Result<(), ProtocolImplError> {
        let _ = self.shared.status_tx.send(DeviceLinkStatus::Connected);
        Ok(())
    }
    fn status(&self) -> watch::Receiver<DeviceLinkStatus> {
        self.shared.status_tx.subscribe()
    }
    async fn request_connection_constraints_change(
        &mut self,
        _d: DiscoveryProtocol,
        _c: ConnectionConstraints,
    ) -> Result<(), ProtocolImplError> {
        Ok(())
    }
}

pub struct MockServiceConnection {
    pub protocol: DiscoveryProtocol,
    pub signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    pub shared: SharedMockState,
}

#[async_trait]
impl ServiceConnection for MockServiceConnection {
    fn discovery_protocol(&self) -> &DiscoveryProtocol {
        &self.protocol
    }
    fn associated_signaling_channel(&self) -> Arc<AsyncMutex<Box<dyn SignalingChannel>>> {
        self.signaling_channel.clone()
    }
    async fn accept(&mut self) -> Result<(), ConnectionError> {
        Ok(())
    }
    async fn reject(self: Box<Self>, _c: ChannelCloseSource) -> Result<(), ConnectionError> {
        Ok(())
    }
    fn send(&mut self, _p: Payload) -> bool {
        true
    }
    fn cancel(&mut self, _p: PayloadId) {}
    fn outgoing_transfer_events(&self) -> broadcast::Receiver<(PayloadId, OutgoingTransferState)> {
        let (tx, _) = broadcast::channel(1);
        tx.subscribe()
    }
    fn on_incoming_transfer_event(
        &mut self,
    ) -> Result<mpsc::Receiver<IncomingTransferEvent>, AlreadySubscribed> {
        let (_, rx) = mpsc::channel(1);
        Ok(rx)
    }
    async fn disconnect(self: Box<Self>, _c: ChannelCloseSource) -> Result<(), ConnectionError> {
        Ok(())
    }
    fn on_closed(&self) -> Result<oneshot::Receiver<ChannelCloseSource>, AlreadySubscribed> {
        let (tx, rx) = oneshot::channel();
        *self.shared.close_tx.lock().unwrap() = Some(tx);
        Ok(rx)
    }
}

static GLOBAL_MOCK_STATE: Mutex<Option<SharedMockState>> = const { Mutex::new(None) };
pub fn set_global_mock_state(state: SharedMockState) {
    *GLOBAL_MOCK_STATE.lock().unwrap() = Some(state);
}

pub struct MockCommunicationProtocolImpl {
    pub shared: SharedMockState,
}
impl MockCommunicationProtocolImpl {
    pub fn new() -> Self {
        let (tx, _) = mpsc::channel(100);
        Self { shared: SharedMockState::new(tx) }
    }
}

#[async_trait]
impl CommunicationProtocolImpl for MockCommunicationProtocolImpl {
    fn communication_protocol(&self) -> CommunicationProtocol {
        CommunicationProtocol::Unified
    }
    async fn setup_server_through_socket(
        &self,
        _s: ServerSocket,
    ) -> Result<Box<dyn Server>, ProtocolImplError> {
        unimplemented!()
    }
    async fn setup_server_by_network(
        &self,
        _n: Arc<AsyncMutex<Box<dyn Network>>>,
    ) -> Result<Box<dyn Server>, ProtocolImplError> {
        unimplemented!()
    }
    async fn connect(
        &self,
        d: DiscoveryProtocol,
        _m: ClientConnectionMethod,
        _h: Option<Vec<u8>>,
        _a: Option<IdentityHandle>,
    ) -> Result<(Box<dyn ServiceConnection>, ProtocolAuthenticationResult), ProtocolImplError> {
        let (signaling, _) = MockSignalingChannel::new(self.shared.clone());
        let sc = MockServiceConnection {
            protocol: d,
            signaling_channel: Arc::new(AsyncMutex::new(Box::new(signaling))),
            shared: self.shared.clone(),
        };
        Ok((
            Box::new(sc),
            ProtocolAuthenticationResult::Authenticated {
                device_info: None,
                relationship: AuthenticatedRelationship::MutualAcquaintances,
                identity_provider: None,
                handshake_data: None,
            },
        ))
    }
}

#[derive(Clone)]
pub struct MockCommunicationProtocolImplCreator;
impl MockCommunicationProtocolImplCreator {
    pub fn new() -> Self {
        Self
    }
}
impl crate::connection::endpoint::channel_manager::CommunicationProtocolImplCreator
    for MockCommunicationProtocolImplCreator
{
    fn create(_c: CommunicationProtocol, _i: Arc<dyn Codec>) -> Box<dyn CommunicationProtocolImpl> {
        let shared = GLOBAL_MOCK_STATE.lock().unwrap().clone().expect("Global mock state not set");
        Box::new(MockCommunicationProtocolImpl { shared })
    }
}
