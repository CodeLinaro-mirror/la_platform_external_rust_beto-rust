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

use crate::medium::adhoc_network::{AdhocNetworkManager, NetworkRequest};
use crate::medium::{ConnectionInfo, MediumManager};
use crate::session::data_link::state::context::StateContext;
use crate::session::data_link::state::{
    ClientSideDataLinkState, DataLinkStateFactory, DefaultStateFactory, SocketState, StateOperation,
};
use crate::session::data_link::{
    AdhocWifiCredentials, AdhocWifiInviteResult, AdhocWifiNegotiationResult, ClientSideLinkResult,
    ConnectionConstraints, ConnectionId, ConnectionPath, DeviceDataLink, LowPowerMigrationResult,
    MediumMigrationInitiator, MediumMigrationResponder, MigrationResponderEvent, RequestId,
    SessionActivityState, WifiInfraSta,
};
use crate::session::transport::TransportReadiness;
use async_trait::async_trait;
use identity_manager::types::BroadcastSessionId;
use rand::random;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::IOContext;

/// Concrete implementation of the `DeviceDataLink` trait.
///
/// `DataLinkImpl` coordinates a synchronous, pure state machine (`ClientSideDataLinkState`)
/// with an asynchronous supervisor loop that executes side-effectful physical I/O.
pub(super) struct DataLinkImpl<F: DataLinkStateFactory = DefaultStateFactory> {
    inner: Arc<DataLinkInner>,
    /// Receiver for socket update notifications sent to the session/transport layer.
    client_side_link_receiver: Option<mpsc::Receiver<ClientSideLinkResult>>,
    /// Handle to the background supervisor task that sequentially executes side-effectful `StateOperation`s.
    operation_executing_task: JoinHandle<()>,
    /// Handle to the background task that monitors connection info list updates.
    connection_info_monitoring_task: JoinHandle<()>,
    /// Handle to the active migration initiator monitoring task.
    initiator_task: JoinHandle<()>,
    /// Handle to the active migration responder monitoring task.
    responder_task: Option<JoinHandle<()>>,
    _marker: std::marker::PhantomData<F>,
}

struct DataLinkInner {
    /// The active client-side pure state machine instance.
    client_state: Mutex<Box<dyn ClientSideDataLinkState>>,
    /// Shared context containing references to hardware medium managers and active networks.
    state_context: Arc<StateContext>,
    /// Sender to notify the session layer of successful/failed physical socket updates.
    client_side_link_sender: mpsc::Sender<ClientSideLinkResult>,
    /// Internal queue sender to dispatch side-effectful `StateOperation`s to the background task.
    operation_sender: mpsc::Sender<StateOperation>,
    /// Sender to notify upper layers of peer-requested temporary session ID for broadcasts.
    #[allow(unused)]
    temp_session_id_sender: mpsc::Sender<BroadcastSessionId>,
    /// The request ID of the last connection constraint update seen by the link.
    last_seen_request_id: Mutex<Option<RequestId>>,
    /// Map of active client-side links.
    active_client_side_links: Mutex<HashMap<ConnectionId, ConnectionPath>>,
    /// Active migration responder cancellation token mapped to its nonce.
    active_migration_cancel_token_map: Mutex<HashMap<i64, (CancellationToken, JoinHandle<()>)>>,
}

impl<F: DataLinkStateFactory> Drop for DataLinkImpl<F> {
    fn drop(&mut self) {
        // Clean up background supervisor tasks if the data link is dropped.
        self.operation_executing_task.abort();
        self.connection_info_monitoring_task.abort();
        self.initiator_task.abort();
        if let Some(handle) = self.responder_task.take() {
            handle.abort();
        }
        // Safety: poisoned lock is a bug.
        #[allow(clippy::expect_used)]
        for (_, (_, handle)) in
            self.inner.active_migration_cancel_token_map.lock().expect("Lock poisoned").drain()
        {
            handle.abort();
        }
    }
}

