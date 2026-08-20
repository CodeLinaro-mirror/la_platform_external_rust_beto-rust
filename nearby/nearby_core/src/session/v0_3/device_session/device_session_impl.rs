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

//! This module implements the concrete V3 device session management logic.
//!
//! `DeviceSessionImpl` tracks the active logical client and server sessions running on a single
//! physical device connection, managing state transitions like pending setup, PIN comparison,
//! and completed/active session establishment.

use crate::discovery::{DiscoveryEngine, IdentityHandle};
use crate::medium::{ConnectionInfo, ConnectionMedium};
use crate::service_registration::server_config::server_id;
use crate::service_registration::BroadcastEngine;
use crate::session::v0_3::data_link::{
    ConnectionConstraints, DataLinkError, DataLinkFactory, DeviceDataLink,
    QuicConnectionUpdateResult, RequestId,
};
use crate::session::v0_3::device_session::client_session::{
    PendingClientSession, SessionCloseReason, SessionConnectionEvent,
};
use crate::session::v0_3::device_session::{
    ComposedQuicConnection, DeviceSession, IncomingQuicConnection,
};
use crate::session::v0_3::transport::quic_connection;
use crate::session::v0_3::transport::{
    AuthContext, AuthLevel, AuthenticationController, PinCompareData, TransportError,
};
use crate::session::SessionError;
use crate::{
    AuthenticationPolicy, AuthenticationResult, ClientSession, ClientSessionId, DeviceInfo,
    DeviceToDeviceError, HttpRequest, HttpResponse, OptimizationProfile,
    ServerAuthenticationResult, SessionConfig, WebTransportSession,
};
use async_trait::async_trait;
use log::warn;
use std::collections::HashMap;
use std::mem;
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc::Receiver;
use tokio::sync::{mpsc, oneshot, watch, Mutex as AsyncMutex, MutexGuard};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::ServiceId;

type SplitSessionData = (
    HashMap<u64, (ConnectionConstraints, mpsc::Sender<SessionConnectionEvent>)>,
    HashMap<u64, (ServiceId, OptimizationProfile, SessionConfig)>,
);

/// Data tracked for a client session in the pending establishment phase.
#[derive(Clone)]
pub(super) struct PendingClientSessionData {
    /// Sponsoring service identifier.
    service_id: ServiceId,
    /// Requested optimization profile (e.g. low bandwidth vs high bandwidth).
    optimization_profile: OptimizationProfile,
    /// Session configuration settings.
    session_config: SessionConfig,
    /// Channel sender for dispatching session establishment events.
    session_event_sender: mpsc::Sender<SessionConnectionEvent>,
    /// Sequential creation order index.
    order_index: u64,
}

impl PendingClientSessionData {
    /// Derives the required connection constraints for this pending session.
    fn connection_constraints(&self) -> ConnectionConstraints {
        connection_constraints(&self.optimization_profile, &self.session_config)
    }
}

fn connection_constraints(
    optimization_profile: &OptimizationProfile,
    session_config: &SessionConfig,
) -> ConnectionConstraints {
    match optimization_profile {
        OptimizationProfile::SmallMessage => ConnectionConstraints::LowBandwidth,
        _ => ConnectionConstraints::HighBandwidth {
            optimization_profile: *optimization_profile,
            expect_concurrent_sessions: session_config.expect_concurrent_sessions(),
        },
    }
}

