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

use crate::connection::endpoint::adhoc_network::AdhocNetworkManager;
use crate::connection::endpoint::channel_manager::CommunicationProtocolImplCreator;
use crate::connection::endpoint::device_connection::{DeviceConnection, DeviceConnectionState};
use crate::connection::endpoint::protocol::{
    BwmNegotiationEvent, ClientConnectionMethod, CommunicationProtocolImpl, DeviceLinkStatus,
    IncomingTransferEvent, ProtocolAuthenticationResult, ProtocolImplError, Server,
    ServerActiveState, ServiceConnection, SignalingChannel, UpgradeCapability,
};
use crate::connection::endpoint::{
    AuthenticationChannelResult, ChannelCloseSource, ConnectionStatusChange, EndpointRequest,
    InitialChannelResult, UnconfirmedRelationship,
};
use crate::connection::tests::fakes::FakeUnconfirmedEndpointChannel;
use crate::connection::ConnectionError;
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::medium::{ConnectionInfo, ConnectionMedium, MediumManager, Network, ServerSocket};
use crate::{
    AlreadySubscribed, ConnectionConstraints, DiscoveryProtocol, OutgoingTransferState, Payload,
    PayloadId,
};
use async_trait::async_trait;
use std::net::SocketAddr;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

type ProtocolConnectionResult =
    Result<(Box<dyn ServiceConnection>, ProtocolAuthenticationResult), ProtocolImplError>;
type ProtocolConnectionReceiver =
    mpsc::Receiver<(DeviceUniqueId, Box<dyn ServiceConnection>, ProtocolAuthenticationResult)>;

pub(crate) static DEVICE_CONNECTION_GLOBAL_LOCK: LazyLock<AsyncMutex<()>> =
    LazyLock::new(Default::default);

// Global state to allow inspection of calls even when FakeDeviceConnection is created by the system under test.
static DEVICE_CONNECTION_CONTEXT: LazyLock<FakeDeviceConnectionContext> =
    LazyLock::new(FakeDeviceConnectionContext::new);

struct FakeDeviceConnectionContext {
    inner: Arc<Mutex<FakeDeviceConnectionInner>>,
    outgoing_state_sender: watch::Sender<DeviceConnectionState>,
    outgoing_state_receiver: watch::Receiver<DeviceConnectionState>,
    incoming_state_sender: watch::Sender<DeviceConnectionState>,
    incoming_state_receiver: watch::Receiver<DeviceConnectionState>,
}

impl FakeDeviceConnectionContext {
    fn new() -> Self {
        let (outgoing_tx, outgoing_rx) = watch::channel(DeviceConnectionState::Inactive);
        let (incoming_tx, incoming_rx) = watch::channel(DeviceConnectionState::Inactive);
        Self {
            inner: Arc::new(Mutex::new(FakeDeviceConnectionInner {
                last_func_calls: vec![],
                add_endpoint_results: vec![],
                adhoc_network_manager: None,
            })),
            outgoing_state_sender: outgoing_tx,
            outgoing_state_receiver: outgoing_rx,
            incoming_state_sender: incoming_tx,
            incoming_state_receiver: incoming_rx,
        }
    }
}

struct FakeDeviceConnectionInner {
    last_func_calls: Vec<DeviceConnectionFuncCall>,
    add_endpoint_results: Vec<Result<InitialChannelResult, ConnectionError>>,
    adhoc_network_manager: Option<Arc<AsyncMutex<AdhocNetworkManager>>>,
}

#[derive(Debug)]
pub(super) enum DeviceConnectionFuncCall {
    New,
    AddEndpoint(EndpointRequest),
    UpdateConnectionConstraints(DiscoveryProtocol, ConnectionConstraints, bool),
    AddIncomingEndpoint,
    EndpointStatusReceiver,
    ConnectionLifecycleReceiver,
    IncomingConnectionState,
}

#[derive(Clone)]
pub(super) struct FakeDeviceConnection {
    inner: Arc<Mutex<FakeDeviceConnectionInner>>,
    outgoing_state_receiver: watch::Receiver<DeviceConnectionState>,
    incoming_state_receiver: watch::Receiver<DeviceConnectionState>,
}

