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
use crate::connection::endpoint::channels::ConnectingOrQueuedEndpointChannelImpl;
use crate::connection::endpoint::device_connection::incoming::{
    IncomingDeviceLink, IncomingDeviceLinkState,
};
use crate::connection::endpoint::device_connection::outgoing::{
    ClientConnectionInfo, OutgoingDeviceLink, OutgoingDeviceLinkState,
};
use crate::connection::endpoint::device_connection::{DeviceConnection, DeviceConnectionState};
use crate::connection::endpoint::protocol::{
    CommunicationProtocolImpl, DeviceLinkStatus, ProtocolAuthenticationResult, ServerInfo,
    ServiceConnection, SignalingChannel,
};
use crate::connection::endpoint::{
    AuthenticationChannelResult, ChannelCloseSource, ConnectingOrQueuedEndpointChannel,
    ConnectionStatusChange, EndpointRequest, InitialChannelResult,
};
use crate::connection::ConnectionError;
use crate::discovery::IdentityHandle;
use crate::medium::{ConnectionInfo, ConnectionMedium, MediumManager};
use crate::{
    AlreadySubscribed, ConnectionConstraints, ConnectionFailureCause,
    ConnectionTopologyConstraints, DiscoveryProtocol,
};
use async_trait::async_trait;
use log::{info, warn};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio::time::sleep;

const INCOMING_MEDIUM_FAILURE_WAIT_SECONDS: u64 = 20;
const STATUS_CHANNEL_CAPACITY: usize = 64;

#[allow(unused)]
pub(crate) struct DeviceConnectionImpl<ODL: OutgoingDeviceLink, IDL: IncomingDeviceLink> {
    inner: Arc<AsyncMutex<DeviceConnectionInner<ODL, IDL>>>,
    endpoint_status_receiver: Option<mpsc::Receiver<(DiscoveryProtocol, ConnectionStatusChange)>>,
    outgoing_connection_state_receiver: watch::Receiver<DeviceConnectionState>,
    incoming_connection_state_receiver: watch::Receiver<DeviceConnectionState>,
    connection_info_monitoring_task: JoinHandle<()>,
    outgoing_link_state_monitoring_task: JoinHandle<()>,

    incoming_link_state_monitoring_task: JoinHandle<()>,
}

#[allow(unused)]
struct DeviceConnectionInner<ODL: OutgoingDeviceLink, IDL: IncomingDeviceLink> {
    outgoing_endpoints: HashMap<DiscoveryProtocol, OutgoingEndpointInfo>,
    incoming_endpoints: HashMap<DiscoveryProtocol, IncomingEndpointInfo>,
    outgoing_device_link: ODL,
    incoming_device_link: IDL,
    outgoing_connection_state_sender: watch::Sender<DeviceConnectionState>,
    incoming_connection_state_sender: watch::Sender<DeviceConnectionState>,
    endpoint_status_sender: mpsc::Sender<(DiscoveryProtocol, ConnectionStatusChange)>,
    protocol_impl: Arc<dyn CommunicationProtocolImpl>,
}

impl<ODL: OutgoingDeviceLink, IDL: IncomingDeviceLink> Drop for DeviceConnectionImpl<ODL, IDL> {
    fn drop(&mut self) {
        self.connection_info_monitoring_task.abort();
        self.outgoing_link_state_monitoring_task.abort();
        self.incoming_link_state_monitoring_task.abort();
    }
}

