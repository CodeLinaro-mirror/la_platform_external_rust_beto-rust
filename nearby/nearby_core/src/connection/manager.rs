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

use crate::analytics::{
    get_logger, AnalyticsEvent, ConnectionDirection, ConnectionKey, EndpointSide,
};
use crate::connection::endpoint::{
    AuthenticatedEndpointChannel, AuthenticatedRelationship, AuthenticationChannelResult,
    ChannelCloseSource, ConnectingOrQueuedEndpointChannel, ConnectionStatusChange,
    ConnectionStatusNotifier, EndpointChannelManager, EndpointRequest, IncomingChannelInfo,
    InitialChannelResult, ReadyEndpointChannel, UnConfirmedEndpointChannel,
    UnconfirmedRelationship,
};
use crate::connection::transfer::{IncomingPayloadTracker, OutgoingPayloadTracker};
use crate::connection::{ConnectionError, ConnectionManager};
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::ConnectionEvent::{IncomingTransfer, OutgoingTransfer};
use crate::{
    AuthenticationResult, BetoCoreError, ConnectionConstraints, ConnectionEvent,
    ConnectionFailureCause, ConnectionHandle, ConnectionRequest, DiscoveryProtocol, FilePayload,
    IncomingTransferState, OutgoingTransferState, Payload, PayloadContent, PayloadId,
    PinCodeValidator,
};
use async_trait::async_trait;
use log::{info, warn};
use std::collections::HashMap;
use std::mem;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::{Receiver, Sender};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const CHANNEL_SIZE: usize = 10;

pub(crate) struct ConnectionManagerImpl {
    inner: Arc<ManagerInner>,
    virtual_connections: AsyncMutex<Receiver<IncomingChannelInfo>>,
}

struct ManagerInner {
    endpoint_channel_manager: Arc<dyn EndpointChannelManager>,
    handle_proxies: Mutex<HashMap<u64, HandleProxy>>,
    next_handle_id: AtomicU64,
    async_lock: AsyncMutex<()>,
}

/// A proxy for a `ConnectionHandle` that manages the state of a single connection.
struct HandleProxy {
    is_incoming_connection: bool,
    endpoint_channel_state: EndpointChannelState,
    connection_event_sender: Sender<ConnectionEvent>,
    device_unique_id: DeviceUniqueId,
    protocol: DiscoveryProtocol,
    /// Stores active outgoing payload trackers, keyed by payload ID.
    outgoing: HashMap<PayloadId, Box<dyn OutgoingPayloadTracker>>,
    /// Stores active incoming payload trackers, keyed by payload ID.
    incoming: HashMap<PayloadId, Box<dyn IncomingPayloadTracker>>,
    /// Task that manages the initial state transitions of the connection.
    init_task: JoinHandle<()>,
    /// Task that monitors for connection failure.
    channel_close_monitor_task: JoinHandle<()>,
    /// Task that monitors for incoming payloads.
    incoming_payload_monitor_task: Option<JoinHandle<()>>,
}

impl Drop for HandleProxy {
    fn drop(&mut self) {
        self.channel_close_monitor_task.abort();
        if let Some(incoming_payload_monitor_task) = self.incoming_payload_monitor_task.take() {
            incoming_payload_monitor_task.abort();
        }
    }
}