/// State machine tracking logical sessions and authentication status on a physical connection.
#[derive(Default)]
pub(super) enum DeviceSessionState {
    /// No active or pending client sessions.
    #[default]
    None,
    /// Physical link is establishing; client sessions are pending connection updates.
    Pending {
        /// Map of session IDs to pending session data.
        client_sessions: HashMap<u64, PendingClientSessionData>,
        /// Background task monitoring physical link and QUIC connection changes.
        connection_monitoring_task: Option<JoinHandle<()>>,
    },
    /// Out-of-band PIN code comparison is in progress.
    PinCompare {
        /// Session ID driving the active PIN comparison.
        pin_compare_session_id: u64,
        /// Data for the session driving the PIN comparison.
        pin_compare_session_data: PendingClientSessionData,
        /// Other client sessions waiting for authentication to complete.
        client_sessions: HashMap<u64, PendingClientSessionData>,
        /// Cryptographic authentication context.
        auth_context: Arc<dyn AuthContext>,
        /// Background task awaiting the PIN comparison request result.
        pin_compare_result_task: Option<JoinHandle<()>>,
    },
    /// The physical connection is authenticated and active client sessions are established.
    Authenticated {
        /// Map of active session IDs to their connection constraints and event channels.
        client_sessions:
            HashMap<u64, (ConnectionConstraints, mpsc::Sender<SessionConnectionEvent>)>,
        /// Cryptographic authentication context.
        auth_context: Arc<dyn AuthContext>,
    },
}

impl DeviceSessionState {
    /// Aggregates connection constraints across all active and pending client sessions.
    pub(super) fn aggregate_connection_constraints(&self) -> Option<ConnectionConstraints> {
        let all_constraints: Vec<_> = match self {
            DeviceSessionState::None => {
                return None;
            }
            DeviceSessionState::Pending { client_sessions, .. } => {
                client_sessions.values().map(|session| session.connection_constraints()).collect()
            }
            DeviceSessionState::PinCompare { client_sessions, .. } => {
                client_sessions.values().map(|session| session.connection_constraints()).collect()
            }
            DeviceSessionState::Authenticated { client_sessions, .. } => {
                client_sessions.values().map(|(constraints, _)| *constraints).collect()
            }
        };

        ConnectionConstraints::aggregate(&all_constraints)
    }

    pub(super) fn is_session_active(&self, session_id: u64) -> bool {
        match self {
            DeviceSessionState::None => false,
            DeviceSessionState::Pending { client_sessions, .. } => {
                client_sessions.contains_key(&session_id)
            }
            DeviceSessionState::PinCompare { pin_compare_session_id, client_sessions, .. } => {
                *pin_compare_session_id == session_id || client_sessions.contains_key(&session_id)
            }
            DeviceSessionState::Authenticated { client_sessions, .. } => {
                client_sessions.contains_key(&session_id)
            }
        }
    }
}

/// Concrete implementation of the [`DeviceSession`] trait.
///
/// Manages the multiplexed set of logical sessions and controls physical links/QUIC paths.
#[allow(dead_code)]
pub(super) struct DeviceSessionImpl {
    /// Tracks request sequence IDs for link update actions.
    current_request_id: AtomicU64,
    /// Handle to physical medium link controller.
    data_link: Box<dyn DeviceDataLink>,
    pub(super) state: Arc<AsyncMutex<DeviceSessionState>>,
    /// Shared identity handle across logical sessions for this physical device.
    identity_handle: std::sync::Mutex<Option<IdentityHandle>>,
}

impl DeviceSessionImpl {
    /// Creates a new `DeviceSessionImpl` bound to a data link controller.
    pub(super) fn new(
        connection_info_list_observer: watch::Receiver<Vec<ConnectionInfo>>,
        broadcast_engine: Arc<dyn BroadcastEngine>,
        discovery_engine: Arc<dyn DiscoveryEngine>,
        data_link_factory: Arc<dyn DataLinkFactory>,
    ) -> Self {
        let mut data_link = data_link_factory.create(
            connection_info_list_observer,
            broadcast_engine,
            discovery_engine,
        );

        Self {
            current_request_id: AtomicU64::new(0),
            data_link,
            identity_handle: std::sync::Mutex::new(None),
            state: Default::default(),
        }
    }

    /// Re-evaluates connection constraints and informs the underlying data link.
    async fn check_and_update_constraints(&self) {
        let state = self.state.lock().await;
        let aggregated_constraints = state.aggregate_connection_constraints();
        let req_id = self.current_request_id.fetch_add(1, Ordering::SeqCst) + 1;
        let handle = self.identity_handle.lock().ok().and_then(|g| g.clone());
        self.data_link.update_connection_constraints(req_id, handle, aggregated_constraints).await;
    }

