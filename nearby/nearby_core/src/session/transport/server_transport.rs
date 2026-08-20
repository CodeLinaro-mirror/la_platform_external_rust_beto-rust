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

#![allow(dead_code)]

use super::{
    utils, SecurityContext, ServerPeerTransport, SessionAuthenticationResult,
    SupplementaryPairingState, TlsSecurityContext, TransportError, TransportReadiness,
    TransportStateContext,
};
use crate::api::HttpRequest as ApiHttpRequest;
use crate::api::{
    ClientSessionId, HttpMethod, LengthEncoding, ServerSideClientSession,
    ServerSideClientSessionEvent, ServiceId,
};
use crate::api::{DeviceInfo, DeviceToDeviceError};
use crate::discovery::DeviceUniqueId;
use crate::medium::PhysicalSocket;
use crate::medium::{ConnectionMedium, ServerSocket};
use crate::service_registration::ActiveServiceConfig;
use crate::session::server_session::{HttpRequestHandlerImpl, ServerSessionImpl};
use crate::session::transport::auth::{PinCodeCompareResponder, PostHandshakeFlow};
use crate::session::transport::control::requests::{
    ClientSessionRequestPayload, ControlRequest, ControlRequestType,
};
use crate::session::transport::control::ControlChannel;
use crate::session::transport::control::{
    format_control_frame, AuthenticationRequestPayload, AuthenticationResponsePayload,
    ClientSessionResponsePayload, ControlResponse, ErrorCode, ErrorResponsePayload,
};
use crate::session::transport::IncomingServerSession;
use async_trait::async_trait;
use crypto_provider::CryptoProvider;
use crypto_provider_default::CryptoProviderImpl;
use protobuf::{Parse, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio::sync::watch;
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::Duration;
use up_wire_proto::proto::ControlFrame;

/// Wraps an active HTTP/3 peer connection and manages its background event loop.
///
/// Dropping this wrapper releases its keep-alive token, allowing the parent `ServerHandle` to eventually drop.
pub(in crate::session) struct PeerConnectionWrapper {
    /// The underlying HTTP/3 peer connection. Shared with the event loop task for early release on disconnect.
    connection: Arc<Mutex<Option<Arc<dyn http3::v2::PeerConnection>>>>,
    /// Task handle for the event loop.
    event_loop_task: tokio::task::JoinHandle<()>,
    inbound_control_frame_rx: Option<mpsc::Receiver<ControlFrame>>,
    inbound_request_rx:
        Option<mpsc::Receiver<(http3::HttpRequest, Box<dyn http3::v2::HttpResponder>)>>,
    /// Custom socket kept alive with the connection.
    _physical_socket: Option<Box<dyn PhysicalSocket>>,
}

impl PeerConnectionWrapper {
    /// Constructs a new `PeerConnectionWrapper` holding the active peer connection.
    ///
    /// Because incoming connections are created by the `TransportFactory` before
    /// being routed to a specific server session, this wrapper buffers early control frames
    /// in an internal channel and exposes a `Receiver` for the session to take later.
    pub(in crate::session) fn new(
        connection: Box<dyn http3::v2::PeerConnection>,
        keep_alive: mpsc::Sender<()>,
        physical_socket: Option<Box<dyn PhysicalSocket>>,
    ) -> Self {
        let connection: Arc<dyn http3::v2::PeerConnection> = Arc::from(connection);
        let connection_shared = Arc::new(Mutex::new(Some(connection.clone())));
        let connection_shared_clone = connection_shared.clone();

        let (inbound_control_frame_tx, inbound_control_frame_rx) = tokio::sync::mpsc::channel(64);
        let (inbound_request_tx, inbound_request_rx) = tokio::sync::mpsc::channel(64);

        let event_loop_task = tokio::spawn(async move {
            // Move the keep_alive token into the task.
            // When the connection event loop finishes (e.g. peer disconnects),
            // this task completes and the token is dropped, signaling the server lifecycle task.
            let _keep_alive_token = keep_alive;
            let connection_clone = connection;
            loop {
                let event = connection_clone.next_event().await;
                if let Some(event) = event {
                    match event {
                        http3::v2::PeerConnectionEvent::Request { request, responder } => {
                            log::debug!(
                                "Oxide ServerTransport received incoming HTTP request: method={:?}, uri={}",
                                request.method,
                                request.uri
                            );
                            let _ = inbound_request_tx.send((request, responder)).await;
                        }
                        http3::v2::PeerConnectionEvent::ControlMessageReceived(bytes) => {
                            match ControlFrame::parse(&bytes) {
                                Ok(frame) => {
                                    log::info!(
                                        "ActiveSessionWrapper: Received {}",
                                        format_control_frame(&frame)
                                    );
                                    let _ = inbound_control_frame_tx.send(frame).await;
                                }
                                Err(e) => {
                                    log::error!(
                                        "ActiveSessionWrapper: Failed to parse ControlFrame: {e:?}"
                                    );
                                }
                            }
                        }
                        http3::v2::PeerConnectionEvent::PathEvent(path_ev) => {
                            log::info!("ActiveSessionWrapper: PathEvent: {path_ev:?}");
                        }
                        http3::v2::PeerConnectionEvent::OnDisconnected { reason } => {
                            log::info!("ServerTransport: Peer connection disconnected: {reason:?}");
                            break;
                        }
                    }
                } else {
                    break; // Peer disconnected
                }
            }
            if let Ok(mut conn) = connection_shared_clone.lock() {
                *conn = None;
            }
        });
        Self {
            connection: connection_shared,
            event_loop_task,
            inbound_control_frame_rx: Some(inbound_control_frame_rx),
            inbound_request_rx: Some(inbound_request_rx),
            _physical_socket: physical_socket,
        }
    }

    /// Returns the underlying active HTTP/3 peer connection, if it exists.
    pub(super) fn active_connection(&self) -> Option<Arc<dyn http3::v2::PeerConnection>> {
        self.connection.lock().ok().and_then(|c| c.clone())
    }

    /// Takes the receiver for inbound control frames. Can only be called once.
    pub(super) fn take_inbound_control_frame_rx(&mut self) -> Option<mpsc::Receiver<ControlFrame>> {
        self.inbound_control_frame_rx.take()
    }

    pub(super) fn return_inbound_control_frame_rx(&mut self, rx: mpsc::Receiver<ControlFrame>) {
        if self.inbound_control_frame_rx.is_some() {
            log::error!("inbound_control_frame_rx was not empty when returning it");
        }
        self.inbound_control_frame_rx = Some(rx);
    }

    pub(super) fn take_inbound_request_rx(
        &mut self,
    ) -> Option<mpsc::Receiver<(http3::HttpRequest, Box<dyn http3::v2::HttpResponder>)>> {
        self.inbound_request_rx.take()
    }
}

impl Drop for PeerConnectionWrapper {
    fn drop(&mut self) {
        log::info!("PeerConnectionWrapper dropped, closing QUIC server connection");
        self.event_loop_task.abort();
        let connection = if let Ok(mut conn) = self.connection.lock() { conn.take() } else { None };
        if let Some(_connection) = connection {
            #[allow(clippy::let_underscore_future)]
            let _ = tokio::spawn(async move {
                // TODO: revisit when to close, call connection.close().await if needed
            });
        }
    }
}

impl std::fmt::Debug for PeerConnectionWrapper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PeerConnectionWrapper").finish_non_exhaustive()
    }
}