impl HandleProxy {
    /// Adds and monitors an outgoing payload tracker.
    ///
    /// This method inserts the given `tracker` into the `outgoing` HashMap and
    /// spawns a Tokio task to monitor its state changes, sending `OutgoingTransfer`
    /// events to the `connection_event_sender`.
    fn add_ongoing_payload_tracker(
        &mut self,
        payload_id: PayloadId,
        tracker: Box<dyn OutgoingPayloadTracker>,
    ) -> Result<(), BetoCoreError> {
        if self.outgoing.contains_key(&payload_id) {
            return Err(BetoCoreError::DuplicatePayload(payload_id));
        }
        let mut state_watcher = tracker.state();
        let sender = self.connection_event_sender.clone();
        let _ = self.outgoing.insert(payload_id, tracker);
        // SAFETY: Tokio task does not need to be polled to do work.
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            loop {
                let state = *state_watcher.borrow();
                match state {
                    OutgoingTransferState::TransferFailed => {
                        get_logger().log(AnalyticsEvent::OutgoingTransferFailed { payload_id });
                    }
                    OutgoingTransferState::TransferComplete => {
                        get_logger().log(AnalyticsEvent::OutgoingTransferComplete { payload_id });
                    }
                    OutgoingTransferState::Transferring { bytes_sent } => {
                        if bytes_sent == 0 {
                            get_logger().log(AnalyticsEvent::OutgoingTransferStart { payload_id });
                        }
                    }
                    _ => {}
                }
                if sender.send(OutgoingTransfer { payload_id, state }).await.is_err() {
                    warn!("Failed to send outgoing transfer update.");
                    return;
                }
                if state_watcher.changed().await.is_err() {
                    return;
                }
            }
        });
        Ok(())
    }

    /// Adds and monitors an incoming payload tracker.
    fn add_incoming_payload_tracker(
        &mut self,
        tracker: Box<dyn IncomingPayloadTracker>,
    ) -> Result<(), BetoCoreError> {
        let payload_id = tracker.payload_id();
        let incoming_payload_type = tracker.payload_type().clone();
        if self.incoming.contains_key(&payload_id) {
            return Err(BetoCoreError::DuplicatePayload(payload_id));
        }
        let mut state_watcher = tracker.state();
        let sender = self.connection_event_sender.clone();
        let _ = self.incoming.insert(payload_id, tracker);
        // SAFETY: Tokio task does not need to be polled to do work.
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            loop {
                let state = state_watcher.borrow().clone();
                match state {
                    IncomingTransferState::TransferFailed => {
                        get_logger().log(AnalyticsEvent::IncomingTransferFailed { payload_id });
                    }
                    IncomingTransferState::PayloadReceived { ref payload } => {
                        get_logger().log(AnalyticsEvent::IncomingTransferComplete {
                            payload_id,
                            size: get_payload_size(payload),
                        });
                    }
                    _ => {}
                }
                if sender
                    .send(IncomingTransfer {
                        payload_id,
                        incoming_payload_type: incoming_payload_type.clone(),
                        state,
                    })
                    .await
                    .is_err()
                {
                    warn!("Failed to send outgoing transfer update.");
                    return;
                }
                if state_watcher.changed().await.is_err() {
                    return;
                }
            }
        });
        Ok(())
    }

    /// Gets the `ConnectionKey` for this proxy.
    fn get_connection_key(&self) -> ConnectionKey {
        ConnectionKey {
            protocol: self.protocol.clone(),
            direction: self.is_incoming_connection.into(),
            device_unique_id: self.device_unique_id.clone(),
        }
    }
}

/// Represents the various states an endpoint channel can be in during its lifecycle.
enum EndpointChannelState {
    /// The connection is queued and waiting for resources.
    ConnectingOrQueued(CancellationToken),
    /// The connection is established but not yet authenticated.
    Unconfirmed(Box<dyn UnConfirmedEndpointChannel>),
    /// The connection is authenticated and secure.
    Authenticated(Box<dyn AuthenticatedEndpointChannel>),
    /// The connection is ready for payload transfer.
    Ready(Box<dyn ReadyEndpointChannel>),
    /// The channel has been taken, typically during a state transition.
    Taken,
}

impl std::fmt::Debug for EndpointChannelState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ConnectingOrQueued(_) => write!(f, "ConnectingOrQueued"),
            Self::Unconfirmed(_) => write!(f, "Unconfirmed"),
            Self::Authenticated(_) => write!(f, "Authenticated"),
            Self::Ready(_) => write!(f, "Ready"),
            Self::Taken => write!(f, "Taken"),
        }
    }
}

#[async_trait]
impl ConnectionManager for ConnectionManagerImpl {
    async fn initiate_outgoing_connection(
        &self,
        device_unique_id: DeviceUniqueId,
        protocol: DiscoveryProtocol,
        identity_handle: Option<IdentityHandle>,
        connection_request: ConnectionRequest,
    ) -> crate::connection::Result<Box<dyn ConnectionHandle>> {
        info!(
            "[NEARBY_FLOW] ConnectionManager: Initiating outgoing connection for {device_unique_id:?}"
        );
        if self.inner.proxy_exists(&device_unique_id, &protocol) {
            return Err(ConnectionError::ConnectionExists { protocol: protocol.clone() });
        }
        get_logger().log(AnalyticsEvent::ConnectionStarted {
            connection_key: ConnectionKey {
                protocol: protocol.clone(),
                direction: ConnectionDirection::Outgoing,
                device_unique_id: device_unique_id.clone(),
            },
        });
        let request = EndpointRequest::new(
            protocol.clone(),
            connection_request.connection_constraints,
            connection_request.handshake_data,
            identity_handle,
        );
        let (endpoint_channel, connection_status_notifier) = self
            .inner
            .endpoint_channel_manager
            .create_outgoing_connection(device_unique_id.clone(), request)
            .await?;
        self.inner
            .clone()
            .create_handle(device_unique_id, protocol, endpoint_channel, connection_status_notifier)
            .await
    }

    async fn virtual_incoming_connection(
        &self,
    ) -> Option<(DiscoveryProtocol, Box<dyn ConnectionHandle>)> {
        let mut virtual_connections = self.virtual_connections.lock().await;
        while let Some(incoming_channel_info) = virtual_connections.recv().await {
            if let Ok(result) =
                self.inner.clone().handle_incoming_connection(incoming_channel_info).await
            {
                return Some(result);
            }
        }
        None
    }
}