    /// Spawns a background task monitoring QUIC connection updates from the data link.
    fn start_connection_monitoring_task(self: Arc<Self>) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut update_rx = self.data_link.quic_connection_update_state();
            loop {
                let update = { update_rx.borrow_and_update().clone() };
                if let Some(quic_connection) = update.quic_connection {
                    self.clone().update_pending_device_session_state(quic_connection).await;
                    return;
                }
                if self.current_request_id.load(Ordering::SeqCst) <= update.request_id {
                    // Request ID matches but connection is missing; fail all pending sessions.
                    let state = self.state.lock().await;
                    self.fail_all_sessions(
                        state,
                        SessionCloseReason::ConnectionFailed(SessionError::Internal(
                            "Device connection failed or closed".to_string(),
                        )),
                    )
                    .await;
                    return;
                }
                if update_rx.changed().await.is_err() {
                    warn!("connection update sender dropped");
                    let state = self.state.lock().await;
                    self.fail_all_sessions(
                        state,
                        SessionCloseReason::ConnectionFailed(SessionError::Internal(
                            "Connection update sender dropped".to_string(),
                        )),
                    )
                    .await;
                    break;
                }
            }
        })
    }

    /// Fails all sessions across any device session state, sends Closed(reason) events, and resets state to None.
    async fn fail_all_sessions(
        &self,
        mut state: MutexGuard<'_, DeviceSessionState>,
        reason: SessionCloseReason,
    ) {
        let senders: Vec<mpsc::Sender<SessionConnectionEvent>> = match &mut *state {
            DeviceSessionState::None => Vec::new(),
            DeviceSessionState::Pending { client_sessions, .. } => {
                let senders = client_sessions
                    .drain()
                    .map(|(_, session_data)| session_data.session_event_sender)
                    .collect();
                *state = DeviceSessionState::None;
                senders
            }
            DeviceSessionState::PinCompare {
                pin_compare_session_data, client_sessions, ..
            } => {
                let mut senders: Vec<_> = client_sessions
                    .drain()
                    .map(|(_, session_data)| session_data.session_event_sender)
                    .collect();
                senders.push(pin_compare_session_data.session_event_sender.clone());
                *state = DeviceSessionState::None;
                senders
            }
            DeviceSessionState::Authenticated { client_sessions, .. } => {
                let senders = client_sessions.drain().map(|(_, (_, sender))| sender).collect();
                *state = DeviceSessionState::None;
                senders
            }
        };
        drop(state);

        for sender in senders {
            let _ = sender.send(SessionConnectionEvent::Closed(reason.clone())).await;
        }
        self.check_and_update_constraints().await;
    }

    /// Updates pending session state when a QUIC connection becomes available.
    async fn update_pending_device_session_state(
        self: Arc<Self>,
        quic_connection: Arc<dyn ComposedQuicConnection>,
    ) {
        let mut state = self.state.lock().await;
        if let DeviceSessionState::Pending { client_sessions, .. } = &mut *state {
            let auth_level =
                { quic_connection.auth_context().auth_level().borrow_and_update().clone() };
            match auth_level {
                AuthLevel::Unauthenticated => {
                    // Pick the earliest pending session to drive PIN code comparison.
                    let Some((pin_compare_session_id, _)) = client_sessions
                        .iter()
                        .min_by_key(|(session_id, session_data)| session_data.order_index)
                    else {
                        *state = DeviceSessionState::None;
                        return;
                    };
                    let pin_compare_session_id = *pin_compare_session_id;
                    #[allow(clippy::unwrap_used)]
                    let pin_compare_session_data =
                        client_sessions.remove(&pin_compare_session_id).unwrap();
                    let service_id = pin_compare_session_data.service_id;
                    let unsecured_meta_data = pin_compare_session_data
                        .session_config
                        .unsecured_metadata()
                        .map(|b| b.to_vec());

                    *state = DeviceSessionState::PinCompare {
                        pin_compare_session_id,
                        pin_compare_session_data,
                        client_sessions: mem::take(client_sessions),
                        auth_context: quic_connection.auth_context(),
                        pin_compare_result_task: Some(self.clone().start_pin_compare_result_task(
                            service_id,
                            unsecured_meta_data,
                            quic_connection,
                        )),
                    }
                }
                AuthLevel::Authenticated => {
                    let (auth_client_sessions, mut partial_session_data) =
                        Self::split_session_data(client_sessions);
                    *state = DeviceSessionState::Authenticated {
                        client_sessions: auth_client_sessions,
                        auth_context: quic_connection.auth_context(),
                    };
                    for (session_id, (service_id, optimization_profile, session_config)) in
                        partial_session_data.drain()
                    {
                        let self_clone = self.clone();
                        let _session_creation_task = tokio::spawn(async move {
                            self_clone
                                .establish_queued_session(
                                    service_id,
                                    session_id,
                                    optimization_profile,
                                    session_config,
                                )
                                .await;
                        });
                    }
                }
                AuthLevel::Failure(err) => {
                    self.fail_all_sessions(state, SessionCloseReason::AuthenticationFailed(err))
                        .await;
                }
            }
        }
    }

    /// Splits pending session data into active session mappings and request configuration tuples.
    fn split_session_data(
        client_sessions: &mut HashMap<u64, PendingClientSessionData>,
    ) -> SplitSessionData {
        let mut auth_client_sessions = HashMap::new();
        let mut partial_session_data = HashMap::new();
        for (session_id, session_data) in client_sessions.drain() {
            let _ = auth_client_sessions.insert(
                session_id,
                (session_data.connection_constraints(), session_data.session_event_sender),
            );
            let _ = partial_session_data.insert(
                session_id,
                (
                    session_data.service_id,
                    session_data.optimization_profile,
                    session_data.session_config,
                ),
            );
        }
        (auth_client_sessions, partial_session_data)
    }

    /// Spawns a task to drive out-of-band PIN code verification on the authentication context.
    fn start_pin_compare_result_task(
        self: Arc<Self>,
        service_id: ServiceId,
        unsecured_metadata: Option<Vec<u8>>,
        quic_connection: Arc<dyn ComposedQuicConnection>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let auth_context = quic_connection.auth_context();
            let pin_compare_response =
                auth_context.pin_compare_request(service_id, unsecured_metadata).await;
            let pin_compare_error = {
                let state = self.state.lock().await;
                if let DeviceSessionState::PinCompare { pin_compare_session_data, .. } = &*state {
                    match pin_compare_response {
                        Ok(data) => {
                            let event_sender =
                                pin_compare_session_data.session_event_sender.clone();
                            let _ = event_sender
                                .send(SessionConnectionEvent::PinCodeRequired {
                                    pin_code: data.pin_code,
                                    unsecured_metadata: data.unencrypted_metadata,
                                })
                                .await;
                            None
                        }
                        Err(err) => Some(err),
                    }
                } else {
                    None
                }
            };

            if let Some(err) = pin_compare_error {
                warn!("PIN generation failed: {err:?}");
                let close_reason = match err {
                    SessionError::AuthenticationFailed(_) => {
                        SessionCloseReason::AuthenticationFailed(err)
                    }
                    other => SessionCloseReason::ConnectionFailed(other),
                };
                let state = self.state.lock().await;
                self.fail_all_sessions(state, close_reason).await;
            }
        })
    }

    async fn get_quic_connection_when_req_id_match(
        &self,
    ) -> Result<QuicConnectionUpdateResult, SessionError> {
        let mut state_rx = self.data_link.quic_connection_update_state();
        loop {
            let update = { state_rx.borrow_and_update().clone() };
            if update.request_id >= self.current_request_id.load(Ordering::SeqCst) {
                return Ok(update);
            }
            if state_rx.changed().await.is_err() {
                warn!("connection update sender dropped");
                return Err(SessionError::Internal("connection update sender dropped".into()));
            }
        }
    }

    async fn await_connection_update_and_open_session(
        &self,
        service_id: ServiceId,
        session_id_u64: u64,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
    ) -> Result<Option<Vec<u8>>, SessionError> {
        let update = self.get_quic_connection_when_req_id_match().await?;
        let Some(quic_connection) = update.quic_connection.clone() else {
            return Err(SessionError::Internal("ConnectionFailure".to_string()));
        };

        let constraints = connection_constraints(&optimization_profile, &session_config);
        if constraints != ConnectionConstraints::LowBandwidth
            && !quic_connection.connection_medium().is_high_speed()
        {
            return Err(SessionError::Internal("ConnectionFailure".to_string()));
        }

        {
            let state = self.state.lock().await;
            if !state.is_session_active(session_id_u64) {
                return Err(SessionError::Internal("Session cancelled".into()));
            }
            quic_connection
                .open_client_session(
                    service_id,
                    session_id_u64,
                    optimization_profile,
                    session_config.authentication_policy().unwrap_or_default(),
                    session_config.unsecured_metadata().map(|b| b.to_vec()),
                )
                .await
        }
    }

    /// Drives a client session establishment request over the underlying QUIC connection.
    async fn establish_queued_session(
        self: Arc<Self>,
        service_id: ServiceId,
        session_id_u64: u64,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
    ) {
        self.check_and_update_constraints().await;

        let Some((_, event_sender)) = ({
            let state = self.state.lock().await;
            if let DeviceSessionState::Authenticated { client_sessions, .. } = &*state {
                client_sessions.get(&session_id_u64).cloned()
            } else {
                None
            }
        }) else {
            warn!("Can't find session in state");
            return;
        };

        let metadata = match self
            .await_connection_update_and_open_session(
                service_id,
                session_id_u64,
                optimization_profile,
                session_config,
            )
            .await
        {
            Ok(metadata) => metadata,
            Err(e) => {
                let _ = event_sender
                    .send(SessionConnectionEvent::Closed(SessionCloseReason::ConnectionFailed(e)))
                    .await;
                self.remove_session(session_id_u64, false).await;
                return;
            }
        };
        let _ = event_sender
            .send(SessionConnectionEvent::Authenticated { unsecured_metadata: metadata })
            .await;
    }
}