#[async_trait]
impl<ODL: OutgoingDeviceLink, IDL: IncomingDeviceLink> DeviceConnection
    for DeviceConnectionImpl<ODL, IDL>
{
    fn new(
        protocol_impl: Arc<dyn CommunicationProtocolImpl>,
        medium_manager: Arc<dyn MediumManager>,
        mut connection_info_list_receiver: watch::Receiver<Vec<ConnectionInfo>>,
        adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
        migration_lock: Arc<AsyncMutex<()>>,
    ) -> Self {
        let (endpoint_status_sender, endpoint_status_receiver) =
            mpsc::channel(STATUS_CHANNEL_CAPACITY);
        let (outgoing_connection_state_sender, outgoing_connection_state_receiver) =
            watch::channel(DeviceConnectionState::Inactive);
        let (incoming_connection_state_sender, incoming_connection_state_receiver) =
            watch::channel(DeviceConnectionState::Inactive);
        let outgoing_device_link = ODL::new(
            medium_manager.clone(),
            adhoc_network_manager.clone(),
            migration_lock.clone(),
            connection_info_list_receiver.borrow_and_update().clone(),
        );
        let incoming_device_link =
            IDL::new(medium_manager.clone(), adhoc_network_manager, migration_lock);
        let outgoing_state_receiver = outgoing_device_link.state_receiver();
        let incoming_state_receiver = incoming_device_link.state_receiver();
        let inner = Arc::new(AsyncMutex::new(DeviceConnectionInner {
            outgoing_endpoints: HashMap::new(),
            incoming_endpoints: HashMap::new(),
            outgoing_device_link,
            incoming_device_link,
            outgoing_connection_state_sender: outgoing_connection_state_sender.clone(),
            incoming_connection_state_sender: incoming_connection_state_sender.clone(),
            endpoint_status_sender: endpoint_status_sender.clone(),
            protocol_impl: protocol_impl.clone(),
        }));
        let connection_info_monitoring_task =
            Self::monitor_connection_info_change(connection_info_list_receiver, inner.clone());
        let outgoing_link_state_monitoring_task = Self::monitor_outgoing_link_state_change(
            outgoing_state_receiver,
            inner.clone(),
            endpoint_status_sender.clone(),
            outgoing_connection_state_sender,
        );
        let incoming_link_state_monitoring_task = Self::monitor_incoming_link_state_change(
            incoming_state_receiver,
            inner.clone(),
            endpoint_status_sender.clone(),
            incoming_connection_state_sender,
        );
        Self {
            inner,
            endpoint_status_receiver: Some(endpoint_status_receiver),
            outgoing_connection_state_receiver,
            incoming_connection_state_receiver,
            connection_info_monitoring_task,
            outgoing_link_state_monitoring_task,
            incoming_link_state_monitoring_task,
        }
    }

    async fn add_endpoint(
        &mut self,
        request: EndpointRequest,
    ) -> Result<InitialChannelResult, ConnectionError> {
        info!("New outgoing connection request: {request:?}");
        let mut inner = self.inner.lock().await;
        if inner.outgoing_endpoints.contains_key(&request.discovery_protocol) {
            return Err(ConnectionError::DuplicatedServiceRequest {
                protocol: request.discovery_protocol,
            });
        }

        let link_state = inner.outgoing_device_link.state_receiver().borrow().clone();
        match link_state {
            OutgoingDeviceLinkState::None | OutgoingDeviceLinkState::Connecting => {
                inner
                    .outgoing_connection_state_sender
                    .send_modify(|m| *m = DeviceConnectionState::Active);
                let result = self.add_pending_endpoint(&mut inner, request);
                let constraints: Vec<_> =
                    inner.outgoing_endpoints.values().map(|e| e.connection_constraints()).collect();
                let aggregate = Self::calculate_aggregate_constraints(constraints);
                inner.outgoing_device_link.update_constraints(aggregate).await?;
                Ok(result)
            }
            OutgoingDeviceLinkState::PhysicalLinkEstablished {
                ref client_connection_info, ..
            } => {
                self.connect_established_link(
                    &mut inner,
                    request,
                    client_connection_info.clone(),
                    true,
                )
                .await
            }
            OutgoingDeviceLinkState::Connected { ref client_connection_info, .. } => {
                self.connect_established_link(
                    &mut inner,
                    request,
                    client_connection_info.clone(),
                    false,
                )
                .await
            }
            OutgoingDeviceLinkState::Failed { e } => Err(e.clone()),
        }
    }

    #[allow(unused)]
    async fn update_connection_constraints(
        &mut self,
        discovery_protocol: DiscoveryProtocol,
        connection_constraints: ConnectionConstraints,
        is_incoming_connection: bool,
    ) -> Result<(), ConnectionError> {
        let mut inner = self.inner.lock().await;

        if is_incoming_connection {
            // For incoming connections, update constraint if it's there
            if let Some(info) = inner.incoming_endpoints.get_mut(&discovery_protocol) {
                // Info currently doesn't store constraints, so this might be a no-op
                // in this simple placeholder depending on if it's required for later functionality
                info!(
                    "[DeviceConnection] Updated incoming constraints for {discovery_protocol:?}: {connection_constraints:?}"
                );
            } else {
                warn!("[DeviceConnection] Failed to update incoming constraints for {discovery_protocol:?}: Protocol not found");
                return Err(ConnectionError::DeviceNotConnectable);
            }
        } else if let Some(endpoint_info) = inner.outgoing_endpoints.get_mut(&discovery_protocol) {
            info!(
                "[DeviceConnection] Updating outgoing constraints for {discovery_protocol:?}: {connection_constraints:?}"
            );
            match endpoint_info {
                OutgoingEndpointInfo::Pending(pending) => {
                    pending.connection_constraints = connection_constraints;
                }
                OutgoingEndpointInfo::Connected(connected) => {
                    connected.connection_constraints = connection_constraints;
                }
            }

            let constraints: Vec<_> =
                inner.outgoing_endpoints.values().map(|e| e.connection_constraints()).collect();
            let aggregate = Self::calculate_aggregate_constraints(constraints);
            info!("[DeviceConnection] Aggregate outgoing constraints calculated: {aggregate:?}");
            return inner.outgoing_device_link.update_constraints(aggregate).await;
        } else {
            warn!("[DeviceConnection] Failed to update outgoing constraints for {discovery_protocol:?}: Protocol not found");
            return Err(ConnectionError::DeviceNotConnectable);
        }
        Ok(())
    }

    async fn add_incoming_endpoint(
        &mut self,
        connection_medium: ConnectionMedium,
        service_connection: Box<dyn ServiceConnection>,
        auth_result: ProtocolAuthenticationResult,
    ) -> AuthenticationChannelResult {
        let protocol = service_connection.discovery_protocol().clone();
        let signaling_channel = service_connection.associated_signaling_channel();
        // SAFETY: first subscription, never fails.
        #[allow(clippy::expect_used)]
        let on_closed_rx =
            service_connection.on_closed().expect("New connection should have on_closed available");
        // Construction of result consumes service_connection, so we must extract info first.
        let authentication_channel_result =
            AuthenticationChannelResult::from((service_connection, auth_result));
        let mut inner = self.inner.lock().await;
        let link_state = *inner.incoming_device_link.state_receiver().borrow();
        if link_state == IncomingDeviceLinkState::Inactive {
            inner
                .incoming_connection_state_sender
                .send_modify(|m| *m = DeviceConnectionState::Active);
            inner
                .incoming_device_link
                .bind_signaling_channel(connection_medium, signaling_channel.clone())
                .await;
        }
        let status_sender = inner.endpoint_status_sender.clone();
        let active_info = Self::spawn_connection_monitoring_tasks(
            self.inner.clone(),
            protocol.clone(),
            signaling_channel,
            on_closed_rx,
            status_sender,
            true,
        );
        let _ = inner.incoming_endpoints.insert(protocol, IncomingEndpointInfo { active_info });
        authentication_channel_result
    }

    fn endpoint_status_receiver(
        &mut self,
    ) -> Result<mpsc::Receiver<(DiscoveryProtocol, ConnectionStatusChange)>, AlreadySubscribed>
    {
        self.endpoint_status_receiver.take().ok_or(AlreadySubscribed {})
    }

    fn outgoing_connection_state(&self) -> watch::Receiver<DeviceConnectionState> {
        self.outgoing_connection_state_receiver.clone()
    }

    fn incoming_connection_state(&self) -> watch::Receiver<DeviceConnectionState> {
        self.incoming_connection_state_receiver.clone()
    }
}