impl ConnectionManagerImpl {
    /// Creates a new `ConnectionManagerImpl`.
    pub(super) fn new(mut endpoint_channel_manager: Box<dyn EndpointChannelManager>) -> Self {
        let virtual_connections = AsyncMutex::new(
            // SAFETY: ConnectionManager is the only consumer of virtual connections.
            #[allow(clippy::expect_used)]
            endpoint_channel_manager.virtual_connections().expect("Never subscribe twice"),
        );
        let inner = ManagerInner {
            endpoint_channel_manager: Arc::from(endpoint_channel_manager),
            handle_proxies: Default::default(),
            next_handle_id: Default::default(),
            async_lock: Default::default(),
        };
        Self { inner: Arc::new(inner), virtual_connections }
    }
}

/// The concrete implementation of the `ConnectionHandle` trait.
#[derive(Clone)]
struct ConnectionHandleImpl {
    handle_id: u64,
    manager_inner: Arc<ManagerInner>,
    connection_event_receiver: Arc<AsyncMutex<Receiver<ConnectionEvent>>>,
}

#[async_trait]
impl ConnectionHandle for ConnectionHandleImpl {
    fn box_clone(&self) -> Box<dyn ConnectionHandle> {
        Box::new(self.clone())
    }

    async fn event(&self) -> Option<ConnectionEvent> {
        self.connection_event_receiver.lock().await.recv().await
    }

    async fn update_connection_constraints(
        &self,
        connection_constraints: ConnectionConstraints,
    ) -> Result<(), BetoCoreError> {
        let (device_unique_id, protocol, is_incoming_connection) = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut proxies =
                self.manager_inner.handle_proxies.lock().expect("Client proxies mutex poisoned");
            let proxy = proxies.get_mut(&self.handle_id).ok_or(BetoCoreError::InvalidHandle)?;
            (proxy.device_unique_id.clone(), proxy.protocol.clone(), proxy.is_incoming_connection)
        };
        self.manager_inner
            .endpoint_channel_manager
            .update_connection_constraints(
                device_unique_id,
                protocol,
                connection_constraints,
                is_incoming_connection,
            )
            .await
            .map_err(|e| BetoCoreError::BandwidthRequirementUpdate(e.to_string()))
    }

    fn send(&self, payload: Payload) -> Result<(), BetoCoreError> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut proxies =
            self.manager_inner.handle_proxies.lock().expect("Client proxies mutex poisoned");
        let proxy = proxies.get_mut(&self.handle_id).ok_or(BetoCoreError::InvalidHandle)?;
        let connection_key = proxy.get_connection_key();
        // If the endpoint channel is in the Ready state, send the payload.
        // The `ReadyEndpointChannel::send` method returns an `OutgoingPayloadTracker`
        // which is then added to the proxy for monitoring.
        if let EndpointChannelState::Ready(ready) = &mut proxy.endpoint_channel_state {
            get_logger().log(AnalyticsEvent::OutgoingTransferInit {
                connection_key,
                payload_id: payload.id,
                size: get_payload_size(&payload),
                payload_type: payload.content().into(),
            });
            let payload_id = payload.id;
            let tracker = ready.send(payload);
            proxy.add_ongoing_payload_tracker(payload_id, tracker)
        } else {
            Err(BetoCoreError::TrySendPayloadOverUnsecuredChannel(self.handle_id))
        }
    }

    fn cancel(&self, payload_id: PayloadId) -> Result<(), BetoCoreError> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut proxies =
            self.manager_inner.handle_proxies.lock().expect("Client proxies mutex poisoned");
        let proxy = proxies.get_mut(&self.handle_id).ok_or(BetoCoreError::InvalidHandle)?;
        // Attempt to cancel an incoming payload.
        if let Some(incoming_payload_tracker) = proxy.incoming.remove(&payload_id) {
            incoming_payload_tracker.cancel();
            return Ok(());
        }
        // Attempt to cancel an outgoing payload.
        if let Some(outgoing_payload_tracker) = proxy.outgoing.remove(&payload_id) {
            outgoing_payload_tracker.cancel();
            return Ok(());
        }
        Err(BetoCoreError::UnknownPayload(payload_id))
    }

    async fn close(self: Box<Self>, reason: Option<Vec<u8>>) {
        self.manager_inner.close_connection(self.handle_id, reason).await;
    }
}