#[async_trait]
impl DeviceSession for DeviceSessionImpl {
    async fn create_session(
        self: Arc<Self>,
        service_id: ServiceId,
        identity_handle: Option<IdentityHandle>,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
        cancellation_token: CancellationToken,
    ) -> Result<AuthenticationResult<Box<dyn ClientSession>>, SessionError> {
        let session_id_u64 = rand::random::<u64>();
        let (session_event_sender, session_event_receiver) = mpsc::channel(100);
        let client_session_data = PendingClientSessionData {
            service_id,
            optimization_profile,
            session_config,
            session_event_sender,
            order_index: self.current_request_id.fetch_add(1, Ordering::SeqCst),
        };

        if let Ok(mut guard) = self.identity_handle.lock() {
            *guard = identity_handle;
        }

        let device_session_ref: Arc<dyn DeviceSession> = self.clone();
        let pending_session = PendingClientSession::new(
            session_id_u64,
            service_id,
            device_session_ref,
            client_session_data.session_config.clone(),
            cancellation_token,
            session_event_receiver,
            DeviceInfo::default(),
        );

        {
            let mut state = self.state.lock().await;
            match &mut *state {
                DeviceSessionState::None => {
                    *state = DeviceSessionState::Pending {
                        client_sessions: HashMap::from([(session_id_u64, client_session_data)]),
                        connection_monitoring_task: Some(
                            self.clone().start_connection_monitoring_task(),
                        ),
                    };
                }
                DeviceSessionState::Pending { client_sessions, .. } => {
                    let _ = client_sessions.insert(session_id_u64, client_session_data);
                }
                DeviceSessionState::PinCompare { client_sessions, .. } => {
                    let _ = client_sessions.insert(session_id_u64, client_session_data);
                }
                DeviceSessionState::Authenticated { client_sessions, .. } => {
                    let _ = client_sessions.insert(
                        session_id_u64,
                        (
                            client_session_data.connection_constraints(),
                            client_session_data.session_event_sender,
                        ),
                    );
                    let self_clone = self.clone();
                    let _session_creation_task = tokio::spawn(async move {
                        self_clone
                            .establish_queued_session(
                                client_session_data.service_id,
                                session_id_u64,
                                client_session_data.optimization_profile,
                                client_session_data.session_config,
                            )
                            .await;
                    });
                }
            }
        }
        self.check_and_update_constraints().await;
        pending_session.wait_for_result().await
    }