impl<ODL: OutgoingDeviceLink, IDL: IncomingDeviceLink> DeviceConnectionImpl<ODL, IDL> {
    fn monitor_connection_info_change(
        mut receiver: watch::Receiver<Vec<ConnectionInfo>>,
        inner: Arc<AsyncMutex<DeviceConnectionInner<ODL, IDL>>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                if receiver.changed().await.is_err() {
                    break;
                }
                let info = receiver.borrow().clone();
                let mut inner = inner.lock().await;
                inner.outgoing_device_link.update_connection_info(info).await;
            }
        })
    }

    fn monitor_outgoing_link_state_change(
        mut receiver: watch::Receiver<OutgoingDeviceLinkState>,
        inner: Arc<AsyncMutex<DeviceConnectionInner<ODL, IDL>>>,
        endpoint_status_sender: mpsc::Sender<(DiscoveryProtocol, ConnectionStatusChange)>,
        outgoing_connection_state_sender: watch::Sender<DeviceConnectionState>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut previous_medium: Option<ConnectionMedium> = None;
            loop {
                let state = receiver.borrow().clone();
                info!("Outgoing device link state changed: {state:?}");
                match state {
                    OutgoingDeviceLinkState::PhysicalLinkEstablished {
                        ref client_connection_info,
                        ..
                    }
                    | OutgoingDeviceLinkState::Connected { ref client_connection_info, .. } => {
                        let should_bind_signaling = matches!(
                            state,
                            OutgoingDeviceLinkState::PhysicalLinkEstablished { .. }
                        );
                        Self::connect_pending_endpoints(
                            inner.clone(),
                            client_connection_info.clone(),
                            should_bind_signaling,
                        )
                        .await;
                        if let OutgoingDeviceLinkState::Connected {
                            medium,
                            best_effort,
                            client_connection_info,
                        } = state
                        {
                            let mut inner_locked = inner.lock().await;
                            let mut upgrade_failed = false;
                            if best_effort {
                                let mut upgrade_failed_protocols = Vec::new();
                                for (protocol, info) in &inner_locked.outgoing_endpoints {
                                    if !medium.meet_constraints(info.connection_constraints()) {
                                        upgrade_failed_protocols.push(protocol.clone());
                                        upgrade_failed = true;
                                    }
                                }
                                for protocol in upgrade_failed_protocols {
                                    info!("[DeviceConnection] Bandwidth upgrade failed for protocol {protocol:?}. Removing endpoint.");
                                    Self::remove_endpoint_internal(
                                        &mut inner_locked,
                                        &protocol,
                                        false,
                                    )
                                    .await;
                                    let _ = endpoint_status_sender
                                        .send((
                                            protocol,
                                            ConnectionStatusChange::BandwidthUpgradeFailed {
                                                should_close: true,
                                            },
                                        ))
                                        .await;
                                }
                            }

                            if !upgrade_failed {
                                if medium.high_bandwidth()
                                    && previous_medium.is_some()
                                    && previous_medium != Some(medium)
                                {
                                    info!("[DeviceConnection] Bandwidth upgraded to {medium:?} for all outgoing protocols");
                                    let peer_ip_address = match client_connection_info {
                                        ClientConnectionInfo::ServerInfo(ServerInfo::Udp {
                                            server_socket_addr,
                                            ..
                                        })
                                        | ClientConnectionInfo::ServerInfo(ServerInfo::Tcp {
                                            server_socket_addr,
                                            ..
                                        }) => Some(server_socket_addr.ip()),
                                        _ => None,
                                    };
                                    let protocols: Vec<_> =
                                        inner_locked.outgoing_endpoints.keys().cloned().collect();
                                    info!(
                                    "[BWM] Notifying {} endpoints about BandwidthUpgraded to {medium:?}",
                                    protocols.len()
                                );
                                    for protocol in protocols {
                                        info!("[BWM] Sending BandwidthUpgraded for {protocol:?}");
                                        let _ = endpoint_status_sender
                                            .send((
                                                protocol.clone(),
                                                ConnectionStatusChange::BandwidthUpgraded {
                                                    peer_ip_address,
                                                },
                                            ))
                                            .await;
                                    }
                                } else if previous_medium.is_none() {
                                    let protocols: Vec<_> =
                                        inner_locked.outgoing_endpoints.keys().cloned().collect();
                                    for protocol in protocols {
                                        let _ = endpoint_status_sender
                                            .send((protocol, ConnectionStatusChange::Connected))
                                            .await;
                                    }
                                }
                            }
                            previous_medium = Some(medium);
                        }
                    }
                    OutgoingDeviceLinkState::Failed { .. } => {
                        let mut inner = inner.lock().await;
                        let protocols: Vec<_> = inner.outgoing_endpoints.keys().cloned().collect();
                        for protocol in protocols {
                            Self::remove_endpoint_internal(&mut inner, &protocol, false).await;
                            let _ = endpoint_status_sender
                                .send((
                                    protocol,
                                    ConnectionStatusChange::Closed(ChannelCloseSource::Failure {
                                        cause: ConnectionFailureCause::MediumFailure,
                                    }),
                                ))
                                .await;
                        }
                        outgoing_connection_state_sender
                            .send_modify(|m| *m = DeviceConnectionState::Inactive);
                    }
                    OutgoingDeviceLinkState::None => {
                        outgoing_connection_state_sender
                            .send_modify(|m| *m = DeviceConnectionState::Inactive);
                    }
                    OutgoingDeviceLinkState::Connecting => {
                        outgoing_connection_state_sender
                            .send_modify(|m| *m = DeviceConnectionState::Active);
                    }
                }
                if receiver.changed().await.is_err() {
                    break;
                }
            }
        })
    }

    fn monitor_incoming_link_state_change(
        mut receiver: watch::Receiver<IncomingDeviceLinkState>,
        inner: Arc<AsyncMutex<DeviceConnectionInner<ODL, IDL>>>,
        endpoint_status_sender: mpsc::Sender<(DiscoveryProtocol, ConnectionStatusChange)>,
        incoming_connection_state_sender: watch::Sender<DeviceConnectionState>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut previous_medium: Option<ConnectionMedium> = None;
            loop {
                let state = *receiver.borrow();
                match state {
                    IncomingDeviceLinkState::Connected { medium } => {
                        incoming_connection_state_sender
                            .send_modify(|m| *m = DeviceConnectionState::Active);
                        let inner_locked = inner.lock().await;
                        if medium.high_bandwidth()
                            && previous_medium.is_some()
                            && previous_medium != Some(medium)
                        {
                            let protocols: Vec<_> =
                                inner_locked.incoming_endpoints.keys().cloned().collect();
                            info!(
                                "[BWM] Notifying {} incoming endpoints about BandwidthUpgraded to {medium:?}",
                                protocols.len()
                            );
                            for protocol in protocols {
                                info!("[BWM] Sending BandwidthUpgraded for {protocol:?}");
                                let _ = endpoint_status_sender
                                    .send((
                                        protocol.clone(),
                                        ConnectionStatusChange::BandwidthUpgraded {
                                            peer_ip_address: None,
                                        },
                                    ))
                                    .await;
                            }
                        } else if previous_medium.is_none() {
                            let protocols: Vec<_> =
                                inner_locked.incoming_endpoints.keys().cloned().collect();
                            for protocol in protocols {
                                let _ = endpoint_status_sender
                                    .send((protocol, ConnectionStatusChange::Connected))
                                    .await;
                            }
                        }
                        previous_medium = Some(medium);
                    }
                    IncomingDeviceLinkState::Inactive => {
                        incoming_connection_state_sender
                            .send_modify(|m| *m = DeviceConnectionState::Inactive);
                        previous_medium = None;
                    }
                }

                if receiver.changed().await.is_err() {
                    break;
                }
            }
        })
    }

    async fn connect_pending_endpoints(
        inner: Arc<AsyncMutex<DeviceConnectionInner<ODL, IDL>>>,
        client_connection_info: ClientConnectionInfo,
        mut should_bind_signaling: bool,
    ) {
        let mut inner_locked = inner.lock().await;
        let protocols: Vec<_> = inner_locked
            .outgoing_endpoints
            .iter()
            .filter_map(|(p, info)| {
                if let OutgoingEndpointInfo::Pending(_) = info {
                    Some(p.clone())
                } else {
                    None
                }
            })
            .collect();
        for protocol in protocols {
            if let Some(OutgoingEndpointInfo::Pending(pending_info)) =
                inner_locked.outgoing_endpoints.remove(&protocol)
            {
                info!("[DeviceConnection] Connecting pending endpoint for protocol: {protocol:?}");
                pending_info.cancellation_task.abort();
                let connection_result_sender = pending_info.connection_result_sender;
                let connection_constraints = pending_info.connection_constraints;
                let (service_connection, auth_result) = match inner_locked
                    .protocol_impl
                    .connect(
                        protocol.clone(),
                        client_connection_info.to_client_connection_method(),
                        pending_info.handshake_data,
                        pending_info.identity_handle,
                    )
                    .await
                {
                    Ok(res) => res,
                    Err(e) => {
                        let _ = connection_result_sender.send(Err(
                            ConnectionError::ControlMessageError { description: e.to_string() },
                        ));
                        continue;
                    }
                };
                let signaling_channel = service_connection.associated_signaling_channel();
                if should_bind_signaling {
                    inner_locked
                        .outgoing_device_link
                        .bind_signaling_channel(signaling_channel.clone())
                        .await;
                    should_bind_signaling = false;
                }
                // SAFETY: first subscription, never fails.
                #[allow(clippy::expect_used)]
                let on_closed_rx = service_connection
                    .on_closed()
                    .expect("New connection should have on_closed available");
                let active_info = Self::spawn_connection_monitoring_tasks(
                    inner.clone(),
                    protocol.clone(),
                    signaling_channel,
                    on_closed_rx,
                    inner_locked.endpoint_status_sender.clone(),
                    false,
                );
                let auth_channel_result =
                    AuthenticationChannelResult::from((service_connection, auth_result));
                let _ = inner_locked.outgoing_endpoints.insert(
                    protocol,
                    OutgoingEndpointInfo::Connected(ConnectedEndpointInfo {
                        connection_constraints,
                        active_info,
                    }),
                );
                let _ = connection_result_sender.send(Ok(auth_channel_result));
            }
        }
    }
    fn add_pending_endpoint(
        &self,
        inner: &mut DeviceConnectionInner<ODL, IDL>,
        request: EndpointRequest,
    ) -> InitialChannelResult {
        let (channel, connection_result_sender) = ConnectingOrQueuedEndpointChannelImpl::create();
        let cancellation_token = channel.cancellation_token();
        let protocol = request.discovery_protocol.clone();
        let inner_clone = self.inner.clone();
        let cancellation_task = tokio::spawn(async move {
            cancellation_token.cancelled().await;
            info!("A pending connection was cancelled: {protocol:?}");
            let mut inner = inner_clone.lock().await;
            let _ = inner
                .endpoint_status_sender
                .send((protocol.clone(), ConnectionStatusChange::Closed(ChannelCloseSource::Local)))
                .await;
            if let Some(OutgoingEndpointInfo::Pending(_)) = inner.outgoing_endpoints.get(&protocol)
            {
                Self::remove_endpoint_internal(&mut inner, &protocol, false).await;
            }
        });
        let pending_info = PendingEndpointInfo {
            connection_constraints: request.connection_constraints,
            handshake_data: request.handshake_data,
            identity_handle: request.identity_handle,
            cancellation_task,
            connection_result_sender,
        };
        let _ = inner
            .outgoing_endpoints
            .insert(request.discovery_protocol, OutgoingEndpointInfo::Pending(pending_info));
        InitialChannelResult::ConnectingOrQueued(Box::new(channel))
    }
    async fn connect_established_link(
        &self,
        inner: &mut DeviceConnectionInner<ODL, IDL>,
        request: EndpointRequest,
        client_connection_info: ClientConnectionInfo,
        should_bind_signaling: bool,
    ) -> Result<InitialChannelResult, ConnectionError> {
        let (service_connection, auth_result) = inner
            .protocol_impl
            .connect(
                request.discovery_protocol.clone(),
                client_connection_info.to_client_connection_method(),
                request.handshake_data,
                request.identity_handle,
            )
            .await
            .map_err(|e| ConnectionError::ControlMessageError { description: e.to_string() })?;
        let signaling_channel = service_connection.associated_signaling_channel();
        if should_bind_signaling {
            inner.outgoing_device_link.bind_signaling_channel(signaling_channel.clone()).await;
        }
        // SAFETY: first subscription, never fails.
        #[allow(clippy::expect_used)]
        let on_closed_rx =
            service_connection.on_closed().expect("New connection should have on_closed available");
        let active_info = Self::spawn_connection_monitoring_tasks(
            self.inner.clone(),
            request.discovery_protocol.clone(),
            signaling_channel,
            on_closed_rx,
            inner.endpoint_status_sender.clone(),
            false,
        );
        let _ = inner.outgoing_endpoints.insert(
            request.discovery_protocol,
            OutgoingEndpointInfo::Connected(ConnectedEndpointInfo {
                connection_constraints: request.connection_constraints,
                active_info,
            }),
        );
        let authentication_channel_result =
            AuthenticationChannelResult::from((service_connection, auth_result));
        Ok(InitialChannelResult::AuthenticationResult(authentication_channel_result))
    }
    fn spawn_connection_monitoring_tasks(
        inner: Arc<AsyncMutex<DeviceConnectionInner<ODL, IDL>>>,
        protocol: DiscoveryProtocol,
        signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
        on_closed_rx: oneshot::Receiver<ChannelCloseSource>,
        endpoint_status_sender: mpsc::Sender<(DiscoveryProtocol, ConnectionStatusChange)>,
        is_incoming: bool,
    ) -> ActiveEndpointInfo {
        let protocol_clone = protocol.clone();
        let endpoint_status_sender_clone = endpoint_status_sender.clone();
        let inner_clone = inner.clone();
        let on_closed_task = tokio::spawn(async move {
            if let Ok(source) = on_closed_rx.await {
                let mut inner = inner_clone.lock().await;
                Self::remove_endpoint_internal(&mut inner, &protocol_clone, is_incoming).await;
                let _ = endpoint_status_sender_clone
                    .send((protocol_clone, ConnectionStatusChange::Closed(source)))
                    .await;
            }
        });
        let protocol_clone = protocol.clone();
        let endpoint_status_sender_clone = endpoint_status_sender.clone();
        let inner_clone = inner.clone();
        let medium_failure_task = tokio::spawn(async move {
            let mut status_rx = signaling_channel.lock().await.status();
            loop {
                if status_rx.changed().await.is_err() {
                    break;
                }
                if *status_rx.borrow() == DeviceLinkStatus::MediumFailed {
                    if is_incoming {
                        // Passive wait for 20 seconds
                        sleep(Duration::from_secs(INCOMING_MEDIUM_FAILURE_WAIT_SECONDS)).await;
                        // If still failed, notify closure
                        if *status_rx.borrow() == DeviceLinkStatus::MediumFailed {
                            let mut inner = inner_clone.lock().await;
                            Self::remove_endpoint_internal(&mut inner, &protocol_clone, true).await;
                            let _ = endpoint_status_sender_clone
                                .send((
                                    protocol_clone,
                                    ConnectionStatusChange::Closed(ChannelCloseSource::Failure {
                                        cause: ConnectionFailureCause::MediumFailure,
                                    }),
                                ))
                                .await;
                            break;
                        }
                    } else {
                        // outgoing: notify link
                        let mut inner = inner_clone.lock().await;
                        inner.outgoing_device_link.notify_medium_failed().await;
                        break;
                    }
                }
            }
        });
        ActiveEndpointInfo { on_closed_task, medium_failure_task }
    }

    async fn remove_endpoint_internal(
        inner: &mut DeviceConnectionInner<ODL, IDL>,
        protocol: &DiscoveryProtocol,
        is_incoming: bool,
    ) {
        if is_incoming {
            let _ = inner.incoming_endpoints.remove(protocol);
            if inner.incoming_endpoints.is_empty() {
                inner.incoming_device_link.disconnect().await;
            }
        } else if let Some(endpoint_info) = inner.outgoing_endpoints.remove(protocol) {
            if let OutgoingEndpointInfo::Pending(pending_info) = endpoint_info {
                pending_info.cancellation_task.abort();
                let _ = pending_info
                    .connection_result_sender
                    .send(Err(ConnectionError::ConnectionAborted));
            }
            if inner.outgoing_endpoints.is_empty() {
                inner.outgoing_device_link.disconnect().await;
            } else {
                let constraints: Vec<_> =
                    inner.outgoing_endpoints.values().map(|e| e.connection_constraints()).collect();
                let aggregate = Self::calculate_aggregate_constraints(constraints);
                let _ = inner.outgoing_device_link.update_constraints(aggregate).await;
            }
        }
    }

    fn calculate_aggregate_constraints(
        connection_constraints: Vec<ConnectionConstraints>,
    ) -> ConnectionConstraints {
        if connection_constraints.iter().all(|c| *c == ConnectionConstraints::LowBandwidth) {
            return ConnectionConstraints::LowBandwidth;
        };
        let mobility = connection_constraints
            .iter()
            .any(|c| matches!(c, ConnectionConstraints::HighBandwidth { mobility: true, .. }));
        let ip_network = connection_constraints
            .iter()
            .any(|c| matches!(c, ConnectionConstraints::HighBandwidth { ip_network: true, .. }));
        let topology = connection_constraints
            .iter()
            .map(|c| match c {
                ConnectionConstraints::LowBandwidth => ConnectionTopologyConstraints::None,
                ConnectionConstraints::HighBandwidth { topology, .. } => *topology,
            })
            .max()
            .unwrap_or(ConnectionTopologyConstraints::None);
        ConnectionConstraints::HighBandwidth { mobility, ip_network, topology }
    }
}