/// A bundle of all incoming peer connections from the peer device.
pub(in crate::session) type PeerConnectionBundle = Vec<PeerConnectionWrapper>;

/// Extension methods for `PeerConnectionBundle`.
pub(in crate::session) trait PeerConnectionBundleExt {
    /// Returns the most recently added, still-active peer connection, if any.
    fn active_connection(&self) -> Option<Arc<dyn http3::v2::PeerConnection>>;
}

impl PeerConnectionBundleExt for PeerConnectionBundle {
    fn active_connection(&self) -> Option<Arc<dyn http3::v2::PeerConnection>> {
        for c in self.iter().rev() {
            if !c.event_loop_task.is_finished() {
                if let Ok(c_lock) = c.connection.lock() {
                    if let Some(arc_conn) = &*c_lock {
                        return Some(arc_conn.clone());
                    }
                }
            }
        }
        None
    }
}

/// Represents the unified transport and authentication state for a server transport.
pub(in crate::session) type ServerTransportState =
    super::TransportState<Arc<std::sync::Mutex<PeerConnectionBundle>>>;

/// Implementation of the server peer transport layer.
struct ActiveSession {
    sender: mpsc::Sender<ServerSideClientSessionEvent>,
}

/// Implementation of the server peer transport layer.
pub(in crate::session) struct PeerTransportServerImpl {
    device_unique_id: DeviceUniqueId,

    /// Wrapper context for state sender, readiness sender, and cleanup trigger sender.
    state_ctx: TransportStateContext<Arc<std::sync::Mutex<PeerConnectionBundle>>>,

    /// Receiver for monitoring transport readiness changes before it is handed over to the migration responder.
    readiness_receiver: Mutex<Option<watch::Receiver<TransportReadiness>>>,

    /// The control channel used for L4 management.
    control_channel: ControlChannel,
    /// The control channel used for migration signaling.
    migration_control_channel: Mutex<Option<ControlChannel>>,
    /// Sender to pass incoming control frames to the control channel dispatcher.
    inbound_control_frame_tx: mpsc::Sender<ControlFrame>,
    /// Background task for dispatching outbound control frames.
    outbound_control_frame_dispatcher_task: tokio::task::JoinHandle<()>,

    /// Background task for listening to ClientSession control messages and creating ServerSessions.
    client_session_dispatcher_task: tokio::task::JoinHandle<()>,
    /// Background task for updating authentication state.
    auth_state_updater_task: tokio::task::JoinHandle<()>,
    /// Background task for forwarding authentication requests.
    auth_request_forwarder_task: tokio::task::JoinHandle<()>,
    /// Map of active ClientSessions, mapping ClientSessionId to ActiveSession.
    active_server_sessions: Arc<std::sync::Mutex<HashMap<ClientSessionId, ActiveSession>>>,
    /// Receiver for newly established server sessions, which the parent SessionManager takes and handles.
    incoming_server_session_rx: Mutex<Option<mpsc::Receiver<IncomingServerSession>>>,
    /// Sender for dispatching raw incoming HTTP requests from the connection event loop to the session request router.
    inbound_request_tx: mpsc::Sender<(http3::HttpRequest, Box<dyn http3::v2::HttpResponder>)>,
}