impl<F: DataLinkStateFactory> DataLinkImpl<F> {
    pub(super) fn new(
        medium_manager: Arc<dyn MediumManager>,
        adhoc_network_manager: Arc<dyn AdhocNetworkManager>,
        connection_info_list_watcher: watch::Receiver<Vec<ConnectionInfo>>,
        migration_initiator: Box<dyn MediumMigrationInitiator>,
        migration_responder: Box<dyn MediumMigrationResponder>,
        temp_session_id_sender: mpsc::Sender<BroadcastSessionId>,
        io_context: IOContext,
    ) -> Self {
        let (tx, rx) = mpsc::channel(64);
        let (op_tx, mut op_rx) = mpsc::channel(64);

        let state_context =
            Arc::new(StateContext::new(medium_manager, adhoc_network_manager, io_context));

        let initial_state = F::create_initial_state(state_context.clone());

        let inner = Arc::new(DataLinkInner {
            client_state: Mutex::new(initial_state),
            state_context: state_context.clone(),
            client_side_link_sender: tx,
            operation_sender: op_tx,
            temp_session_id_sender,
            last_seen_request_id: Mutex::new(None),
            active_client_side_links: Mutex::new(HashMap::new()),
            active_migration_cancel_token_map: Default::default(),
        });

        let inner_clone = inner.clone();

        // Spawn the background supervisor task to sequentially execute physical network operations (I/O).
        let operation_executing_task = tokio::spawn(async move {
            while let Some(op) = op_rx.recv().await {
                Self::execute_operation_on_inner(&inner_clone, op).await;
            }
        });

        let connection_info_monitoring_task =
            Self::observe_connection_info_change(inner.clone(), connection_info_list_watcher);

        let initiator_task = Self::start_initiator_task(inner.clone(), migration_initiator);
        let responder_task = Self::start_responder_task(inner.clone(), migration_responder);

        Self {
            inner,
            client_side_link_receiver: Some(rx),
            operation_executing_task,
            connection_info_monitoring_task,
            initiator_task,
            responder_task,
            _marker: std::marker::PhantomData,
        }
    }