impl FakeDeviceConnection {
    pub(super) fn reset() {
        let mut inner = DEVICE_CONNECTION_CONTEXT.inner.lock().unwrap();
        inner.last_func_calls.clear();
        inner.add_endpoint_results.clear();
        inner.adhoc_network_manager = None;
        let _ =
            DEVICE_CONNECTION_CONTEXT.outgoing_state_sender.send(DeviceConnectionState::Inactive);
        let _ =
            DEVICE_CONNECTION_CONTEXT.incoming_state_sender.send(DeviceConnectionState::Inactive);
    }

    pub(super) fn last_func_call() -> Option<DeviceConnectionFuncCall> {
        DEVICE_CONNECTION_CONTEXT.inner.lock().unwrap().last_func_calls.pop()
    }

    pub(super) fn set_add_endpoint_result(result: Result<InitialChannelResult, ConnectionError>) {
        DEVICE_CONNECTION_CONTEXT.inner.lock().unwrap().add_endpoint_results.push(result);
    }

    pub(super) fn set_outgoing_connection_state(state: DeviceConnectionState) {
        let _ = DEVICE_CONNECTION_CONTEXT.outgoing_state_sender.send(state);
    }

    pub(super) fn set_incoming_connection_state(state: DeviceConnectionState) {
        let _ = DEVICE_CONNECTION_CONTEXT.incoming_state_sender.send(state);
    }

    pub(super) fn adhoc_network_manager() -> Option<Arc<AsyncMutex<AdhocNetworkManager>>> {
        DEVICE_CONNECTION_CONTEXT.inner.lock().unwrap().adhoc_network_manager.clone()
    }
}

#[async_trait]
impl DeviceConnection for FakeDeviceConnection {
    fn new(
        _protocol_impl: Arc<dyn CommunicationProtocolImpl>,
        _medium_manager: Arc<dyn MediumManager>,
        _connection_info_list_receiver: watch::Receiver<Vec<ConnectionInfo>>,
        adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
        _migration_lock: Arc<AsyncMutex<()>>,
    ) -> Self {
        let mut inner = DEVICE_CONNECTION_CONTEXT.inner.lock().unwrap();
        inner.last_func_calls.push(DeviceConnectionFuncCall::New);
        inner.adhoc_network_manager = Some(adhoc_network_manager);
        let _ = DEVICE_CONNECTION_CONTEXT.outgoing_state_sender.send(DeviceConnectionState::Active);
        Self {
            inner: DEVICE_CONNECTION_CONTEXT.inner.clone(),
            outgoing_state_receiver: DEVICE_CONNECTION_CONTEXT.outgoing_state_receiver.clone(),
            incoming_state_receiver: DEVICE_CONNECTION_CONTEXT.incoming_state_receiver.clone(),
        }
    }

    async fn add_endpoint(
        &mut self,
        request: EndpointRequest,
    ) -> Result<InitialChannelResult, ConnectionError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(DeviceConnectionFuncCall::AddEndpoint(request));
        inner
            .add_endpoint_results
            .pop()
            .expect("FakeDeviceConnection::add_endpoint called but no result configured")
    }

    async fn update_connection_constraints(
        &mut self,
        discovery_protocol: DiscoveryProtocol,
        connection_constraints: ConnectionConstraints,
        is_incoming_connection: bool,
    ) -> Result<(), ConnectionError> {
        self.inner.lock().unwrap().last_func_calls.push(
            DeviceConnectionFuncCall::UpdateConnectionConstraints(
                discovery_protocol,
                connection_constraints,
                is_incoming_connection,
            ),
        );
        Ok(())
    }

    async fn add_incoming_endpoint(
        &mut self,
        _connection_medium: ConnectionMedium,
        _service_connection: Box<dyn ServiceConnection>,
        _auth_result: ProtocolAuthenticationResult,
    ) -> AuthenticationChannelResult {
        self.inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(DeviceConnectionFuncCall::AddIncomingEndpoint);
        AuthenticationChannelResult::Unconfirmed(Box::new(FakeUnconfirmedEndpointChannel::new(
            None,
            vec![],
            "1234".to_string(),
            UnconfirmedRelationship::Public,
            None,
        )))
    }

    fn endpoint_status_receiver(
        &mut self,
    ) -> Result<mpsc::Receiver<(DiscoveryProtocol, ConnectionStatusChange)>, AlreadySubscribed>
    {
        // Return a dummy channel
        let (_, rx) = mpsc::channel(1);
        Ok(rx)
    }

    fn outgoing_connection_state(&self) -> watch::Receiver<DeviceConnectionState> {
        self.outgoing_state_receiver.clone()
    }

    fn incoming_connection_state(&self) -> watch::Receiver<DeviceConnectionState> {
        self.incoming_state_receiver.clone()
    }
}