impl Drop for PeerTransportServerImpl {
    fn drop(&mut self) {
        self.outbound_control_frame_dispatcher_task.abort();
        self.client_session_dispatcher_task.abort();
        self.auth_state_updater_task.abort();
        self.auth_request_forwarder_task.abort();
    }
}

impl PeerTransportServerImpl {
    /// Constructs a new `PeerTransportServerImpl` initializing its internal state.
    ///
    /// This method sets up the necessary `mpsc` and `watch` channels for multiplexing
    /// control frames and HTTP requests. It spawns background asynchronous dispatcher tasks
    /// to handle outbound control frames, inbound ClientSession management, and routing
    /// of incoming HTTP requests to the correct active `ClientSession`.
    pub(in crate::session) fn new(
        device_unique_id: DeviceUniqueId,
        active_service_configs: watch::Receiver<HashMap<ServiceId, ActiveServiceConfig>>,
        cleanup_tx: tokio::sync::mpsc::Sender<()>,
    ) -> Self {
        let (tx, rx) = watch::channel(TransportReadiness::NotReady);
        let (state_tx, _) = watch::channel(ServerTransportState::Disconnected);
        let state_ctx = TransportStateContext::new(state_tx, tx, cleanup_tx);

        let (outbound_control_frame_tx, outbound_control_frame_rx) = mpsc::channel(64);
        let (inbound_control_frame_tx, inbound_control_frame_rx) = mpsc::channel(64);
        let (inbound_request_tx, inbound_request_rx) =
            mpsc::channel::<(http3::HttpRequest, Box<dyn http3::v2::HttpResponder>)>(64);

        let control_channel =
            ControlChannel::new(outbound_control_frame_tx, inbound_control_frame_rx);
        let migration_control_channel = control_channel.clone();

        let outbound_control_frame_dispatcher_task = Self::spawn_outbound_control_frame_dispatcher(
            outbound_control_frame_rx,
            state_ctx.state_sender.clone(),
        );

        let client_session_req_rx =
            control_channel.register_request_handler(ControlRequestType::ClientSession);
        let (incoming_server_session_tx, incoming_server_session_rx) =
            mpsc::channel::<IncomingServerSession>(64);
        let active_server_sessions = Arc::new(std::sync::Mutex::new(HashMap::new()));

        // Background task: Listens for incoming ControlFrames related to ClientSessions (Open/Close).
        // It creates a new `ServerSessionImpl` for an `OpenSession` request, providing it with an `event_rx`
        // channel, and passes the session to `incoming_server_session_tx`.
        let (client_session_dispatcher_task, auth_state_updater_task, auth_request_forwarder_task) =
            Self::spawn_client_session_dispatcher_task(
                client_session_req_rx,
                incoming_server_session_tx,
                active_server_sessions.clone(),
                device_unique_id.clone(),
                active_service_configs,
                control_channel.clone(),
                state_ctx.clone(),
            );

        // Background task: Listens for incoming HTTP requests and routes them to the correct `ServerSessionImpl`.
        // Extracts the `client_session_id` from the URI path `/{client_session_id}/...`, looks up the corresponding
        // event sender channel for that session, and dispatches the HTTP request as an event.
        //
        // Note: This task does not need to be explicitly dropped/aborted. It will automatically exit
        // when `inbound_request_tx` is dropped (which happens when `PeerTransportServerImpl` is dropped),
        // causing `inbound_request_rx.recv().await` to return `None`.
        std::mem::drop(Self::spawn_inbound_request_dispatcher_task(
            inbound_request_rx,
            active_server_sessions.clone(),
            state_ctx.state_sender.clone(),
        ));

        Self {
            device_unique_id,
            state_ctx,
            readiness_receiver: Mutex::new(Some(rx)),
            control_channel,
            migration_control_channel: Mutex::new(Some(migration_control_channel)),
            inbound_control_frame_tx,
            outbound_control_frame_dispatcher_task,
            client_session_dispatcher_task,
            auth_state_updater_task,
            auth_request_forwarder_task,
            active_server_sessions,
            incoming_server_session_rx: Mutex::new(Some(incoming_server_session_rx)),
            inbound_request_tx,
        }
    }