/// Information about an endpoint connection.
#[allow(unused)]
enum OutgoingEndpointInfo {
    Pending(PendingEndpointInfo),
    Connected(ConnectedEndpointInfo),
}

impl OutgoingEndpointInfo {
    #[allow(unused)]
    fn connection_constraints(&self) -> ConnectionConstraints {
        match self {
            OutgoingEndpointInfo::Pending(pending) => pending.connection_constraints,
            OutgoingEndpointInfo::Connected(connected) => connected.connection_constraints,
        }
    }
}

struct PendingEndpointInfo {
    connection_constraints: ConnectionConstraints,
    handshake_data: Option<Vec<u8>>,
    identity_handle: Option<IdentityHandle>,
    cancellation_task: JoinHandle<()>,
    connection_result_sender: oneshot::Sender<Result<AuthenticationChannelResult, ConnectionError>>,
}

#[allow(unused)]
struct ConnectedEndpointInfo {
    connection_constraints: ConnectionConstraints,
    active_info: ActiveEndpointInfo,
}

#[allow(unused)]
struct IncomingEndpointInfo {
    active_info: ActiveEndpointInfo,
}

struct ActiveEndpointInfo {
    /// The task that monitors the `service_connection` for closure.
    on_closed_task: JoinHandle<()>,
    /// The task that monitors the signaling channel for medium failure.
    medium_failure_task: JoinHandle<()>,
}

impl Drop for ActiveEndpointInfo {
    fn drop(&mut self) {
        self.on_closed_task.abort();
        self.medium_failure_task.abort();
    }
}