// Global state to allow inspection of calls for CommunicationProtocolImpl
static COMMUNICATION_PROTOCOL_CONTEXT: LazyLock<FakeCommunicationProtocolContext> =
    LazyLock::new(FakeCommunicationProtocolContext::new);

struct FakeCommunicationProtocolContext {
    inner: Arc<Mutex<FakeCommunicationProtocolInner>>,
}

impl FakeCommunicationProtocolContext {
    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(FakeCommunicationProtocolInner {
                last_func_calls: vec![],
                setup_server_results: vec![],
                connect_results: vec![],
            })),
        }
    }
}

pub(crate) struct FakeCommunicationProtocolImpl {
    inner: Arc<Mutex<FakeCommunicationProtocolInner>>,
}

struct FakeCommunicationProtocolInner {
    last_func_calls: Vec<CommunicationProtocolFuncCall>,
    setup_server_results: Vec<Result<Box<dyn Server>, ProtocolImplError>>,
    connect_results: Vec<ProtocolConnectionResult>,
}

#[derive(Debug)]
pub(crate) enum CommunicationProtocolFuncCall {
    SetupServerThroughSocket,
    SetupServerByNetwork,
    Connect(DiscoveryProtocol, Option<Vec<u8>>, Option<IdentityHandle>),
}

impl FakeCommunicationProtocolImpl {
    pub(crate) fn new() -> Self {
        Self { inner: COMMUNICATION_PROTOCOL_CONTEXT.inner.clone() }
    }

    pub(crate) fn reset() {
        let mut inner = COMMUNICATION_PROTOCOL_CONTEXT.inner.lock().unwrap();
        inner.last_func_calls.clear();
        inner.setup_server_results.clear();
        inner.connect_results.clear();
    }

    pub(crate) fn last_func_call() -> Option<CommunicationProtocolFuncCall> {
        COMMUNICATION_PROTOCOL_CONTEXT.inner.lock().unwrap().last_func_calls.pop()
    }

    pub(crate) fn set_setup_server_result(result: Result<Box<dyn Server>, ProtocolImplError>) {
        COMMUNICATION_PROTOCOL_CONTEXT.inner.lock().unwrap().setup_server_results.push(result);
    }

    pub(crate) fn set_connect_result(
        result: Result<
            (Box<dyn ServiceConnection>, ProtocolAuthenticationResult),
            ProtocolImplError,
        >,
    ) {
        COMMUNICATION_PROTOCOL_CONTEXT.inner.lock().unwrap().connect_results.push(result);
    }
}

#[async_trait]
impl CommunicationProtocolImpl for FakeCommunicationProtocolImpl {
    fn communication_protocol(&self) -> crate::connection::CommunicationProtocol {
        crate::connection::CommunicationProtocol::Unified
    }

    async fn setup_server_through_socket(
        &self,
        _server_socket: ServerSocket,
    ) -> Result<Box<dyn Server>, ProtocolImplError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(CommunicationProtocolFuncCall::SetupServerThroughSocket);
        inner.setup_server_results.pop().expect("No result for setup_server_through_socket")
    }

    async fn setup_server_by_network(
        &self,
        _network: Arc<AsyncMutex<Box<dyn Network>>>,
    ) -> Result<Box<dyn Server>, ProtocolImplError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(CommunicationProtocolFuncCall::SetupServerByNetwork);
        inner.setup_server_results.pop().expect("No result for setup_server_by_network")
    }

    async fn connect(
        &self,
        discovery_protocol: DiscoveryProtocol,
        _client_connection_method: ClientConnectionMethod,
        handshake_data: Option<Vec<u8>>,
        identity_handle: Option<IdentityHandle>,
    ) -> Result<(Box<dyn ServiceConnection>, ProtocolAuthenticationResult), ProtocolImplError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(CommunicationProtocolFuncCall::Connect(
            discovery_protocol,
            handshake_data,
            identity_handle,
        ));
        inner.connect_results.remove(0)
    }
}