    /// Spawns a background task to process and serialize outbound control frames.
    ///
    /// It attempts to send each frame over the most recently active peer connection.
    fn spawn_outbound_control_frame_dispatcher(
        mut outbound_control_frame_rx: mpsc::Receiver<ControlFrame>,
        state_tx: watch::Sender<ServerTransportState>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(frame) = outbound_control_frame_rx.recv().await {
                let bytes = frame.serialize().unwrap_or_default();
                let conn_to_send = {
                    if let Some(bundle) = state_tx.borrow().connection() {
                        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                        #[allow(clippy::unwrap_used)]
                        bundle.lock().unwrap().active_connection()
                    } else {
                        None
                    }
                };
                if let Some(peer_conn) = conn_to_send {
                    if let Err(e) = peer_conn.send_control_message(&bytes).await {
                        log::error!("Failed to send control message: {e:?}");
                    }
                } else {
                    log::error!(
                        "Dropped control message - no active server connections: {frame:?}"
                    );
                }
            }
        })
    }

    async fn run_auth_state_updater(
        state_ctx: TransportStateContext<Arc<std::sync::Mutex<PeerConnectionBundle>>>,
        mut event_rx: mpsc::Receiver<super::auth::PinCompareResponderEvent>,
    ) {
        log::info!("Server Auth Updater started");
        while let Some(event) = event_rx.recv().await {
            log::info!("Server Auth Updater: received event {event:?}");
            match event {
                super::auth::PinCompareResponderEvent::ProtocolError => {
                    log::warn!("Server Auth Updater: protocol error. Disconnecting.");
                    state_ctx.modify_transport_state(|s| *s = ServerTransportState::Disconnected);
                }
                super::auth::PinCompareResponderEvent::PinCodeGenerated {
                    sequence_id,
                    pin_code,
                    peer_unsecured_metadata,
                } => {
                    state_ctx.modify_transport_state(|s| {
                        s.pin_code_generated(
                            pin_code.clone(),
                            peer_unsecured_metadata.clone(),
                            sequence_id,
                        );
                    });
                }
                super::auth::PinCompareResponderEvent::FinishPinCompareReceived {
                    sequence_id: _,
                    approved,
                } => {
                    state_ctx.modify_transport_state(|s| {
                        if approved {
                            s.peer_accepted();
                        } else {
                            s.peer_rejected();
                        }
                    });
                }
            }
        }
        log::info!("Server Auth Updater stopped");
    }

    async fn authentication_request_forwarder(
        mut auth_req_rx: mpsc::Receiver<ControlRequest>,
        mut forwarder_rx: mpsc::Receiver<mpsc::Sender<ControlRequest>>,
    ) {
        let mut forwarder: Option<mpsc::Sender<ControlRequest>> = None;
        let mut pending_req: Option<ControlRequest> = None;
        loop {
            tokio::select! {
                req = auth_req_rx.recv() => {
                    match req {
                        Some(req) => {
                            if let Some(tx) = forwarder.as_ref() {
                                if let Err(e) = tx.send(req).await {
                                    // Only keep the the InitiaitePinCompare request.
                                    if matches!(e.0, ControlRequest::Authentication { sequence_id: _,
                                        request: AuthenticationRequestPayload::InitiatePinCompare { .. },
                                        ..
                                    }) {
                                        pending_req = Some(e.0);
                                    }
                                    forwarder = None;
                                }
                            } else if matches!(req, ControlRequest::Authentication { sequence_id: _,
                                request: AuthenticationRequestPayload::InitiatePinCompare { .. },
                                ..
                            }) {
                                pending_req = Some(req);
                            }
                        }
                        None => {
                            log::warn!("auth request channel closed, dropping task");
                            break;
                        }
                    }
                },
                tx = forwarder_rx.recv() => {
                    match tx {
                        Some(tx) => {
                            forwarder = Some(tx.clone());
                            if let Some(req) = pending_req.take() {
                                if let Err(e) = tx.send(req).await {
                                    log::warn!("Failed to send pending request: {e}");
                                }
                            }
                        },
                        None => {
                            log::warn!("channel closed, dropping task");
                            break;
                        },
                    }
                },
            }
        }
    }

    fn spawn_client_session_dispatcher_task(
        mut client_session_req_rx: mpsc::Receiver<ControlRequest>,
        incoming_server_session_tx: mpsc::Sender<IncomingServerSession>,
        active_sessions: Arc<
            std::sync::Mutex<std::collections::HashMap<crate::api::ClientSessionId, ActiveSession>>,
        >,
        device_unique_id: DeviceUniqueId,
        active_service_configs: tokio::sync::watch::Receiver<
            std::collections::HashMap<
                unified_protocol_common::ServiceId,
                crate::service_registration::ActiveServiceConfig,
            >,
        >,
        control_channel: ControlChannel,
        state_ctx: TransportStateContext<Arc<std::sync::Mutex<PeerConnectionBundle>>>,
    ) -> (tokio::task::JoinHandle<()>, tokio::task::JoinHandle<()>, tokio::task::JoinHandle<()>)
    {
        let (pin_compare_event_tx, pin_compare_event_rx) = mpsc::channel(64);
        let state_ctx_clone = state_ctx.clone();
        let auth_state_updater_task = tokio::spawn(async move {
            Self::run_auth_state_updater(state_ctx_clone, pin_compare_event_rx).await;
        });
        let auth_req_rx =
            control_channel.register_request_handler(ControlRequestType::Authentication);
        let (auth_forwarder_tx, auth_forwarder_rx) = mpsc::channel(64);
        let auth_request_forwarder_task = tokio::spawn(async move {
            Self::authentication_request_forwarder(auth_req_rx, auth_forwarder_rx).await;
        });

        let main_task = tokio::spawn(async move {
            while let Some(req) = client_session_req_rx.recv().await {
                if let ControlRequest::ClientSession { sequence_id, request } = req {
                    match request {
                        ClientSessionRequestPayload::OpenSession {
                            service_id,
                            client_session_id,
                            session_metadata,
                            ..
                        } => {
                            log::info!("Received OpenSession request for service {service_id:?}");
                            let config_opt =
                                active_service_configs.borrow().get(&service_id).cloned();
                            let mut auth_result = None;
                            let mut policy_failed = false;

                            if let Some(config) = config_opt.as_ref() {
                                // Check if current security context already satisfies auth policy.
                                let current_security_context =
                                    state_ctx.state_sender.borrow().security_context();
                                if current_security_context
                                    .satisfies_policy(&config.authorization_policy)
                                {
                                    auth_result = Some(SessionAuthenticationResult::Authenticated);
                                } else {
                                    // TODO: we now blindly doing pin comparison, in the future
                                    // we need to check the requried flows.
                                    // Policy not satisfied, determine required post-handshake flows
                                    let flows = current_security_context
                                        .required_post_handshake_flows_for_policy(
                                            &config.authorization_policy,
                                        );

                                    if flows.is_empty() {
                                        log::warn!(
                                            "No post-handshake flows available to satisfy policy"
                                        );
                                        policy_failed = true;
                                    } else {
                                        match Self::perform_pin_code_compare(
                                            &state_ctx,
                                            &auth_forwarder_tx,
                                            &control_channel,
                                            &pin_compare_event_tx,
                                            config,
                                        )
                                        .await
                                        {
                                            Ok(res) => auth_result = Some(res),
                                            Err(e) => {
                                                log::warn!("PIN code comparison failed: {e:?}");
                                                policy_failed = true;
                                            }
                                        }
                                    }
                                }
                            } else {
                                log::warn!(
                                    "Service config not found for service_id: {service_id:?}"
                                );
                                policy_failed = true;
                            }

                            if policy_failed {
                                log::warn!("OpenSession rejected due to failed policy evaluation");
                                state_ctx.modify_transport_state(|state| {
                                    *state = ServerTransportState::Disconnected;
                                });
                                Self::send_error_response_frame(
                                    &control_channel,
                                    sequence_id,
                                    ErrorCode::NotAllowed,
                                )
                                .await;
                                continue;
                            }

                            let (client_session_event_tx, client_session_event_rx) =
                                tokio::sync::mpsc::channel(64);
                            {
                                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                                #[allow(clippy::unwrap_used)]
                                let mut sessions = active_sessions.lock().unwrap();
                                let _ = sessions.insert(
                                    client_session_id.clone(),
                                    ActiveSession { sender: client_session_event_tx },
                                );
                            }
                            // SAFETY: Guaranteed to be Some due to policy check above.
                            #[allow(clippy::expect_used)]
                            let visibility_scope = config_opt
                                .as_ref()
                                .expect("ActiveServiceConfig must be Some if policy did not fail")
                                .visibility_scope;
                            // TODO: Get device info from the BroadcastInfoRequest.
                            let dummy_device = DeviceInfo::new(
                                rand::random(),
                                "Remote Client".to_string(),
                                false,
                                None,
                                unified_protocol_common::DeviceType::Phone,
                                visibility_scope,
                            );
                            let server_session = ServerSessionImpl::new(
                                client_session_id,
                                client_session_event_rx,
                                visibility_scope,
                                dummy_device,
                            );
                            let unsecured_metadata =
                                if let Some(SessionAuthenticationResult::PinCodeCompareRequired {
                                    peer_unsecured_metadata,
                                    ..
                                }) = &auth_result
                                {
                                    if peer_unsecured_metadata.is_empty() {
                                        None
                                    } else {
                                        Some(peer_unsecured_metadata.clone().into_bytes())
                                    }
                                } else if session_metadata.is_empty() {
                                    None
                                } else {
                                    Some(session_metadata.into_bytes())
                                };
                            if let Err(e) = incoming_server_session_tx
                                .send(IncomingServerSession {
                                    service_id,
                                    session: Box::new(server_session),
                                    unsecured_metadata,
                                    // SAFETY: If we didn't fail policy, auth_result is guaranteed to be Some
                                    #[allow(clippy::expect_used)]
                                    auth_result: auth_result
                                        .expect("auth_result must be Some if policy did not fail"),
                                    device_unique_id: device_unique_id.clone(),
                                })
                                .await
                            {
                                log::error!("Failed to send incoming server session: {e}");
                                Self::send_error_response_frame(
                                    &control_channel,
                                    sequence_id,
                                    ErrorCode::Unspecified,
                                )
                                .await;
                            } else {
                                Self::send_success_response_frame(
                                    &control_channel,
                                    sequence_id,
                                    ClientSessionResponsePayload::OpenSession {
                                        session_metadata: "".to_string(),
                                    },
                                )
                                .await;
                            }
                        }
                        ClientSessionRequestPayload::CloseSession { client_session_id } => {
                            let (active_conn_opt, is_last_session) = {
                                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                                #[allow(clippy::unwrap_used)]
                                let mut sessions = active_sessions.lock().unwrap();
                                let removed = sessions.remove(&client_session_id);

                                if let Some(session) = removed {
                                    drop(session); // Drop the sender so user's recv() unblocks

                                    let active_conn =
                                        state_ctx.state_sender.borrow().connection().and_then(
                                            |bundle| {
                                                // SAFETY: A poisoned lock is a panic condition.
                                                #[allow(clippy::unwrap_used)]
                                                bundle.lock().unwrap().active_connection()
                                            },
                                        );

                                    let is_empty = sessions.is_empty();
                                    if is_empty {
                                        log::info!(
                                            "All server client sessions closed. Transitioning ServerTransportState to Disconnected."
                                        );
                                        state_ctx.modify_transport_state(|state| {
                                            *state = ServerTransportState::Disconnected;
                                        });
                                    }
                                    (Some(active_conn), is_empty)
                                } else {
                                    (None, false)
                                }
                            }; // active_sessions lock is released here!

                            if let Some(active_conn) = active_conn_opt {
                                let success_response = ControlResponse::ClientSession(
                                    ClientSessionResponsePayload::CloseSession,
                                );
                                let mut frame = ControlFrame::from(success_response);
                                frame.set_sequence_id(sequence_id);

                                if let Some(conn) = &active_conn {
                                    log::info!(
                                        "Sending CloseSession response frame directly via active peer connection for session {client_session_id:?}"
                                    );
                                    let bytes = frame.serialize().unwrap_or_default();
                                    if let Err(e) = conn.send_control_message(&bytes).await {
                                        log::error!(
                                            "Failed to send CloseSession success response directly: {e:?}"
                                        );
                                    }
                                } else {
                                    log::error!(
                                        "Cannot send CloseSession response frame - no active server connection found for session {client_session_id:?}"
                                    );
                                }

                                if is_last_session {
                                    if let Some(conn) = active_conn {
                                        let _join_handle = tokio::spawn(async move {
                                            tokio::time::sleep(Duration::from_secs(5)).await;
                                            drop(conn);
                                        });
                                    }
                                }
                            } else {
                                log::warn!(
                                    "CloseSession rejected: session ID {client_session_id:?} not found"
                                );
                                Self::send_error_response_frame(
                                    &control_channel,
                                    sequence_id,
                                    ErrorCode::InvalidRequest,
                                )
                                .await;
                            }
                        }
                    }
                }
            }
        });

        (main_task, auth_state_updater_task, auth_request_forwarder_task)
    }

    async fn perform_pin_code_compare(
        state_ctx: &TransportStateContext<Arc<std::sync::Mutex<PeerConnectionBundle>>>,
        auth_forwarder_tx: &mpsc::Sender<mpsc::Sender<ControlRequest>>,
        control_channel: &ControlChannel,
        pin_compare_event_tx: &mpsc::Sender<super::auth::PinCompareResponderEvent>,
        config: &ActiveServiceConfig,
    ) -> Result<SessionAuthenticationResult, TransportError> {
        if state_ctx.state_sender.borrow().pin_compare_ongoing() {
            // This should never happen because the client waiting for the pin comparison
            // will be blocked at the client side.
            log::info!("PIN comparison already in progress.");
            Err(TransportError::InternalError("PIN comparison already in progress".to_string()))
        } else {
            state_ctx.modify_transport_state(|s| {
                s.start_pin_compare();
            });

            let (tx, req_rx) = mpsc::channel(64);
            // Send the tx to the authentication dispatcher task.
            auth_forwarder_tx.send(tx).await.map_err(|e| {
                TransportError::InternalError(format!(
                    "Failed to send authentication request forwarder: {e}"
                ))
            })?;

            let pin_compare_responder = PinCodeCompareResponder::new(
                req_rx,
                state_ctx.state_sender.subscribe(),
                control_channel.clone(),
                pin_compare_event_tx.clone(),
                config.unsecured_metadata.clone(),
            );
            let (pin_code, peer_unsecured_metadata) =
                super::wait_for_pin(&state_ctx.state_sender, Duration::from_secs(10)).await?;

            Ok(SessionAuthenticationResult::PinCodeCompareRequired {
                pin_code,
                peer_unsecured_metadata,
                pin_code_comparer: Box::new(pin_compare_responder),
            })
        }
    }

    async fn send_error_response_frame(
        control_channel: &ControlChannel,
        sequence_id: i64,
        error_code: ErrorCode,
    ) {
        let error_response = ControlResponse::Error(ErrorResponsePayload { error_code });
        let mut frame = ControlFrame::from(error_response);
        frame.set_sequence_id(sequence_id);
        if let Err(e) = control_channel.send_frame(frame).await {
            log::error!("Failed to send error response frame: {e}");
        }
    }

    async fn send_success_response_frame(
        control_channel: &ControlChannel,
        sequence_id: i64,
        payload: ClientSessionResponsePayload,
    ) {
        let success_response = ControlResponse::ClientSession(payload);
        let mut frame = ControlFrame::from(success_response);
        frame.set_sequence_id(sequence_id);
        if let Err(e) = control_channel.send_frame(frame).await {
            log::error!("Failed to send success response frame: {e}");
        }
    }

    fn spawn_inbound_request_dispatcher_task(
        mut inbound_request_rx: mpsc::Receiver<(
            http3::HttpRequest,
            Box<dyn http3::v2::HttpResponder>,
        )>,
        active_sessions_http: Arc<Mutex<HashMap<ClientSessionId, ActiveSession>>>,
        state_tx: watch::Sender<ServerTransportState>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            while let Some((request, responder)) = inbound_request_rx.recv().await {
                let is_authenticated =
                    matches!(*state_tx.borrow(), ServerTransportState::Authenticated { .. });
                if !is_authenticated {
                    log::error!(
                        "Received HTTP request but server transport is not authenticated: {:?}",
                        *state_tx.borrow()
                    );
                    let unauthorized_response = http3::HttpResponse {
                        status: 401,
                        headers: http3::Headers::new(),
                        body: None,
                    };
                    let responder_lock = AsyncMutex::new(Some(responder));
                    let mut responder_inner = responder_lock.lock().await;
                    if let Some(r) = responder_inner.take() {
                        if let Err(e) = r.respond(unauthorized_response).await {
                            log::error!("Failed to send unauthorized response: {e}");
                        }
                    }
                    continue;
                }

                match super::utils::convert_http3_request(request) {
                    Ok((client_session_id, api_request)) => {
                        let client_session_id_str = client_session_id.0.clone();
                        let tx_opt = {
                            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                            #[allow(clippy::unwrap_used)]
                            let sessions = active_sessions_http.lock().unwrap();
                            sessions.get(&client_session_id).map(|s| s.sender.clone())
                        };

                        if let Some(tx) = tx_opt {
                            let handler = HttpRequestHandlerImpl::new(api_request, responder);
                            if let Err(e) =
                                tx.send(ServerSideClientSessionEvent::Http(Box::new(handler))).await
                            {
                                log::error!("Failed to route HTTP request: {e}");
                            }
                        } else {
                            log::error!("Received HTTP request for unknown client session: {client_session_id_str}");
                            let not_found_response = http3::HttpResponse {
                                status: 404,
                                headers: http3::Headers::new(),
                                body: None,
                            };
                            let responder_lock = AsyncMutex::new(Some(responder));
                            let mut responder_inner = responder_lock.lock().await;
                            if let Some(r) = responder_inner.take() {
                                if let Err(e) = r.respond(not_found_response).await {
                                    log::error!("Failed to send not found response: {e}");
                                }
                            }
                        }
                    }
                    Err(e) => {
                        log::error!("Failed to convert inbound HTTP request: {e:?}");
                        let bad_request_response = http3::HttpResponse {
                            status: 400,
                            headers: http3::Headers::new(),
                            body: None,
                        };
                        let responder_lock = AsyncMutex::new(Some(responder));
                        let mut responder_inner = responder_lock.lock().await;
                        if let Some(r) = responder_inner.take() {
                            if let Err(e) = r.respond(bad_request_response).await {
                                log::error!("Failed to send bad request response: {e}");
                            }
                        }
                    }
                }
            }
        })
    }

    #[cfg(test)]
    pub(crate) fn test_inbound_control_frame_tx(&self) -> &mpsc::Sender<ControlFrame> {
        &self.inbound_control_frame_tx
    }

    #[cfg(test)]
    pub(crate) fn test_inbound_request_tx(
        &self,
    ) -> &mpsc::Sender<(http3::HttpRequest, Box<dyn http3::v2::HttpResponder>)> {
        &self.inbound_request_tx
    }

    #[cfg(test)]
    pub(crate) fn test_control_channel(&self) -> &ControlChannel {
        &self.control_channel
    }

    #[cfg(test)]
    pub(crate) fn test_set_authenticated(&self) {
        self.state_ctx.modify_transport_state(|state| {
            let bundle = Arc::new(std::sync::Mutex::new(Vec::new()));
            *state = ServerTransportState::Authenticated {
                connection: bundle,
                security_context: crate::session::transport::auth::SecurityContext {
                    pin_code_compared: true,
                },
                supplementary_pairing: None,
            };
        });
    }

    #[cfg(test)]
    pub(crate) fn test_transport_state_rx(&self) -> watch::Receiver<ServerTransportState> {
        self.state_ctx.state_sender.subscribe()
    }
}