    async fn remove_session(&self, session_id: u64, is_cancel: bool) {
        enum RemovalAction {
            None,
            RejectPinCompare {
                auth_context: Arc<dyn AuthContext>,
                failed_senders: Vec<mpsc::Sender<SessionConnectionEvent>>,
            },
            CloseQuicSession(Arc<dyn ComposedQuicConnection>),
        }

        let action = {
            let mut state = self.state.lock().await;
            match &mut *state {
                DeviceSessionState::None => RemovalAction::None,
                DeviceSessionState::Pending { client_sessions, connection_monitoring_task } => {
                    let _ = client_sessions.remove(&session_id);
                    if client_sessions.is_empty() {
                        let task_to_abort = connection_monitoring_task.take();
                        *state = DeviceSessionState::None;
                        if let Some(task) = task_to_abort {
                            task.abort();
                        }
                    }
                    RemovalAction::None
                }
                DeviceSessionState::PinCompare {
                    pin_compare_session_id,
                    client_sessions,
                    auth_context,
                    pin_compare_result_task,
                    ..
                } => {
                    if is_cancel {
                        // We ignore cancel if pin compare negotiation has already started, to
                        // avoid unnecessary connection failures.
                        RemovalAction::None
                    } else if session_id == *pin_compare_session_id {
                        let auth_ctx = auth_context.clone();
                        let failed_senders: Vec<_> = client_sessions
                            .drain()
                            .map(|(_, session_data)| session_data.session_event_sender)
                            .collect();
                        let task_to_abort = pin_compare_result_task.take();
                        *state = DeviceSessionState::None;
                        if let Some(task) = task_to_abort {
                            task.abort();
                        }
                        RemovalAction::RejectPinCompare { auth_context: auth_ctx, failed_senders }
                    } else {
                        let _ = client_sessions.remove(&session_id);
                        RemovalAction::None
                    }
                }
                DeviceSessionState::Authenticated { client_sessions, .. } => {
                    if client_sessions.remove(&session_id).is_some() {
                        let update_rx = self.data_link.quic_connection_update_state();
                        let update = update_rx.borrow();
                        let conn = update.quic_connection.clone();
                        if client_sessions.is_empty() {
                            *state = DeviceSessionState::None;
                        }
                        conn.map(RemovalAction::CloseQuicSession).unwrap_or(RemovalAction::None)
                    } else {
                        RemovalAction::None
                    }
                }
            }
        };

        match action {
            RemovalAction::None => {}
            RemovalAction::RejectPinCompare { auth_context, failed_senders } => {
                for sender in failed_senders {
                    let _ = sender
                        .send(SessionConnectionEvent::Closed(
                            SessionCloseReason::AuthenticationFailed(
                                SessionError::AuthenticationFailed(
                                    "PIN comparison rejected".to_string(),
                                ),
                            ),
                        ))
                        .await;
                }
                if let Err(e) = auth_context.on_pin_compare_result(false).await {
                    warn!("Pin compare result sending error: {e:?}");
                }
            }
            RemovalAction::CloseQuicSession(quic_connection) => {
                quic_connection.close_client_session(session_id).await;
            }
        }

        self.check_and_update_constraints().await;
    }