pub(crate) struct FakeServer {
    pub(super) incoming_connection_rx: Option<ProtocolConnectionReceiver>,
}

impl FakeServer {
    pub(crate) fn new(
        incoming_connection_rx: mpsc::Receiver<(
            DeviceUniqueId,
            Box<dyn ServiceConnection>,
            ProtocolAuthenticationResult,
        )>,
    ) -> Self {
        Self { incoming_connection_rx: Some(incoming_connection_rx) }
    }
}

#[async_trait]
impl Server for FakeServer {
    fn incoming_connections(
        &mut self,
    ) -> Result<
        mpsc::Receiver<(DeviceUniqueId, Box<dyn ServiceConnection>, ProtocolAuthenticationResult)>,
        AlreadySubscribed,
    > {
        self.incoming_connection_rx.take().ok_or(AlreadySubscribed {})
    }

    async fn teardown(&mut self) {}

    fn active_state(&self) -> watch::Receiver<ServerActiveState> {
        let (_tx, rx) = watch::channel(ServerActiveState::Active);
        rx
    }

    fn local_addr(&self) -> SocketAddr {
        "127.0.0.1:0".parse().unwrap()
    }
}

#[derive(Clone)]
pub(crate) struct FakeServiceConnection {
    pub(super) discovery_protocol: DiscoveryProtocol,
    pub(super) signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    pub(super) on_closed_tx: Arc<Mutex<Option<oneshot::Sender<ChannelCloseSource>>>>,
}

impl FakeServiceConnection {
    pub(crate) fn new(
        discovery_protocol: DiscoveryProtocol,
        signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    ) -> Self {
        Self { discovery_protocol, signaling_channel, on_closed_tx: Arc::new(Mutex::new(None)) }
    }

    pub(crate) fn trigger_close(&self, source: ChannelCloseSource) {
        if let Some(tx) = self.on_closed_tx.lock().unwrap().take() {
            let _ = tx.send(source);
        }
    }
}

#[async_trait]
impl ServiceConnection for FakeServiceConnection {
    fn discovery_protocol(&self) -> &DiscoveryProtocol {
        &self.discovery_protocol
    }

    fn associated_signaling_channel(&self) -> Arc<AsyncMutex<Box<dyn SignalingChannel>>> {
        self.signaling_channel.clone()
    }

    async fn accept(&mut self) -> Result<(), ConnectionError> {
        Ok(())
    }

    async fn reject(
        self: Box<Self>,
        _channel_close_source: ChannelCloseSource,
    ) -> Result<(), ConnectionError> {
        Ok(())
    }

    fn send(&mut self, _payload: Payload) -> bool {
        true
    }

    fn cancel(&mut self, _payload_id: PayloadId) {}

    fn outgoing_transfer_events(&self) -> broadcast::Receiver<(PayloadId, OutgoingTransferState)> {
        let (_tx, rx) = broadcast::channel(1);
        rx
    }

    fn on_incoming_transfer_event(
        &mut self,
    ) -> Result<mpsc::Receiver<IncomingTransferEvent>, AlreadySubscribed> {
        let (_, rx) = mpsc::channel(1);
        Ok(rx)
    }

    async fn disconnect(
        self: Box<Self>,
        _channel_close_source: ChannelCloseSource,
    ) -> Result<(), ConnectionError> {
        Ok(())
    }

    fn on_closed(&self) -> Result<oneshot::Receiver<ChannelCloseSource>, AlreadySubscribed> {
        let (tx, rx) = oneshot::channel();
        let mut on_closed_tx = self.on_closed_tx.lock().unwrap();
        if on_closed_tx.is_some() {
            return Err(AlreadySubscribed {});
        }
        *on_closed_tx = Some(tx);
        Ok(rx)
    }
}