#[async_trait]
impl ServerPeerTransport for PeerTransportServerImpl {
    /// Returns the unique ID of the connected peer.
    fn device_unique_id(&self) -> DeviceUniqueId {
        self.device_unique_id.clone()
    }

    async fn update_with_new_peer_connection(
        &self,
        mut peer_connection: PeerConnectionWrapper,
        tls_security_context: Option<TlsSecurityContext>,
    ) -> Result<(), TransportError> {
        // Spawn background tasks to forward all early-buffered and future control frames
        // These tasks will automatically exit when the peer connection is dropped.
        if let Some(mut rx) = peer_connection.take_inbound_control_frame_rx() {
            let tx = self.inbound_control_frame_tx.clone();
            std::mem::drop(tokio::spawn(async move {
                while let Some(frame) = rx.recv().await {
                    if tx.send(frame).await.is_err() {
                        break;
                    }
                }
            }));
        }
        if let Some(mut rx) = peer_connection.take_inbound_request_rx() {
            let tx = self.inbound_request_tx.clone();
            std::mem::drop(tokio::spawn(async move {
                while let Some(req) = rx.recv().await {
                    if tx.send(req).await.is_err() {
                        break;
                    }
                }
            }));
        }

        self.state_ctx.modify_transport_state(|state| {
            match state {
                // Only on the first connection do we use tls_security_context to initialize the state.
                ServerTransportState::Disconnected => {
                    let bundle = Arc::new(std::sync::Mutex::new(vec![peer_connection]));
                    *state = match tls_security_context {
                        Some(ctx) => ServerTransportState::Authenticated {
                            connection: bundle,
                            security_context: ctx.into(),
                            supplementary_pairing: None,
                        },
                        None => ServerTransportState::Unauthenticated { connection: bundle },
                    };
                }
                // For subsequent connections (e.g., migrations), we ignore the TLS handshake
                // context and rely entirely on the post-handshake process for authentication.
                // TODO: we should check that the TLS secure context of subsequent connections is
                // not None. Otherwise, drop the whole connection.
                ServerTransportState::Unauthenticated { connection: bundle }
                | ServerTransportState::WaitingUserAccept { connection: bundle, .. }
                | ServerTransportState::Authenticated { connection: bundle, .. } => {
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::unwrap_used)]
                    let mut lock = bundle.lock().unwrap();
                    lock.retain(|c| !c.event_loop_task.is_finished());
                    lock.push(peer_connection);
                }
            }
        });

        Ok(())
    }

    /// Yields the migration responder required for managing L2 medium upgrades.
    #[allow(clippy::unwrap_used)]
    fn take_migration_responder(
        &self,
    ) -> Option<Box<dyn crate::session::data_link::MediumMigrationResponder>> {
        if let Some(channel) = self.migration_control_channel.lock().unwrap().take() {
            if let Some(status_rx) = self.readiness_receiver.lock().unwrap().take() {
                return Some(Box::new(
                    crate::session::transport::control::ControlChannelMigrationResponder::new(
                        channel, status_rx,
                    ),
                ));
            }
        }
        None
    }

    fn take_incoming_server_session_rx(&self) -> Option<mpsc::Receiver<IncomingServerSession>> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        self.incoming_server_session_rx.lock().unwrap().take()
    }

    fn has_active_peer_connection(&self) -> bool {
        if let Some(connections) = self.state_ctx.state_sender.borrow().connection() {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let lock = connections.lock().unwrap();
            lock.active_connection().is_some()
        } else {
            false
        }
    }

    /// Returns the device information of the connected peer.
    fn device_info(&self) -> &DeviceInfo {
        todo!()
    }

    /// Callback invoked when the local user confirms PIN code verification.
    /// Coordinates the two-sided asynchronous pairing handshake over the network.
    async fn on_pin_compare_accepted(&self) -> Result<(), TransportError> {
        log::info!("on_pin_compare_accepted");
        let sequence_id =
            self.state_ctx.state_sender.borrow().pin_compare_sequence_id().ok_or_else(|| {
                TransportError::InternalError("No ongoing pin comparison sequence id".into())
            })?;

        if let Err(e) = super::auth::pin_code_compare::send_finish_pin_compare(
            &self.control_channel,
            sequence_id,
            true,
        )
        .await
        {
            // Disconnect if we fail to send finish pin compare.
            self.state_ctx.modify_transport_state(|state| {
                *state = ServerTransportState::Disconnected;
            });
            log::error!("Failed to send finish pin compare: {e}");
            return Err(e);
        }

        self.state_ctx.modify_transport_state(|state| state.accept_pin_compare());

        super::wait_for_pairing_complete(&self.state_ctx.state_sender).await
    }

    /// Callback invoked when the local user rejects PIN code verification.
    async fn on_pin_compare_rejected(&self) {
        log::info!("responder: on_pin_compare_rejected");
        let sequence_id_opt = self.state_ctx.state_sender.borrow().pin_compare_sequence_id();
        if let Some(sequence_id) = sequence_id_opt {
            let _ = super::auth::pin_code_compare::send_finish_pin_compare(
                &self.control_channel,
                sequence_id,
                false,
            )
            .await;
        }
        self.state_ctx.modify_transport_state(|state| {
            *state = ServerTransportState::Disconnected;
        });
    }
}
#[cfg(test)]
impl PeerTransportServerImpl {
    pub(crate) async fn test_set_waiting_user_accept(
        &self,
        pin_code: String,
        pin_compare_seq_id: i64,
    ) {
        self.state_ctx.modify_transport_state(|state| {
            if let ServerTransportState::Unauthenticated { connection } = state {
                *state = ServerTransportState::WaitingUserAccept {
                    connection: connection.clone(),
                    local_accepted: false,
                    peer_accepted: false,
                    pin_code: Some(pin_code),
                    unsecured_metadata: String::new(),
                    pin_compare_sequence_id: Some(pin_compare_seq_id),
                };
            }
        });
    }
}