impl ManagerInner {
    /// Closes the connection for a given handle ID.
    pub async fn close_connection(&self, handle_id: u64, reason: Option<Vec<u8>>) {
        info!("Manager: Closing connection for handle {handle_id}");
        let mut proxy = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut proxies = self.handle_proxies.lock().expect("Client proxies mutex poisoned");
            let Some(proxy) = proxies.remove(&handle_id) else {
                warn!("Client proxy not found in manager: handle {handle_id}");
                return;
            };
            proxy
        };

        let endpoint_channel =
            mem::replace(&mut proxy.endpoint_channel_state, EndpointChannelState::Taken);
        let connection_key = proxy.get_connection_key();
        match endpoint_channel {
            EndpointChannelState::ConnectingOrQueued(cancellation_token) => {
                get_logger().log(AnalyticsEvent::ConnectionRejected {
                    connection_key,
                    endpoint: EndpointSide::Local,
                    reason,
                });
                cancellation_token.cancel();
            }
            EndpointChannelState::Unconfirmed(unconfirmed) => {
                get_logger().log(AnalyticsEvent::ConnectionRejected {
                    connection_key,
                    endpoint: EndpointSide::Local,
                    reason: reason.clone(),
                });
                unconfirmed.reject(ChannelCloseSource::Remote { reason }).await;
            }
            EndpointChannelState::Authenticated(secured) => {
                get_logger().log(AnalyticsEvent::ConnectionRejected {
                    connection_key,
                    endpoint: EndpointSide::Local,
                    reason: reason.clone(),
                });
                secured.disconnect(ChannelCloseSource::Remote { reason }).await;
            }
            EndpointChannelState::Ready(ready) => {
                get_logger().log(AnalyticsEvent::ConnectionDisconnected {
                    connection_key,
                    endpoint: EndpointSide::Local,
                    reason: reason.clone(),
                });
                ready.disconnect(ChannelCloseSource::Remote { reason }).await;
            }
            _ => {
                warn!("Closing connection in unexpected state: {endpoint_channel:?}");
            }
        }
    }

    /// Checks if a proxy already exists for a given device and protocol.
    fn proxy_exists(
        &self,
        device_unique_id: &DeviceUniqueId,
        protocol: &DiscoveryProtocol,
    ) -> bool {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let proxies = self.handle_proxies.lock().expect("Client proxies mutex poisoned");
        proxies
            .values()
            .any(|proxy| proxy.device_unique_id == *device_unique_id && proxy.protocol == *protocol)
    }

    /// Creates a new `ConnectionHandle` and its associated proxy.
    async fn create_handle(
        self: Arc<Self>,
        device_unique_id: DeviceUniqueId,
        protocol: DiscoveryProtocol,
        initial_channel_result: InitialChannelResult,
        connection_status_notifier: ConnectionStatusNotifier,
    ) -> crate::connection::Result<Box<dyn ConnectionHandle>> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut client_proxies = self.handle_proxies.lock().expect("Client proxies mutex poisoned");
        let (connection_event_sender, connection_event_receiver) = mpsc::channel(CHANNEL_SIZE);
        let handle_id = self.next_handle_id.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (endpoint_channel_state, init_task) = match initial_channel_result {
            InitialChannelResult::ConnectingOrQueued(connecting_or_queued) => {
                if connecting_or_queued.queued() {
                    // SAFETY: This is the first event, and we still hold the receiver, so it never fails.
                    #[allow(clippy::expect_used)]
                    connection_event_sender
                        .try_send(ConnectionEvent::Queued)
                        .expect("Failed to send event to manager");
                }
                (
                    EndpointChannelState::ConnectingOrQueued(
                        connecting_or_queued.cancellation_token(),
                    ),
                    self.clone().wait_until_connected(handle_id, connecting_or_queued),
                )
            }
            InitialChannelResult::AuthenticationResult(endpoint_channel) => {
                get_logger().log(AnalyticsEvent::ConnectionInit {
                    connection_key: ConnectionKey {
                        protocol: protocol.clone(),
                        direction: ConnectionDirection::Outgoing,
                        device_unique_id: device_unique_id.clone(),
                    },
                });
                self.clone().process_initialized_connection(
                    handle_id,
                    endpoint_channel,
                    connection_event_sender.clone(),
                )
            }
        };
        let proxy = HandleProxy {
            is_incoming_connection: false,
            endpoint_channel_state,
            connection_event_sender,
            device_unique_id,
            protocol,
            outgoing: Default::default(),
            incoming: Default::default(),
            init_task,
            channel_close_monitor_task: self
                .clone()
                .monitor_connection_status(handle_id, connection_status_notifier),
            incoming_payload_monitor_task: None,
        };

        let _ = client_proxies.insert(handle_id, proxy);
        Ok(Box::new(ConnectionHandleImpl {
            handle_id,
            manager_inner: self.clone(),
            connection_event_receiver: Arc::new(AsyncMutex::new(connection_event_receiver)),
        }))
    }

    /// Spawns a task that waits for a connecting or queued connection to be established.
    fn wait_until_connected(
        self: Arc<Self>,
        handle_id: u64,
        queued: Box<dyn ConnectingOrQueuedEndpointChannel>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            info!("Handle {handle_id} is waiting for connection complete");
            let child_token = queued.cancellation_token().child_token();
            let Ok(result) = queued.wait_until_connected().await else {
                return;
            };
            let _async_lock = self.async_lock.lock().await;
            if child_token.is_cancelled() {
                match result {
                    AuthenticationChannelResult::Unconfirmed(unconfirmed) => {
                        unconfirmed.reject(ChannelCloseSource::Remote { reason: None }).await;
                    }
                    AuthenticationChannelResult::Authenticated(authenticated) => {
                        authenticated.disconnect(ChannelCloseSource::Remote { reason: None }).await;
                    }
                }
                return;
            }
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut client_proxies =
                self.handle_proxies.lock().expect("Client proxies mutex poisoned");
            if let Some(proxy) = client_proxies.get_mut(&handle_id) {
                get_logger().log(AnalyticsEvent::ConnectionInit {
                    connection_key: proxy.get_connection_key(),
                });
                let (endpoint_channel_state, init_task) =
                    self.clone().process_initialized_connection(
                        handle_id,
                        result,
                        proxy.connection_event_sender.clone(),
                    );
                proxy.endpoint_channel_state = endpoint_channel_state;
                proxy.init_task = init_task;
            }
        })
    }

    fn process_initialized_connection(
        self: Arc<Self>,
        handle_id: u64,
        endpoint_channel: AuthenticationChannelResult,
        event_sender: Sender<ConnectionEvent>,
    ) -> (EndpointChannelState, JoinHandle<()>) {
        let (event, endpoint_channel, init_task) = match endpoint_channel {
            AuthenticationChannelResult::Unconfirmed(unconfirmed) => {
                let (tx, rx) = oneshot::channel();
                let token_validator = Box::new(PinCodeValidatorImpl {
                    pin_code: unconfirmed.pin_code().to_string(),
                    acceptance_sender: tx,
                });
                (
                    ConnectionEvent::ConnectionInit {
                        device_info: unconfirmed.device_info().clone(),
                        auth_result: match unconfirmed.relationship() {
                            UnconfirmedRelationship::Acquaintances => {
                                AuthenticationResult::Acquaintances {
                                    pin_code_validator: token_validator,
                                }
                            }
                            UnconfirmedRelationship::Public => {
                                AuthenticationResult::Public { pin_code_validator: token_validator }
                            }
                        },
                        provider: None,
                        handshake_data: unconfirmed.handshake_data(),
                    },
                    EndpointChannelState::Unconfirmed(unconfirmed),
                    self.clone().wait_for_confirmation(handle_id, rx),
                )
            }

            AuthenticationChannelResult::Authenticated(authenticated) => (
                ConnectionEvent::ConnectionInit {
                    device_info: authenticated.device_info().clone(),
                    auth_result: match authenticated.relationship() {
                        AuthenticatedRelationship::Private => AuthenticationResult::Private,
                        AuthenticatedRelationship::MutualAcquaintances => {
                            AuthenticationResult::MutualAcquaintances
                        }
                    },
                    provider: authenticated.provider(),
                    handshake_data: authenticated.handshake_data(),
                },
                EndpointChannelState::Authenticated(authenticated),
                self.clone().auto_accept(handle_id),
            ),
        };
        // SAFETY: This is the first event, and we still hold the receiver, so it never fails.
        #[allow(clippy::expect_used)]
        event_sender.try_send(event).expect("Failed to send event to manager");
        (endpoint_channel, init_task)
    }

    /// Spawns a task that monitors for the connection status changes.
    ///
    /// When the channel is closed, this task determines whether it was due to a remote
    /// disconnection or a connection failure and sends the appropriate `ConnectionEvent`.
    /// It also removes the connection's proxy from the manager's list of active connections.
    fn monitor_connection_status(
        self: Arc<Self>,
        handle_id: u64,
        mut connection_status_notifier: ConnectionStatusNotifier,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(status) = connection_status_notifier.recv().await {
                match status {
                    ConnectionStatusChange::Connected => {
                        // We intentionally do nothing here because the state transition to Ready
                        // is handled by the auto_accept task. This avoids redundant state
                        // replacements and event dispatches.
                    }
                    ConnectionStatusChange::Closed(close_source) => {
                        let proxy = {
                            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                            #[allow(clippy::expect_used)]
                            let mut client_proxies =
                                self.handle_proxies.lock().expect("Client proxies mutex poisoned");
                            client_proxies.remove(&handle_id)
                        };
                        if let Some(proxy) = proxy {
                            let event = match close_source {
                                ChannelCloseSource::Remote { reason } => {
                                    get_logger().log(AnalyticsEvent::ConnectionDisconnected {
                                        connection_key: proxy.get_connection_key(),
                                        endpoint: EndpointSide::Remote,
                                        reason: reason.clone(),
                                    });
                                    ConnectionEvent::Disconnected { reason }
                                }
                                ChannelCloseSource::Failure { cause } => {
                                    get_logger().log(AnalyticsEvent::ConnectionFailed {
                                        connection_key: proxy.get_connection_key(),
                                        cause,
                                    });
                                    ConnectionEvent::ConnectionFailed { cause }
                                }
                                ChannelCloseSource::Local => {
                                    return;
                                }
                            };
                            if proxy.connection_event_sender.send(event).await.is_err() {
                                warn!("Connection close event dropped");
                            }
                        }
                    }
                    ConnectionStatusChange::BandwidthUpgradeFailed { should_close } => {
                        if let Some(connection_key) = self.clone().get_connection_key(handle_id) {
                            get_logger().log(AnalyticsEvent::BandwidthUpgradeFailed {
                                connection_key,
                                should_close,
                            });
                        }
                        if !should_close {
                            let connection_event_sender = {
                                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                                #[allow(clippy::expect_used)]
                                self.handle_proxies
                                    .lock()
                                    .expect("Client proxies mutex poisoned")
                                    .get(&handle_id)
                                    .map(|p| p.connection_event_sender.clone())
                            };
                            if let Some(connection_event_sender) = connection_event_sender {
                                if connection_event_sender
                                    .send(ConnectionEvent::BandwidthUpgradeFailed)
                                    .await
                                    .is_err()
                                {
                                    warn!("Bandwidth upgrade failure event dropped");
                                }
                            }
                            return;
                        }
                        let proxy = {
                            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                            #[allow(clippy::expect_used)]
                            let mut client_proxies =
                                self.handle_proxies.lock().expect("Client proxies mutex poisoned");
                            client_proxies.remove(&handle_id)
                        };
                        if let Some(mut proxy) = proxy {
                            let endpoint_channel = mem::replace(
                                &mut proxy.endpoint_channel_state,
                                EndpointChannelState::Taken,
                            );
                            match endpoint_channel {
                                EndpointChannelState::Unconfirmed(unconfirmed) => {
                                    unconfirmed
                                        .reject(ChannelCloseSource::Failure {
                                            cause: ConnectionFailureCause::BandWidthUpgradeFailure,
                                        })
                                        .await;
                                }
                                EndpointChannelState::Authenticated(secured) => {
                                    secured
                                        .disconnect(ChannelCloseSource::Failure {
                                            cause: ConnectionFailureCause::BandWidthUpgradeFailure,
                                        })
                                        .await;
                                }
                                EndpointChannelState::Ready(ready) => {
                                    ready
                                        .disconnect(ChannelCloseSource::Failure {
                                            cause: ConnectionFailureCause::BandWidthUpgradeFailure,
                                        })
                                        .await;
                                }
                                _ => {}
                            }
                            get_logger().log(AnalyticsEvent::ConnectionFailed {
                                connection_key: proxy.get_connection_key(),
                                cause: ConnectionFailureCause::BandWidthUpgradeFailure,
                            });
                            if proxy
                                .connection_event_sender
                                .send(ConnectionEvent::ConnectionFailed {
                                    cause: ConnectionFailureCause::BandWidthUpgradeFailure,
                                })
                                .await
                                .is_err()
                            {
                                warn!("Bandwidth upgrade failure event dropped");
                            }
                        }
                    }
                    ConnectionStatusChange::BandwidthUpgraded { peer_ip_address } => {
                        let connection_event_sender = {
                            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                            #[allow(clippy::expect_used)]
                            self.handle_proxies
                                .lock()
                                .expect("Client proxies mutex poisoned")
                                .get(&handle_id)
                                .map(|p| p.connection_event_sender.clone())
                        };
                        if let Some(connection_event_sender) = connection_event_sender {
                            if connection_event_sender
                                .send(ConnectionEvent::BandwidthUpgraded { peer_ip_address })
                                .await
                                .is_err()
                            {
                                warn!("Bandwidth upgraded event dropped");
                            }
                        }
                        if let Some(connection_key) = self.clone().get_connection_key(handle_id) {
                            get_logger().log(AnalyticsEvent::BandwidthUpgraded { connection_key });
                        }
                    }
                }
            }
        })
    }

    /// Spawns a task that waits for user confirmation for an unconfirmed connection.
    fn wait_for_confirmation(
        self: Arc<Self>,
        handle_id: u64,
        confirmation_receiver: oneshot::Receiver<ConfirmationResult>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            if let Ok(result) = confirmation_receiver.await {
                let _global_lock = self.async_lock.lock().await;
                let (current_state, event_sender) = {
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::expect_used)]
                    let mut client_proxies =
                        self.handle_proxies.lock().expect("Client proxies mutex poisoned");
                    let Some(proxy) = client_proxies.get_mut(&handle_id) else {
                        return;
                    };

                    (
                        mem::replace(
                            &mut proxy.endpoint_channel_state,
                            EndpointChannelState::Taken,
                        ),
                        proxy.connection_event_sender.clone(),
                    )
                };
                if let EndpointChannelState::Unconfirmed(unconfirmed) = current_state {
                    match result {
                        ConfirmationResult::Accepted => match unconfirmed.accept().await {
                            Ok(ready) => {
                                self.clone().to_ready_state(handle_id, ready);
                                if event_sender.send(ConnectionEvent::Connected).await.is_err() {
                                    warn!("Connection close event dropped");
                                }
                            }
                            Err(ConnectionError::RemoteRejected) => {
                                if let Some(connection_key) =
                                    self.clone().get_connection_key(handle_id)
                                {
                                    get_logger().log(AnalyticsEvent::ConnectionRejected {
                                        connection_key,
                                        endpoint: EndpointSide::Remote,
                                        reason: None,
                                    });
                                }
                                if event_sender.send(ConnectionEvent::Rejected).await.is_err() {
                                    warn!("Connection close event dropped");
                                }
                            }
                            _ => {}
                        },
                        ConfirmationResult::Rejected { reason } => {
                            if let Some(connection_key) = self.clone().get_connection_key(handle_id)
                            {
                                get_logger().log(AnalyticsEvent::ConnectionRejected {
                                    connection_key,
                                    endpoint: EndpointSide::Local,
                                    reason: reason.clone(),
                                });
                            }
                            unconfirmed.reject(ChannelCloseSource::Remote { reason }).await;
                        }
                    }
                } else {
                    // If the state has already transitioned concurrently (e.g., to `Ready`
                    // via `ConnectionStatusChange::Connected`), restore it instead of dropping
                    // it, which would leave the state as `Taken`.
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::expect_used)]
                    let mut client_proxies =
                        self.handle_proxies.lock().expect("Client proxies mutex poisoned");
                    if let Some(proxy) = client_proxies.get_mut(&handle_id) {
                        proxy.endpoint_channel_state = current_state;
                    }
                }
            }
        })
    }

    /// Spawns a task that automatically accepts an authenticated connection.
    fn auto_accept(self: Arc<Self>, handle_id: u64) -> JoinHandle<()> {
        tokio::spawn(async move {
            let _global_lock = self.async_lock.lock().await;
            let (state, event_sender) = {
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                let mut client_proxies =
                    self.handle_proxies.lock().expect("Client proxies mutex poisoned");
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                let Some(proxy) = client_proxies.get_mut(&handle_id) else {
                    return;
                };
                (
                    mem::replace(&mut proxy.endpoint_channel_state, EndpointChannelState::Taken),
                    proxy.connection_event_sender.clone(),
                )
            };

            if let EndpointChannelState::Authenticated(authenticated) = state {
                if let Ok(ready) = authenticated.accept().await {
                    self.clone().to_ready_state(handle_id, ready);
                    if event_sender.send(ConnectionEvent::Connected).await.is_err() {
                        warn!("Connected event dropped after auto accept");
                    }
                }
            } else {
                // If the state has already transitioned concurrently (e.g., to `Ready`
                // via `ConnectionStatusChange::Connected`), restore it instead of dropping
                // it, which would leave the state as `Taken`.
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                let mut client_proxies =
                    self.handle_proxies.lock().expect("Client proxies mutex poisoned");
                if let Some(proxy) = client_proxies.get_mut(&handle_id) {
                    proxy.endpoint_channel_state = state;
                }
            }
        })
    }

    /// Transitions a connection to the `Ready` state.
    fn to_ready_state(self: Arc<Self>, handle_id: u64, mut ready: Box<dyn ReadyEndpointChannel>) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut client_proxies = self.handle_proxies.lock().expect("Client proxies mutex poisoned");
        if let Some(proxy) = client_proxies.get_mut(&handle_id) {
            // SAFETY: This is the only place that the payload trackers are subscribed.
            #[allow(clippy::expect_used)]
            let receiver = ready.incoming_payload_trackers().expect("Never fails");
            proxy.incoming_payload_monitor_task =
                Some(self.clone().monitor_incoming_payload(handle_id, receiver));
            proxy.endpoint_channel_state = EndpointChannelState::Ready(ready);
        }
    }

    /// Spawns a task that monitors for incoming payloads and adds them to the proxy.
    fn monitor_incoming_payload(
        self: Arc<Self>,
        handle_id: u64,
        mut incoming_payloads: Receiver<Box<dyn IncomingPayloadTracker>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(tracker) = incoming_payloads.recv().await {
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::expect_used)]
                let mut proxies =
                    self.handle_proxies.lock().expect("Client proxies mutex poisoned");
                let Some(proxy) = proxies.get_mut(&handle_id) else { return };
                get_logger().log(AnalyticsEvent::IncomingTransferStart {
                    connection_key: proxy.get_connection_key(),
                    payload_id: tracker.payload_id(),
                    payload_type: tracker.payload_type().into(),
                });
                if let Err(e) = proxy.add_incoming_payload_tracker(tracker) {
                    warn!("Failed to add incoming payload: {e}");
                }
            }
        })
    }

    /// Handles an incoming connection by creating a handle and proxy for it.
    async fn handle_incoming_connection(
        self: Arc<Self>,
        incoming_channel: IncomingChannelInfo,
    ) -> crate::connection::Result<(DiscoveryProtocol, Box<dyn ConnectionHandle>)> {
        if self
            .proxy_exists(&incoming_channel.device_unique_id, &incoming_channel.discovery_protocol)
        {
            return Err(ConnectionError::ConnectionExists {
                protocol: incoming_channel.discovery_protocol,
            });
        }
        let handle_id = self.next_handle_id.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let mut client_proxies = self.handle_proxies.lock().expect("Client proxies mutex poisoned");
        let (connection_event_sender, connection_event_receiver) = mpsc::channel(CHANNEL_SIZE);
        get_logger().log(AnalyticsEvent::ConnectionStarted {
            connection_key: ConnectionKey {
                protocol: incoming_channel.discovery_protocol.clone(),
                direction: ConnectionDirection::Incoming,
                device_unique_id: incoming_channel.device_unique_id.clone(),
            },
        });
        let (endpoint_channel_state, init_task) = self.clone().process_initialized_connection(
            handle_id,
            incoming_channel.endpoint_channel,
            connection_event_sender.clone(),
        );
        let proxy = HandleProxy {
            is_incoming_connection: true,
            endpoint_channel_state,
            connection_event_sender,
            outgoing: Default::default(),
            incoming: Default::default(),
            device_unique_id: incoming_channel.device_unique_id,
            protocol: incoming_channel.discovery_protocol.clone(),
            init_task,
            channel_close_monitor_task: self
                .clone()
                .monitor_connection_status(handle_id, incoming_channel.connection_status_notifier),
            incoming_payload_monitor_task: None,
        };

        let _ = client_proxies.insert(handle_id, proxy);
        Ok((
            incoming_channel.discovery_protocol,
            Box::new(ConnectionHandleImpl {
                handle_id,
                manager_inner: self.clone(),
                connection_event_receiver: Arc::new(AsyncMutex::new(connection_event_receiver)),
            }),
        ))
    }

    /// Gets the connection key for the handle id.
    /// Please don't call it when already hold the proxy.
    fn get_connection_key(self: Arc<Self>, handle_id: u64) -> Option<ConnectionKey> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::expect_used)]
        let client_proxies = self.handle_proxies.lock().expect("Client proxies mutex poisoned");
        client_proxies.get(&handle_id).map(|proxy| proxy.get_connection_key())
    }
}