struct FakeSignalingChannelInner {
    last_func_calls: Vec<SignalingChannelFuncCall>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum SignalingChannelFuncCall {
    Reconnect(ClientConnectionMethod),
    MigrateTo,
    SendUpgradeRequest(UpgradeCapability, i64),
}

#[derive(Clone)]
pub(crate) struct FakeSignalingChannel {
    inner: Arc<Mutex<FakeSignalingChannelInner>>,
    status_sender: watch::Sender<DeviceLinkStatus>,
    event_sender: mpsc::Sender<BwmNegotiationEvent>,
    // We need to store the receiver in a way that allows us to clone it or create new ones?
    // mpsc::Receiver is not cloneable. But `event_receiver` returns a Receiver.
    // Ideally we should create a new channel each time or use broadcast.
    // But `SignalingChannel::event_receiver` returns `mpsc::Receiver`.
    // Let's use broadcast and convert to mpsc, or just create a channel pair when `event_receiver` is called and store the sender.
    // Given the trait signature, `event_receiver` is called once.
    // Let's simplify: Allow the test to set the channel that will be returned.
    next_event_channel: Arc<Mutex<Option<mpsc::Receiver<BwmNegotiationEvent>>>>,
}

impl FakeSignalingChannel {
    pub(crate) fn new() -> Self {
        let (status_sender, _) = watch::channel(DeviceLinkStatus::Connected);
        let (event_sender, event_rx) = mpsc::channel(1); // Dummy
        Self {
            inner: Arc::new(Mutex::new(FakeSignalingChannelInner { last_func_calls: vec![] })),
            status_sender,
            event_sender,
            next_event_channel: Arc::new(Mutex::new(Some(event_rx))),
        }
    }

    pub(crate) fn last_func_call(&self) -> Option<SignalingChannelFuncCall> {
        self.inner.lock().unwrap().last_func_calls.pop()
    }

    pub(crate) fn set_status(&self, status: DeviceLinkStatus) {
        self.status_sender.send_modify(|m| *m = status);
    }

    pub(crate) fn get_event_sender(&self) -> mpsc::Sender<BwmNegotiationEvent> {
        self.event_sender.clone()
    }
}

#[async_trait]
impl SignalingChannel for FakeSignalingChannel {
    async fn send_upgrade_request(
        &self,
        capability: UpgradeCapability,
        nonce: i64,
    ) -> Result<(), ConnectionError> {
        self.inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(SignalingChannelFuncCall::SendUpgradeRequest(capability, nonce));
        Ok(())
    }

    async fn send_upgrade_response(
        &self,
        _response: crate::connection::endpoint::protocol::UpgradeResponse,
    ) -> Result<(), ConnectionError> {
        Ok(())
    }

    async fn send_medium_joined(&self, _socket_addr: SocketAddr) -> Result<(), ConnectionError> {
        Ok(())
    }

    fn event_receiver(&self) -> Result<mpsc::Receiver<BwmNegotiationEvent>, AlreadySubscribed> {
        self.next_event_channel.lock().unwrap().take().ok_or(AlreadySubscribed {})
    }

    async fn disconnect(&self) -> Result<(), ConnectionError> {
        Ok(())
    }

    async fn reconnect(&self, method: ClientConnectionMethod) -> Result<(), ProtocolImplError> {
        self.inner
            .lock()
            .unwrap()
            .last_func_calls
            .push(SignalingChannelFuncCall::Reconnect(method));
        Ok(())
    }

    async fn request_connection_constraints_change(
        &mut self,
        _protocol: DiscoveryProtocol,
        _constraints: ConnectionConstraints,
    ) -> Result<(), ProtocolImplError> {
        Ok(())
    }

    fn status(&self) -> watch::Receiver<DeviceLinkStatus> {
        self.status_sender.subscribe()
    }
}

#[derive(Clone)]
pub(super) struct FakeCommunicationProtocolImplCreator;

impl CommunicationProtocolImplCreator for FakeCommunicationProtocolImplCreator {
    fn create(
        _communication_protocol: crate::connection::CommunicationProtocol,
        _identity_codec: Arc<dyn identity_codec::api::Codec>,
    ) -> Box<dyn CommunicationProtocolImpl> {
        Box::new(FakeCommunicationProtocolImpl::new())
    }
}