    async fn accept_session(self: Arc<Self>, session_id: u64) -> Result<(), SessionError> {
        let (auth_context_cloned, partial_session_data) = {
            let mut state = self.state.lock().await;
            if let DeviceSessionState::PinCompare {
                pin_compare_session_id,
                pin_compare_session_data,
                client_sessions,
                auth_context,
                ..
            } = &mut *state
            {
                if session_id != *pin_compare_session_id {
                    warn!("Pin compare Session ID doesn't match!");
                    return Err(SessionError::Internal(
                        "Pin compare Session ID doesn't match!".into(),
                    ));
                }

                let pin_compare_session_data_cloned = pin_compare_session_data.clone();
                let auth_context_cloned = auth_context.clone();

                let _ = client_sessions.insert(session_id, pin_compare_session_data_cloned);
                let (auth_client_sessions, partial_session_data) =
                    Self::split_session_data(client_sessions);

                // TODO wait for the peer to be authenticated
                *state = DeviceSessionState::Authenticated {
                    client_sessions: auth_client_sessions.clone(),
                    auth_context: auth_context_cloned.clone(),
                };
                (auth_context_cloned, partial_session_data)
            } else {
                return Err(SessionError::Internal("Not in pin compare state".to_string()));
            }
        };

        // Step 1: Notify peer of PIN compare acceptance
        if let Err(e) = auth_context_cloned.on_pin_compare_result(true).await {
            warn!("Pin compare result sending error: {e:?}");
            let state = self.state.lock().await;
            self.fail_all_sessions(state, SessionCloseReason::ConnectionFailed(e.clone())).await;
            return Err(e);
        }

        // Step 2: Dispatch ALL sessions concurrently (including the driving session)
        for (stored_session_id, (service_id, optimization_profile, session_config)) in
            partial_session_data
        {
            let self_clone = self.clone();
            let _session_creation_task = tokio::spawn(async move {
                self_clone
                    .establish_queued_session(
                        service_id,
                        stored_session_id,
                        optimization_profile,
                        session_config,
                    )
                    .await;
            });
        }

        Ok(())
    }