// Gets the size of the payload.
fn get_payload_size(payload: &Payload) -> usize {
    match payload.content() {
        PayloadContent::Bytes(bytes) => bytes.len(),
        PayloadContent::File(file_payload) => match file_payload {
            FilePayload::FromFd { size, .. } => *size,
            FilePayload::FromPath { size, .. } => *size,
        },
        PayloadContent::Streaming(bytes) => bytes.len(),
    }
}

/// An implementation of `TokenValidator` that sends the result over a `oneshot` channel.
#[derive(Debug)]
struct PinCodeValidatorImpl {
    pin_code: String,
    acceptance_sender: oneshot::Sender<ConfirmationResult>,
}

impl PinCodeValidator for PinCodeValidatorImpl {
    fn pin_code(&self) -> &str {
        self.pin_code.as_ref()
    }

    fn accept(self: Box<Self>) {
        if self.acceptance_sender.send(ConfirmationResult::Accepted).is_err() {
            warn!("Client token validator accept error");
        }
    }

    fn reject(self: Box<Self>, reason: Option<Vec<u8>>) {
        if self.acceptance_sender.send(ConfirmationResult::Rejected { reason }).is_err() {
            warn!("Client token validator reject error");
        }
    }
}

/// The result of a confirmation (accept/reject) from the user.
#[derive(Debug)]
enum ConfirmationResult {
    Accepted,
    Rejected { reason: Option<Vec<u8>> },
}