    fn observe_connection_info_change(
        inner: Arc<DataLinkInner>,
        mut connection_info_list_watcher: watch::Receiver<Vec<ConnectionInfo>>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let list = connection_info_list_watcher.borrow_and_update().clone();
                Self::run_state_transition_on_inner(&inner, None, move |state| {
                    state.connection_info_list_update(list)
                })
                .await;

                if connection_info_list_watcher.changed().await.is_err() {
                    break;
                }
            }
        })
    }

    /// Asynchronously evaluates state transitions triggered by background activities
    /// (e.g., socket creation or socket activity updates).
    async fn run_state_transition_on_inner<Transition>(
        inner: &Arc<DataLinkInner>,
        request_id: Option<RequestId>,
        transition: Transition,
    ) where
        Transition: FnOnce(Box<dyn ClientSideDataLinkState>) -> Box<dyn ClientSideDataLinkState>
            + Send
            + 'static,
    {
        let (result_to_send, pending_op) = {
            // Safety: poisoned lock is a bug.
            #[allow(clippy::expect_used)]
            let mut lock = inner.client_state.lock().expect("Failed to lock client_state");
            if let Some(req_id) = request_id {
                #[allow(clippy::expect_used)]
                let mut last_id =
                    inner.last_seen_request_id.lock().expect("Failed to lock last_seen_request_id");
                *last_id = Some(req_id);
            }
            let old_state = std::mem::replace(
                &mut *lock,
                F::create_placeholder_state(inner.state_context.clone()),
            );
            let mut new_state = transition(old_state);
            let active_socket = new_state.active_socket_state();
            let pending_op = new_state.take_pending_operation();
            *lock = new_state;

            let result_to_send = Self::check_steady_state_inner(inner, active_socket);
            (result_to_send, pending_op)
        };

        if let Some(result) = result_to_send {
            let _ = inner.client_side_link_sender.send(result).await;
        }
        Self::check_operations(inner, pending_op).await;
    }

    /// Checks if the transition yielded a finalized (steady) connection socket or a connection error.
    /// If so, returns the result to be dispatched to the upper layer.
    fn check_steady_state_inner(
        inner: &Arc<DataLinkInner>,
        active_socket: SocketState,
    ) -> Option<ClientSideLinkResult> {
        if let SocketState::Steady { socket, open_sockets, error } = active_socket {
            let inner_clone = inner.clone();
            let client_side_link = socket.map(|(connection_id, client_socket)| {
                // Safety: poisoned lock is a bug.
                #[allow(clippy::expect_used)]
                let mut links = inner_clone
                    .active_client_side_links
                    .lock()
                    .expect("Failed to lock active_client_side_links");

                links
                    .entry(connection_id)
                    .or_insert_with(|| {
                        let (new_link, activity_rx) =
                            ConnectionPath::new(connection_id, client_socket);
                        drop(Self::monitor_socket_activity_on_inner(
                            &inner_clone,
                            connection_id,
                            activity_rx,
                        ));
                        new_link
                    })
                    .clone()
            });

            // Remove any closed sockets from active_client_side_links map
            {
                // Safety: poisoned lock is a bug.
                #[allow(clippy::expect_used)]
                let mut links = inner_clone
                    .active_client_side_links
                    .lock()
                    .expect("Failed to lock active_client_side_links");
                links.retain(|connection_id, _| open_sockets.contains(connection_id));
            }

            // Safety: poisoned lock is a bug.
            #[allow(clippy::expect_used)]
            let last_seen_request_id =
                *inner.last_seen_request_id.lock().expect("Failed to lock last_seen_request_id");

            if let Some(request_id) = last_seen_request_id {
                return Some(ClientSideLinkResult { request_id, client_side_link, error });
            }
        }
        None
    }

    /// Enqueues a newly generated side-effect operation to the background supervisor loop.
    async fn check_operations(inner: &Arc<DataLinkInner>, pending_op: Option<StateOperation>) {
        if let Some(op) = pending_op {
            let _ = inner.operation_sender.send(op).await;
        }
    }

    /// Executes physically side-effectful tasks on physical interfaces or networks.
    /// Feedbacks the results (`Ok` or `Err`) back into the state machine asynchronously upon completion.
    async fn execute_operation_on_inner(inner: &Arc<DataLinkInner>, op: StateOperation) {
        let connection_id = op.connection_id().unwrap_or(0);
        let cancel_token = op.cancellation_token();
        let result = match op {
            StateOperation::ConnectDirectly { connection_info, .. } => {
                inner.state_context.connect_directly(connection_info, cancel_token.clone()).await
            }
            StateOperation::NegotiateAdhocWifi {
                initiator, nonce, prefers_group_owner, ..
            } => {
                inner
                    .state_context
                    .negotiate_adhoc_wifi(
                        initiator.as_ref(),
                        nonce,
                        prefers_group_owner,
                        cancel_token.clone(),
                    )
                    .await
            }

            StateOperation::NotifyBroadcast { initiator, .. } => {
                let _ = inner.state_context.notify_broadcast(initiator.as_ref()).await;
                // TODO: associate the returned session ID with the device's dedupe ID and pass it to discovery engine.
                return;
            }
        };

        if !cancel_token.is_cancelled() {
            match result {
                Ok(socket) => {
                    Self::run_state_transition_on_inner(inner, None, move |state| {
                        state.on_socket_created(connection_id, socket)
                    })
                    .await;
                }
                Err(e) => {
                    Self::run_state_transition_on_inner(inner, None, move |state| {
                        state.on_socket_creation_failed(connection_id, e)
                    })
                    .await;
                }
            }
        }
    }

    /// Monitors activity updates from active client socket sessions (Active, Inactive, or Broken).
    /// Feeds any changes back to progress the state machine transitions.
    fn monitor_socket_activity_on_inner(
        inner: &Arc<DataLinkInner>,
        connection_id: ConnectionId,
        mut activity_rx: watch::Receiver<SessionActivityState>,
    ) -> JoinHandle<()> {
        let inner_clone = inner.clone();
        tokio::spawn(async move {
            while activity_rx.changed().await.is_ok() {
                let state = *activity_rx.borrow_and_update();
                Self::run_state_transition_on_inner(&inner_clone, None, move |s| {
                    s.notify_client_side_socket_state_change(connection_id, state)
                })
                .await;
            }
        })
    }

    fn start_initiator_task(
        inner: Arc<DataLinkInner>,
        migration_initiator: Box<dyn MediumMigrationInitiator>,
    ) -> JoinHandle<()> {
        let mut status_rx = migration_initiator.status();
        let inner_clone = inner.clone();
        let initiator_arc: Arc<dyn MediumMigrationInitiator> = Arc::from(migration_initiator);
        tokio::spawn(async move {
            loop {
                let status = *status_rx.borrow_and_update();
                if status == TransportReadiness::Ready {
                    let initiator_clone = initiator_arc.clone();
                    Self::run_state_transition_on_inner(&inner_clone, None, move |state| {
                        state.set_migration_initiator(initiator_clone)
                    })
                    .await;
                }

                if status_rx.changed().await.is_err() {
                    break;
                }
            }
        })
    }

    #[allow(unused)]
    fn start_responder_task(
        inner: Arc<DataLinkInner>,
        mut responder: Box<dyn MediumMigrationResponder>,
    ) -> Option<JoinHandle<()>> {
        let mut rx = responder.migration_event_receiver().ok()?;
        let responder: Arc<dyn MediumMigrationResponder> = Arc::from(responder);
        let inner_clone = inner.clone();
        let handle = tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                match event {
                    MigrationResponderEvent::AdhocWifiRequested {
                        adhoc_wifi_capabilities,
                        nonce,
                        prefers_group_owner,
                    } => {
                        let cancel_token = CancellationToken::new();
                        let cancel_token_clone = cancel_token.clone();
                        let responder_clone = responder.clone();
                        let inner_clone_task = inner_clone.clone();
                        // Make sure WiFI negotiation will not run until the task is properly stored in the map.
                        let _lock = inner_clone.state_context.adhoc_wifi_lock.lock().await;
                        let task = tokio::spawn(async move {
                            Self::handle_adhoc_wifi_requested(
                                &inner_clone_task,
                                &responder_clone,
                                adhoc_wifi_capabilities,
                                nonce,
                                prefers_group_owner,
                                cancel_token_clone.child_token(),
                            )
                            .await;
                            // Safety: poisoned lock is a bug.
                            #[allow(clippy::expect_used)]
                            let mut lock = inner_clone_task
                                .active_migration_cancel_token_map
                                .lock()
                                .expect("Lock poisoned");
                            let _ = lock.remove(&nonce);
                        });

                        // Safety: poisoned lock is a bug.
                        #[allow(clippy::expect_used)]
                        let mut lock = inner_clone
                            .active_migration_cancel_token_map
                            .lock()
                            .expect("Lock poisoned");
                        let _ = lock.insert(nonce, (cancel_token, task));
                    }
                    MigrationResponderEvent::AdhocWifiInvited { credentials, nonce } => {
                        let cancel_token = CancellationToken::new();
                        let cancel_token_clone = cancel_token.clone();
                        let responder_clone = responder.clone();
                        let inner_clone_task = inner_clone.clone();
                        // Make sure WiFI negotiation will not run until the task is properly stored in the map.
                        let _lock = inner_clone.state_context.adhoc_wifi_lock.lock().await;
                        let task = tokio::spawn(async move {
                            Self::handle_adhoc_wifi_invited(
                                &inner_clone_task,
                                &responder_clone,
                                credentials,
                                nonce,
                                cancel_token_clone.child_token(),
                            )
                            .await;
                            // Safety: poisoned lock is a bug.
                            #[allow(clippy::expect_used)]
                            let mut lock = inner_clone_task
                                .active_migration_cancel_token_map
                                .lock()
                                .expect("Lock poisoned");
                            let _ = lock.remove(&nonce);
                        });

                        // Safety: poisoned lock is a bug.
                        #[allow(clippy::expect_used)]
                        let mut lock = inner_clone
                            .active_migration_cancel_token_map
                            .lock()
                            .expect("Lock poisoned");
                        let _ = lock.insert(nonce, (cancel_token, task));
                    }
                    MigrationResponderEvent::LowPowerMediumsRequested { wifi_infra_sta } => {
                        let responder_clone = responder.clone();
                        let inner_clone_task = inner_clone.clone();
                        drop(tokio::spawn(async move {
                            Self::handle_low_power_mediums_requested(
                                &inner_clone_task,
                                &responder_clone,
                                wifi_infra_sta,
                            )
                            .await;
                        }));
                    }
                    MigrationResponderEvent::Abort { nonce } => {
                        // Safety: poisoned lock is a bug.
                        #[allow(clippy::expect_used)]
                        let mut lock = inner_clone
                            .active_migration_cancel_token_map
                            .lock()
                            .expect("Lock poisoned");
                        if let Some((cancel_token, task)) = lock.remove(&nonce) {
                            cancel_token.cancel();
                            task.abort();
                        }
                    }
                }
            }
        });
        Some(handle)
    }

    async fn handle_adhoc_wifi_requested(
        inner: &Arc<DataLinkInner>,
        responder: &Arc<dyn MediumMigrationResponder>,
        adhoc_wifi_capabilities: crate::session::data_link::AdhocWifiCapabilities,
        peer_nonce: i64,
        prefers_group_owner: bool,
        cancel_token: CancellationToken,
    ) {
        log::info!(
            "handle_adhoc_wifi_requested: starting adhoc wifi negotiation with peer_nonce={peer_nonce}, prefers_group_owner={prefers_group_owner}"
        );
        if Self::should_reject_wifi_setup(inner, peer_nonce) {
            log::warn!("handle_adhoc_wifi_requested: rejecting wifi setup due to nonces check");
            let _ = responder.respond_to_adhoc_wifi(AdhocWifiNegotiationResult::Reject).await;
            return;
        }

        let context = &inner.state_context;
        let _lock = context.adhoc_wifi_lock.lock().await;
        let existing_handle = context.adhoc_network_manager.request_existing_wfd_network().await;

        if let Some(handle) = existing_handle {
            log::info!("handle_adhoc_wifi_requested: found existing adhoc network handle");
            match handle.request() {
                Some(NetworkRequest::WifiDirectHost { ssid, password, frequency }) => {
                    log::info!(
                        "handle_adhoc_wifi_requested: hosting existing wifi direct ssid={ssid}, frequency={frequency:?}, responding Accept"
                    );
                    let (server_tx, server_rx) = oneshot::channel();
                    let handle_clone = handle.clone();
                    #[allow(clippy::let_underscore_future)]
                    let _ = tokio::spawn(async move {
                        if let Ok(addr) = handle_clone.host_server().await {
                            let _ = server_tx.send(addr);
                        }
                    });

                    let _ = responder
                        .respond_to_adhoc_wifi(AdhocWifiNegotiationResult::Accept {
                            credentials: AdhocWifiCredentials::WifiDirect {
                                ssid: ssid.clone(),
                                password: password.clone(),
                                frequency: frequency.unwrap_or(0),
                            },
                            initiator_as_host: false,
                            server_info_receiver: server_rx,
                        })
                        .await;
                }
                _ => {
                    log::warn!("handle_adhoc_wifi_requested: existing adhoc network request is not Host, rejecting");
                    let _ =
                        responder.respond_to_adhoc_wifi(AdhocWifiNegotiationResult::Reject).await;
                }
            }
        } else {
            let (usable_frequencies, remote_ap_frequency) = adhoc_wifi_capabilities
                .wifi_direct_capabilities
                .map(|c| (c.usable_frequencies, c.connected_ap_frequency))
                .unwrap_or_else(|| (vec![2412, 2437, 2462], None));

            log::info!(
                "handle_adhoc_wifi_requested: no existing network, selecting optimal frequency among {usable_frequencies:?}"
            );
            let frequency = context
                .medium_manager
                .select_optimal_wifi_frequency(
                    crate::medium::NetworkType::WifiDirect,
                    &usable_frequencies,
                    remote_ap_frequency,
                )
                .await
                .unwrap_or(2412);

            let (ssid, password) = Self::generate_wifi_direct_credentials();
            log::info!(
                "handle_adhoc_wifi_requested: generated credentials for new wifi direct network: ssid={ssid}, frequency={frequency}"
            );

            let (server_tx, server_rx) = oneshot::channel();
            let ssid_clone = ssid.clone();
            let password_clone = password.clone();
            let initiator_as_host = prefers_group_owner;
            log::info!(
                "handle_adhoc_wifi_requested: responding Accept with initiator_as_host={initiator_as_host}"
            );
            if responder
                .respond_to_adhoc_wifi(AdhocWifiNegotiationResult::Accept {
                    credentials: AdhocWifiCredentials::WifiDirect {
                        ssid: ssid_clone,
                        password: password_clone,
                        frequency,
                    },
                    initiator_as_host,
                    server_info_receiver: server_rx,
                })
                .await
                .is_err()
            {
                log::error!("handle_adhoc_wifi_requested: failed to send accept response to peer");
                return;
            }
            let config = if initiator_as_host {
                log::info!(
                    "handle_adhoc_wifi_requested: requesting NetworkRequest::WifiDirectClient to join peer"
                );
                NetworkRequest::WifiDirectClient { ssid, password, frequency }
            } else {
                log::info!(
                    "handle_adhoc_wifi_requested: requesting NetworkRequest::WifiDirectHost to host network"
                );
                NetworkRequest::WifiDirectHost { ssid, password, frequency: Some(frequency) }
            };

            Self::request_and_start_adhoc_network(context, config, cancel_token.clone(), server_tx)
                .await;
        }
    }

    async fn handle_adhoc_wifi_invited(
        inner: &Arc<DataLinkInner>,
        responder: &Arc<dyn MediumMigrationResponder>,
        credentials: AdhocWifiCredentials,
        peer_nonce: i64,
        cancel_token: CancellationToken,
    ) {
        log::info!(
            "handle_adhoc_wifi_invited: received adhoc wifi invite with peer_nonce={peer_nonce}"
        );
        if Self::should_reject_wifi_setup(inner, peer_nonce) {
            log::warn!("handle_adhoc_wifi_invited: rejecting wifi invite due to nonces check");
            let _ = responder.respond_to_adhoc_wifi_invite(AdhocWifiInviteResult::Reject).await;
            return;
        }
        let context = &inner.state_context;
        let _lock = context.adhoc_wifi_lock.lock().await;
        match credentials {
            AdhocWifiCredentials::WifiDirect { ssid, password, frequency } => {
                log::info!(
                    "handle_adhoc_wifi_invited: wifi direct credentials received: ssid={ssid}, frequency={frequency}"
                );
                let existing_handle =
                    context.adhoc_network_manager.request_existing_wfd_network().await;

                if existing_handle.is_some() {
                    log::warn!("handle_adhoc_wifi_invited: rejecting invite because an adhoc network is already active");
                    let _ =
                        responder.respond_to_adhoc_wifi_invite(AdhocWifiInviteResult::Reject).await;
                } else {
                    let usable_frequencies = context
                        .medium_manager
                        .get_available_wifi_frequencies(
                            crate::medium::NetworkType::WifiDirect,
                            Some(crate::medium::NetworkRole::Client),
                        )
                        .await
                        .unwrap_or_default();

                    let is_ok =
                        usable_frequencies.is_empty() || usable_frequencies.contains(&frequency);

                    log::info!(
                        "handle_adhoc_wifi_invited: checking usable frequencies {usable_frequencies:?} for invited frequency {frequency}: satisfies is_ok={is_ok}"
                    );

                    if is_ok {
                        let (server_tx, server_rx) = oneshot::channel();
                        let responder_clone = responder.clone();
                        log::info!("handle_adhoc_wifi_invited: responding Join to peer invitation");
                        if responder_clone
                            .respond_to_adhoc_wifi_invite(AdhocWifiInviteResult::Join {
                                server_info_receiver: server_rx,
                            })
                            .await
                            .is_err()
                        {
                            log::error!(
                                "handle_adhoc_wifi_invited: failed to send join response to peer"
                            );
                            return;
                        }

                        let config = NetworkRequest::WifiDirectClient { ssid, password, frequency };

                        log::info!("handle_adhoc_wifi_invited: requesting NetworkRequest::WifiDirectClient to join network");
                        Self::request_and_start_adhoc_network(
                            context,
                            config,
                            cancel_token.clone(),
                            server_tx,
                        )
                        .await;
                    } else {
                        log::warn!("handle_adhoc_wifi_invited: frequency {frequency} is not usable, rejecting invite");
                        let _ = responder
                            .respond_to_adhoc_wifi_invite(AdhocWifiInviteResult::Reject)
                            .await;
                    }
                }
            }
            AdhocWifiCredentials::WifiAware { .. } => {
                let _ = responder.respond_to_adhoc_wifi_invite(AdhocWifiInviteResult::Reject).await;
            }
        }
    }

    async fn handle_low_power_mediums_requested(
        inner: &Arc<DataLinkInner>,
        responder: &Arc<dyn MediumMigrationResponder>,
        _wifi_infra_sta: Option<WifiInfraSta>,
    ) {
        let needs_adhoc_wifi = {
            // Safety: poisoned lock is a bug.
            #[allow(clippy::expect_used)]
            let state_lock = inner.client_state.lock().expect("Failed to lock client_state");
            state_lock.needs_adhoc_wifi()
        };
        if needs_adhoc_wifi {
            let _ = responder.respond_to_low_power_mediums(LowPowerMigrationResult::Reject).await;
        } else {
            let temp_session_id = BroadcastSessionId::new(random());
            let _ = inner.temp_session_id_sender.send(temp_session_id).await;
            let _ = responder
                .respond_to_low_power_mediums(LowPowerMigrationResult::TempSessionId(
                    temp_session_id,
                ))
                .await;
        }
    }

    async fn request_and_start_adhoc_network(
        context: &Arc<StateContext>,
        config: NetworkRequest,
        cancel_token: CancellationToken,
        server_tx: oneshot::Sender<SocketAddr>,
    ) {
        if let Ok(handle) =
            context.adhoc_network_manager.request_network(config, cancel_token).await
        {
            if let Ok(addr) = handle.host_server().await {
                let _ = server_tx.send(addr);
            }
        }
    }

    fn should_reject_wifi_setup(inner: &Arc<DataLinkInner>, peer_nonce: i64) -> bool {
        let our_nonce = {
            // Safety: poisoned lock is a bug.
            #[allow(clippy::expect_used)]
            let state = inner.client_state.lock().expect("Failed to lock client_state");
            state.adhoc_wifi_setup_nonce()
        };

        if let Some(ours) = our_nonce {
            ours < peer_nonce
        } else {
            false
        }
    }

    fn generate_wifi_direct_credentials() -> (String, String) {
        use rand::Rng;
        let random_suffix: String = rand::thread_rng()
            .sample_iter(&rand::distributions::Alphanumeric)
            .take(4)
            .map(char::from)
            .collect();
        let ssid = format!("DIRECT-UP-{random_suffix}");

        let password: String = rand::thread_rng()
            .sample_iter(&rand::distributions::Alphanumeric)
            .take(10)
            .map(char::from)
            .collect();
        (ssid, password)
    }
}

#[async_trait]
impl<F: DataLinkStateFactory> DeviceDataLink for DataLinkImpl<F> {
    async fn update_connection_constraints(
        &self,
        request_id: RequestId,
        connection_constraints: ConnectionConstraints,
    ) {
        Self::run_state_transition_on_inner(&self.inner, Some(request_id), move |state| {
            state.update_connection_constraints(connection_constraints)
        })
        .await;
    }

    fn take_client_side_link_update_receiver(
        &mut self,
    ) -> Option<mpsc::Receiver<ClientSideLinkResult>> {
        self.client_side_link_receiver.take()
    }

    async fn disconnect(&self) {
        Self::run_state_transition_on_inner(&self.inner, None, move |state| state.disconnect())
            .await;
    }
}