    async fn send_http_request(
        &self,
        session_id: u64,
        request: HttpRequest,
    ) -> Result<HttpResponse, DeviceToDeviceError> {
        {
            let state = self.state.lock().await;
            if let DeviceSessionState::Authenticated { client_sessions, .. } = &*state {
                if !client_sessions.contains_key(&session_id) {
                    return Err(DeviceToDeviceError::TransportFailure(format!(
                        "Session not found session_id = {session_id}"
                    )));
                }
            } else {
                return Err(DeviceToDeviceError::TransportFailure(
                    "Can't send data when not authenticated".to_string(),
                ));
            }
        }
        let quic_connection = {
            let update_rx = self.data_link.quic_connection_update_state();
            let update = update_rx.borrow();
            update
                .quic_connection
                .clone()
                .ok_or(DeviceToDeviceError::TransportFailure("Device not connected".to_string()))?
        };
        let client_transport = quic_connection
            .get_client_transport()
            .await
            .map_err(|e| DeviceToDeviceError::TransportFailure(format!("{e:?}")))?;
        client_transport
            .send_http_request(session_id, request)
            .await
            .map_err(|e| DeviceToDeviceError::TransportFailure(format!("{e:?}")))
    }

    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError> {
        todo!()
    }

    async fn inject_incoming_quic_connection(
        &self,
        _medium: ConnectionMedium,
        quic_connection: Box<dyn IncomingQuicConnection>,
    ) {
        self.data_link
            .update_incoming_quic_connection(
                self.current_request_id.fetch_add(1, Ordering::SeqCst) + 1,
                quic_connection,
            )
            .await;
    }

    fn take_incoming_client_session_receiver(
        &self,
    ) -> Option<Receiver<Option<(ServiceId, ServerAuthenticationResult)>>> {
        self.data_link.take_incoming_client_session_receiver()
    }

    fn active_state(&self) -> watch::Receiver<bool> {
        self.data_link.active_state()
    }
}
