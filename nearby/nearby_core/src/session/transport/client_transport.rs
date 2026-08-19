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

#![allow(dead_code)]

use super::auth::{PinCodeCompareInitiator, PinCompareInitiatorEvent, PostHandshakeFlow};
use super::{
    utils, ClientPeerTransport, SecurityContext, SessionAuthenticationResult,
    SupplementaryPairingState, TransportError, TransportFactory, TransportReadiness,
    TransportStateContext,
};
use crate::api::OptimizationProfile as ApiOptProfile;
use crate::api::{ClientSessionId, DeviceToDeviceError, ServiceId as ServiceIdV2, SessionConfig};
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::session::data_link::ConnectionConstraints;
use crate::session::data_link::{ClientSocket, ConnectionPath, SessionActivityState};
use crate::session::transport::control::requests::{
    ClientSessionRequestPayload, ControlRequest, DeviceInfoPayload, DeviceInfoRequestPayload,
    OptimizationProfile as ReqOptProfile, Platform as ReqPlatform, SessionType as ReqSessionType,
};
use crate::session::transport::control::responses::ControlResponse;
use crate::session::transport::control::{
    AuthenticationRequestPayload, AuthenticationResponsePayload, ClientSessionResponsePayload,
    ControlChannel, ControlRequestType,
};
use crate::session::transport::TlsSecurityContext;
use async_trait::async_trait;
use crypto_provider::CryptoProvider;
use crypto_provider_default::CryptoProviderImpl;
use http3::v2::{new_client_with_packet_io, new_client_with_socket, Http3Client, Http3ClientEvent};
use identity_manager::{api::Authentication, types::CredentialDomain};
use protobuf::{Message, Parse, Serialize};
use rand::Rng;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::watch;
use tokio::sync::Mutex as AsyncMutex;
use unified_protocol_common::{AuthMode, DeviceType, SubjectPublicKeyInfo};
use up_wire_proto::proto::ControlFrame;

/// A RAII wrapper that binds a transport client (e.g. Http3Client, maybe CoAP client in the future)
/// to the ClientSideLinkUpdate of the socket from which it was created.
/// When all Arcs referring to this wrapper are dropped, it automatically reports Inactive
/// through the update so DataLink can close the socket.
pub(in crate::session) struct TransportClientWrapper {
    /// The client side link handle for reporting activity updates.
    client_link_update: ConnectionPath,
    /// The HTTP/3 client handle used for data transmission.
    client: Arc<dyn http3::v2::Http3Client>,
    /// Task handle for the event loop.
    event_loop_task: tokio::task::JoinHandle<()>,
    /// Task handle for the outbound control frame dispatcher.
    outbound_task: tokio::task::JoinHandle<()>,
    /// The control channel specified for this Http3Client.
    /// Sometimes control frames like the CloseSession request and response need to be wired via the
    /// specified http3 client, instead of the multiplexed ControlChannel.
    control_channel: ControlChannel,
    /// Receives inbound control frames from the client's background event loop.
    /// Extracted during setup for the handshake, then forwarded to the main control channel.
    inbound_control_frame_rx: Option<mpsc::Receiver<ControlFrame>>,
}

impl TransportClientWrapper {
    pub(in crate::session) fn client(&self) -> &Arc<dyn http3::v2::Http3Client> {
        &self.client
    }

    pub(in crate::session) fn connection_id(&self) -> crate::session::data_link::ConnectionId {
        self.client_link_update.connection_id
    }

    pub(in crate::session) fn control_channel(&self) -> &ControlChannel {
        &self.control_channel
    }

    pub(in crate::session) fn new(
        client_link: ConnectionPath,
        client: Box<dyn http3::v2::Http3Client>,
    ) -> Self {
        client_link.update_session_state(SessionActivityState::Active);

        let client_arc: Arc<dyn http3::v2::Http3Client> = Arc::from(client);
        let client_clone = client_arc.clone();

        let (inbound_control_frame_tx, inbound_control_frame_rx) = tokio::sync::mpsc::channel(64);
        let (forward_control_frame_tx, forward_control_frame_rx) = tokio::sync::mpsc::channel(64);
        let (outbound_control_frame_tx, mut outbound_control_frame_rx) =
            tokio::sync::mpsc::channel(64);

        let control_channel =
            ControlChannel::new(outbound_control_frame_tx, inbound_control_frame_rx);

        let client_for_outbound = client_arc.clone();
        let outbound_task = tokio::spawn(async move {
            while let Some(frame) = outbound_control_frame_rx.recv().await {
                let bytes = frame.serialize().unwrap_or_default();
                if let Err(e) = client_for_outbound.send_control_message(&bytes).await {
                    log::error!("TransportClientWrapper: Failed to send outbound frame: {e:?}");
                }
            }
        });

        let event_loop_task = tokio::spawn(async move {
            loop {
                let event = client_clone.next_event().await;
                match event {
                    Some(Http3ClientEvent::OnControlMessageReceived(bytes)) => {
                        match ControlFrame::parse(&bytes) {
                            Ok(frame) => {
                                log::info!(
                                    "TransportClientWrapper: Parsed ControlFrame: seq_id={}",
                                    frame.sequence_id()
                                );
                                let _ = inbound_control_frame_tx.send(frame.clone()).await;
                                let _ = forward_control_frame_tx.send(frame).await;
                            }
                            Err(e) => {
                                log::error!(
                                    "TransportClientWrapper: Failed to parse ControlFrame: {e:?}"
                                );
                            }
                        }
                    }
                    Some(Http3ClientEvent::OnDisconnected { .. }) | None => {
                        log::info!("TransportClientWrapper event loop: disconnected");
                        break;
                    }
                }
            }
        });

        // TODO: spawn heartbeat task for reporting broken state

        Self {
            client_link_update: client_link,
            client: client_arc,
            event_loop_task,
            outbound_task,
            control_channel,
            inbound_control_frame_rx: Some(forward_control_frame_rx),
        }
    }

    pub(in crate::session) fn take_inbound_control_frame_rx(
        &mut self,
    ) -> Option<mpsc::Receiver<ControlFrame>> {
        self.inbound_control_frame_rx.take()
    }
}

impl Drop for TransportClientWrapper {
    fn drop(&mut self) {
        log::info!("TransportClientWrapper dropped, closing http3 client");
        self.event_loop_task.abort();
        self.outbound_task.abort();
        let client = self.client.clone();
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            let _ = client.close(Some(b"This client is no longer used.")).await;
        });
        self.client_link_update.update_session_state(SessionActivityState::Inactive);
    }
}

impl std::fmt::Debug for TransportClientWrapper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransportClientWrapper").finish_non_exhaustive()
    }
}

/// Represents the currently active transport client (Http3) wrapped in an `Arc`.
///
/// # Lifecycle and Ownership
/// - `PeerTransportClientImpl` holds the current `ActiveClient`.
/// - When a `ClientSession` initiates a request (via `send_request`), it clones the `ActiveClient`
///   (and thus the underlying `Arc<TransportClientWrapper<...>>`) to keep the client alive for the
///   duration of the async request.
/// - If `PeerTransportClientImpl` switches to a new socket (e.g., during a medium migration), its
///   `active_client` field is updated to a new `ActiveClient`, dropping its strong reference to
///   the old `TransportClientWrapper`.
/// - Existing `send_request` calls will continue using their cloned `Arc`s of the old client without
///   interruption. Once the last ongoing request completes and drops its `Arc`, the old
///   `TransportClientWrapper` is deallocated, triggering its `Drop` implementation to report
///   `SessionActivityState::Inactive` to the DataLink layer so the old socket can be safely closed.
pub(in crate::session) type ActiveClient = Option<Arc<TransportClientWrapper>>;

/// Represents the unified transport and authentication state for a client transport.
pub(in crate::session) type ClientTransportState = super::TransportState<ActiveClient>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct PeerIdentityInfo {
    handle: IdentityHandle,
    expected_public_key: Option<SubjectPublicKeyInfo>,
}

/// Implementation of the client peer transport layer.
pub(in crate::session) struct PeerTransportClientImpl {
    /// The unique ID of the connected peer device.
    device_unique_id: DeviceUniqueId,
    /// The local session ID used to identify this client to the peer.
    local_session_id: Vec<u8>,
    /// Authenticator for TLS handshake.
    identity_authenticator: Arc<dyn Authentication>,
    /// The expected peer identity if we are using TLS authentication.
    peer_identity: Mutex<Option<PeerIdentityInfo>>,

    /// Wrapper context for state sender, readiness sender, and cleanup trigger sender.
    state_ctx: TransportStateContext<ActiveClient>,
    /// The control channel used for L4 management.
    control_channel: ControlChannel,
    /// The control channel used for migration signaling.
    migration_control_channel: std::sync::Mutex<Option<ControlChannel>>,
    /// Sender to pass incoming control frames to the control channel dispatcher.
    inbound_control_frame_tx: mpsc::Sender<ControlFrame>,
    /// Sender to pass pin compare events to the authentication state updater.
    pin_compare_event_tx: mpsc::Sender<PinCompareInitiatorEvent>,
    /// Receiver for monitoring transport readiness changes before it is handed over to the migration initiator.
    readiness_receiver: std::sync::Mutex<Option<watch::Receiver<TransportReadiness>>>,
    /// Background task for dispatching outbound control frames.
    outbound_control_frame_dispatcher_task: tokio::task::JoinHandle<()>,
    /// Background task for running the authentication state updater.
    auth_state_updater_task: tokio::task::JoinHandle<()>,
}

impl Drop for PeerTransportClientImpl {
    fn drop(&mut self) {
        self.outbound_control_frame_dispatcher_task.abort();
        self.auth_state_updater_task.abort();
    }
}

impl PeerTransportClientImpl {
    /// Constructs a new `PeerTransportClientImpl` initializing its internal state and control channels.
    pub(in crate::session) fn new(
        device_unique_id: DeviceUniqueId,
        local_session_id: Vec<u8>,
        cleanup_tx: tokio::sync::mpsc::Sender<()>,
        identity_authenticator: Arc<dyn Authentication>,
    ) -> Self {
        let (tx, rx) = tokio::sync::watch::channel(TransportReadiness::NotReady);
        let (state_tx, _state_rx) = tokio::sync::watch::channel(ClientTransportState::Disconnected);
        let state_ctx = TransportStateContext::new(state_tx, tx, cleanup_tx);

        let (outbound_control_frame_tx, outbound_control_frame_rx) = tokio::sync::mpsc::channel(64);
        let (inbound_control_frame_tx, inbound_control_frame_rx) = tokio::sync::mpsc::channel(64);

        let control_channel =
            ControlChannel::new(outbound_control_frame_tx, inbound_control_frame_rx);
        let migration_control_channel = control_channel.clone();

        let state_tx_clone = state_ctx.state_sender.clone();
        let outbound_control_frame_dispatcher_task = Self::spawn_outbound_control_frame_dispatcher(
            outbound_control_frame_rx,
            state_tx_clone,
        );

        let (pin_compare_event_tx, pin_compare_event_rx) = mpsc::channel(64);
        let state_ctx_clone = state_ctx.clone();
        let auth_state_updater_task = tokio::spawn(async move {
            Self::run_auth_state_updater(state_ctx_clone, pin_compare_event_rx).await;
        });

        Self {
            device_unique_id,
            local_session_id,
            identity_authenticator,
            peer_identity: Mutex::new(None),
            state_ctx,
            control_channel,
            migration_control_channel: std::sync::Mutex::new(Some(migration_control_channel)),
            inbound_control_frame_tx,
            pin_compare_event_tx,
            readiness_receiver: std::sync::Mutex::new(Some(rx)),
            outbound_control_frame_dispatcher_task,
            auth_state_updater_task,
        }
    }

    fn spawn_outbound_control_frame_dispatcher(
        mut outbound_control_frame_rx: mpsc::Receiver<ControlFrame>,
        state_tx: watch::Sender<ClientTransportState>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(frame) = outbound_control_frame_rx.recv().await {
                let bytes = frame.serialize().unwrap_or_default();
                let client_opt = {
                    let state = state_tx.borrow();
                    if let Some(Some(conn)) = state.connection() {
                        Some(conn.client().clone())
                    } else {
                        None
                    }
                };

                if let Some(client) = client_opt {
                    if let Err(e) = client.send_control_message(&bytes).await {
                        log::error!("Failed to send control message: {e:?}");
                    }
                } else {
                    log::error!("Dropped control message - no active client: {frame:?}");
                }
            }
        })
    }

    async fn run_auth_state_updater(
        state_ctx: TransportStateContext<ActiveClient>,
        mut event_rx: mpsc::Receiver<PinCompareInitiatorEvent>,
    ) {
        log::info!("Client Auth Updater started");
        while let Some(event) = event_rx.recv().await {
            log::info!("Client Auth Updater: received event {event:?}");
            match event {
                PinCompareInitiatorEvent::FinishPinCompareReceived { sequence_id: _, approved } => {
                    state_ctx.modify_transport_state(|state| {
                        if approved {
                            log::info!("Client Auth Updater: peer_accepted");
                            state.peer_accepted();
                        } else {
                            log::info!("Client Auth Updater: peer_rejected");
                            state.peer_rejected();
                        }
                    });
                }
                PinCompareInitiatorEvent::ProtocolError => {
                    log::warn!("Client Auth Updater: Protocol error. Disconnecting.");
                    state_ctx.modify_transport_state(|state| {
                        *state = ClientTransportState::Disconnected;
                    });
                }
            }
        }
    }

    async fn setup_http3_client_with_tls(
        &self,
        socket: ClientSocket,
    ) -> Result<(Box<dyn http3::v2::Http3Client>, Option<TlsSecurityContext>), TransportError> {
        let http3_client: Box<dyn http3::v2::Http3Client> = match socket {
            ClientSocket::Udp(udp_socket) => {
                new_client_with_socket(udp_socket.socket, http3::AuthMode::Unauthenticated)
                    .map_err(|e| TransportError::TransportUnavailable(e.to_string()))?
            }
            ClientSocket::Custom(physical_socket) => {
                let reader = physical_socket.reader();
                let writer = physical_socket.writer();

                // Assign fake ip addresses for QUIC connection. The value of those ips are not
                // important, because in custom socket case, we don't really send those ips via
                // the underlying medium.
                let peer_addr = super::utils::generate_ula_socket_addr();
                let local_addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);
                let (packet_sender, packet_receiver) =
                    super::stream_packet_io::new(reader, writer, peer_addr);

                new_client_with_packet_io(
                    Box::new(packet_sender),
                    Box::new(packet_receiver),
                    local_addr,
                    peer_addr,
                    http3::AuthMode::Unauthenticated,
                )
                .map_err(|e| TransportError::TransportUnavailable(e.to_string()))?
            }
        };
        let _auth_status = http3_client
            .connect()
            .await
            .map_err(|e| TransportError::TransportUnavailable(e.to_string()))?;
        // TODO: return actual SecurityContext from http3_client TLS handshake if authenticated
        let tls_security_context = Some(super::auth::TlsSecurityContext {});
        Ok((http3_client, tls_security_context))
    }

    async fn perform_pin_code_compare(
        &self,
        state: &ClientTransportState,
        session_config: &SessionConfig,
    ) -> Result<SessionAuthenticationResult, TransportError> {
        // Step 5: Atomic check for ongoing PIN pairing and generation of new pairing!
        let mut was_initiator = false;
        self.state_ctx.modify_transport_state(|s| {
            if !s.pin_compare_ongoing() {
                s.start_pin_compare();
                was_initiator = true;
            }
        });
        if !was_initiator {
            // Wait for pairing to complete
            super::wait_for_pairing_complete(&self.state_ctx.state_sender).await?;
            Ok(SessionAuthenticationResult::Authenticated)
        } else {
            // If we are here, we are the initiator, proceed to generate PIN code.
            let connection = state.connection().flatten();
            let seq_id = rand::random::<i64>() | 1;

            let mut pin_compare_initiator = PinCodeCompareInitiator::new(
                seq_id,
                self.control_channel.clone(),
                self.pin_compare_event_tx.clone(),
            );
            let pin_res = pin_compare_initiator
                .client_pin_generation::<CryptoProviderImpl>(
                    connection,
                    self.control_channel.clone(),
                    seq_id,
                    session_config.unsecured_metadata(),
                )
                .await;

            match pin_res {
                Ok((pin_code, peer_unsecured_metadata)) => {
                    // Update the state with the generated PIN and peer's unsecured_metadata
                    self.state_ctx.modify_transport_state(|s| {
                        s.pin_code_generated(
                            pin_code.clone(),
                            peer_unsecured_metadata.clone(),
                            seq_id,
                        )
                    });
                    Ok(SessionAuthenticationResult::PinCodeCompareRequired {
                        pin_code,
                        peer_unsecured_metadata,
                        pin_code_comparer: Box::new(pin_compare_initiator),
                    })
                }
                Err(e) => {
                    log::error!("Error during PIN generation: {e:?}");
                    self.state_ctx.modify_transport_state(|s| {
                        *s = ClientTransportState::Disconnected;
                    });
                    Err(e)
                }
            }
        }
    }
}
struct ResponseListenerGuard<'a> {
    control_channel: &'a ControlChannel,
    seq_id: i64,
    active: bool,
}

impl<'a> ResponseListenerGuard<'a> {
    fn new(control_channel: &'a ControlChannel, seq_id: i64) -> Self {
        Self { control_channel, seq_id, active: true }
    }
    fn defuse(&mut self) {
        self.active = false;
    }
}

impl<'a> Drop for ResponseListenerGuard<'a> {
    fn drop(&mut self) {
        if self.active {
            self.control_channel.remove_response_listener(self.seq_id);
        }
    }
}

#[async_trait]
impl ClientPeerTransport for PeerTransportClientImpl {
    fn take_active_client_and_disconnect(&self) -> Option<Arc<TransportClientWrapper>> {
        let mut client_opt = None;
        self.state_ctx.modify_transport_state(|state| {
            if let ClientTransportState::Authenticated { connection, .. } = state {
                client_opt = connection.take();
            }
            *state = ClientTransportState::Disconnected;
        });
        client_opt
    }

    /// Returns the unique ID of the connected peer device.
    fn device_unique_id(&self) -> DeviceUniqueId {
        self.device_unique_id.clone()
    }

    async fn create_and_authenticate_client_session(
        &self,
        client_session_id: ClientSessionId,
        service_id: ServiceIdV2,
        connection_constraints: crate::session::data_link::ConnectionConstraints,
        session_config: SessionConfig,
    ) -> Result<SessionAuthenticationResult, TransportError> {
        // Step 1: Send session create request to peer via control message
        let req = ControlRequest::ClientSession {
            sequence_id: 0,
            request: ClientSessionRequestPayload::OpenSession {
                profile_id: 0, // TODO: add profile id
                service_id,
                client_session_id: client_session_id.clone(),
                connection_constraints,
                session_metadata: String::from_utf8(
                    session_config.unsecured_metadata().unwrap_or_default().to_vec(),
                )
                .unwrap_or_default(),
            },
        };

        // Register listener and send request WITHOUT awaiting response yet
        let seq_id = rand::random::<i64>() | 1;
        let rx = self.control_channel.register_response_listener(seq_id);
        let mut guard = ResponseListenerGuard::new(&self.control_channel, seq_id);

        let mut frame = ControlFrame::try_from(req)
            .map_err(|e| TransportError::UnknownControlMessage(e.to_string()))?;
        frame.set_sequence_id(seq_id);

        log::info!("Sending OpenSession request asynchronously, seq_id={seq_id}");
        self.control_channel.send_frame(frame).await?;

        let state = self.state_ctx.state_sender.borrow().clone();
        if let ClientTransportState::Disconnected = state {
            return Err(TransportError::TransportUnavailable(
                "Transport not initialized or disconnected".into(),
            ));
        }

        // Step 2: Determine current security context
        let current_security_context = state.security_context();

        // Step 3: Check if auth policy is already satisfied
        let auth_result = if current_security_context.satisfies(&session_config) {
            SessionAuthenticationResult::Authenticated
        } else {
            // Step 4: Get list of post-handshake flows & evaluate empty case
            let flows = current_security_context.required_post_handshake_flows(&session_config);
            if flows.is_empty() {
                return Err(TransportError::AuthenticationFailed(
                    "Authentication policy not satisfied and no post-handshake flows available"
                        .into(),
                ));
            }

            // TODO: check flows to see which flow to perform, now we just hard-code PIN code compare.
            self.perform_pin_code_compare(&state, &session_config).await?
        };

        // Await the OpenSession response now!
        log::info!("Awaiting OpenSession response, seq_id={seq_id}");
        let timeout = std::time::Duration::from_secs(5);
        let resp = match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(response)) => {
                if let ControlResponse::Error(err) = &response {
                    return Err(TransportError::InternalError(format!(
                        "Control request failed with error code: {:?}",
                        err.error_code
                    )));
                }
                if response.matches_request_type(ControlRequestType::ClientSession) {
                    response
                } else {
                    return Err(TransportError::InternalError(format!(
                        "Received unexpected response type: {response:?} for OpenSession"
                    )));
                }
            }
            Ok(Err(_)) => {
                return Err(TransportError::ConnectionBroken(
                    "Control channel closed while awaiting OpenSession response".to_string(),
                ))
            }
            Err(_) => {
                return Err(TransportError::InternalError(
                    "OpenSession request timed out".to_string(),
                ));
            }
        };

        log::info!("Received OpenSession response: {resp:?}");
        guard.defuse();

        Ok(auth_result)
    }

    /// Sends the `CloseSession` control frame to the remote peer.
    ///
    /// If `active_client` (`Some(wrapper)`) is provided (taken during synchronous disconnect via
    /// `take_active_client_and_disconnect`), this method uses that wrapper to transmit the frame
    /// and await the response even after `self.inner.state` has transitioned to `Disconnected`.
    /// Otherwise, it falls back to checking `self.inner.state` for an active `Authenticated` client.
    async fn close_client_session(
        &self,
        client_session_id: ClientSessionId,
        active_client: Option<Arc<TransportClientWrapper>>,
    ) -> Result<(), TransportError> {
        let req = ControlRequest::ClientSession {
            sequence_id: 0,
            request: ClientSessionRequestPayload::CloseSession {
                client_session_id: client_session_id.clone(),
            },
        };

        if let Some(wrapper) = active_client {
            log::info!(
                "Sending CloseSession request frame directly via retained client wrapper for session {client_session_id:?}"
            );
            if let Err(e) = wrapper
                .control_channel()
                .set_request_and_await_response(None, req, std::time::Duration::from_secs(5))
                .await
            {
                log::error!("Failed to send CloseSession via retained wrapper: {e:?}");
                return Err(e);
            }
            return Ok(());
        }

        log::info!(
            "Sending CloseSession request frame directly via active peer connection for session {client_session_id:?}"
        );
        if let Err(e) = self
            .control_channel
            .set_request_and_await_response(None, req, std::time::Duration::from_secs(5))
            .await
        {
            log::error!("Failed to send CloseSession: {e:?}");
            return Err(e);
        }
        Ok(())
    }

    /// Yields the migration initiator required for managing L2 medium upgrades.
    fn take_migration_initiator(
        &self,
    ) -> Option<Box<dyn crate::session::data_link::MediumMigrationInitiator>> {
        let mut guard = self.migration_control_channel.lock().ok()?;
        let mut rx_guard = self.readiness_receiver.lock().ok()?;
        match ((*guard).as_mut(), (*rx_guard).as_mut()) {
            (Some(_), Some(_)) => {
                let channel = guard.take()?;
                let status_rx = rx_guard.take()?;
                Some(Box::new(
                    crate::session::transport::control::ControlChannelMigrationInitiator::new(
                        channel, status_rx,
                    ),
                ))
            }
            _ => None,
        }
    }

    /// Returns true if an active, connected client socket handle is available, regardless of
    /// authentication status.
    async fn active_client_available(&self) -> bool {
        let state = self.state_ctx.state_sender.borrow().clone();
        matches!(state.connection(), Some(Some(_)))
    }

    /// Replaces the active socket connection and client handle during medium migrations or bootstrap.
    #[allow(clippy::unwrap_used)]
    async fn update_with_new_socket(
        &self,
        client_link: Option<ConnectionPath>,
    ) -> Result<(), TransportError> {
        log::info!("update_with_new_socket: client_link={client_link:?}");
        if let Some(link) = client_link {
            let should_create = {
                let state = self.state_ctx.state_sender.borrow().clone();
                match state.connection() {
                    Some(Some(active)) => active.connection_id() != link.connection_id,
                    _ => true,
                }
            };
            if should_create {
                let (http3_client, tls_security_context) =
                    match self.setup_http3_client_with_tls(link.socket.clone()).await {
                        Ok((client, context)) => (client, context),
                        Err(e) => {
                            // TODO:distinguish authentication error and stream
                            //  broken error. The former means Inavtive, the later means broken.
                            link.update_session_state(SessionActivityState::Inactive);
                            return Err(e);
                        }
                    };

                // Wrap http3 client in TransportClientWrapper for easy lifecycle management.
                let mut wrapper = TransportClientWrapper::new(link.clone(), http3_client);
                let mut rx = wrapper.take_inbound_control_frame_rx().ok_or_else(|| {
                    TransportError::TransportUnavailable("No inbound control frame receiver".into())
                })?;
                if let Err(e) = send_device_info_request_and_await_response(
                    wrapper.client().as_ref(),
                    &mut rx,
                    &self.local_session_id,
                )
                .await
                {
                    log::error!("Failed to complete DeviceInfo handshake: {e:?}");
                    link.update_session_state(SessionActivityState::Inactive);
                    return Err(e);
                }
                // Forward control frames from this connection to the main inbound control frame receiver.
                let main_tx = self.inbound_control_frame_tx.clone();
                drop(tokio::spawn(async move {
                    while let Some(frame) = rx.recv().await {
                        if let Err(e) = main_tx.send(frame).await {
                            log::error!("Failed to forward control frame: {e:?}");
                        }
                    }
                }));

                let new_client = Arc::new(wrapper);
                self.state_ctx.modify_transport_state(|state| {
                    let still_should_create = match state.connection() {
                        Some(Some(active)) => active.connection_id() != link.connection_id,
                        _ => true,
                    };
                    if still_should_create {
                        match state {
                            // Only on the first connection do we use tls_security_context to initialize the state.
                            ClientTransportState::Disconnected => {
                                *state = match tls_security_context {
                                    Some(ctx) => ClientTransportState::Authenticated {
                                        connection: Some(new_client.clone()),
                                        security_context: ctx.into(),
                                        supplementary_pairing: None,
                                    },
                                    None => ClientTransportState::Unauthenticated {
                                        connection: Some(new_client.clone()),
                                    },
                                };
                            }
                            // For subsequent connections (e.g., migrations), we ignore the TLS handshake
                            // context and rely entirely on the post-handshake process for authentication.
                            ClientTransportState::Unauthenticated { connection } => {
                                *connection = Some(new_client.clone());
                            }
                            ClientTransportState::WaitingUserAccept { connection, .. } => {
                                *connection = Some(new_client.clone());
                            }
                            ClientTransportState::Authenticated { connection, .. } => {
                                *connection = Some(new_client.clone());
                            }
                        }
                        log::info!("update_with_new_socket modify_state: new_state={state:?}");
                    }
                });
            }
        } else {
            self.state_ctx.modify_transport_state(|state| {
                *state = ClientTransportState::Disconnected;
            });
        }
        Ok(())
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
                *state = ClientTransportState::Disconnected;
            });
            log::error!("Failed to send finish pin compare: {e}");
            return Err(e);
        }

        self.state_ctx.modify_transport_state(|state| state.accept_pin_compare());

        super::wait_for_pairing_complete(&self.state_ctx.state_sender).await
    }

    /// Callback invoked when the local user rejects PIN code verification.
    async fn on_pin_compare_rejected(&self) {
        log::info!("initiator: on_pin_compare_rejected");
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
            *state = ClientTransportState::Disconnected;
        });
    }

    /// Transmits an HTTP request over the active authenticated client socket.
    async fn send_http_request(
        &self,
        client_session_id: ClientSessionId,
        request: crate::api::HttpRequest,
    ) -> Result<crate::api::HttpResponse, TransportError> {
        log::debug!(
            "Oxide ClientTransport sending HTTP request: method={:?}, path={}, session={:?}",
            request.method(),
            request.path(),
            client_session_id
        );
        let client_opt = self.state_ctx.state_sender.borrow().authenticated_connection()?;
        let client = client_opt.ok_or_else(|| {
            TransportError::TransportUnavailable("Transport client is not available".into())
        })?;
        let http3_client = client.client();
        let http3_req = super::utils::convert_http_request(&client_session_id, request).await?;
        match http3_client.send_request(http3_req).await {
            Ok(http3_resp) => {
                log::debug!(
                    "Oxide ClientTransport received HTTP response: status={}, session={client_session_id:?}",
                    http3_resp.status
                );
                super::utils::convert_http_response(http3_resp)
            }
            Err(e) => {
                log::warn!(
                    "Oxide ClientTransport HTTP request failed: err={e:?}, session={client_session_id:?}"
                );
                Err(TransportError::Http3(std::sync::Arc::new(e)))
            }
        }
    }

    async fn set_identity_handle(&self, handle: Option<IdentityHandle>) {
        let peer_identity_info = match handle {
            None => None,
            Some(h) => {
                let expected_public_key = match self.identity_authenticator.get_peer_public_key(&h)
                {
                    Ok(Some(key)) => Some(unified_protocol_common::SubjectPublicKeyInfo(key)),
                    _ => None,
                };
                Some(PeerIdentityInfo { handle: h, expected_public_key })
            }
        };
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        let mut guard = self.peer_identity.lock().unwrap();
        *guard = peer_identity_info;
    }
}

async fn send_device_info_request_and_await_response(
    http3_client: &dyn http3::v2::Http3Client,
    rx: &mut mpsc::Receiver<ControlFrame>,
    local_session_id: &[u8],
) -> Result<(), TransportError> {
    // Send DeviceInfoRequest immediately after setup to identify this client to the server
    // TODO: change to send BroadcastInfoRequest
    let req = ControlRequest::DeviceInfo {
        sequence_id: 0,
        request: DeviceInfoRequestPayload {
            device_info: DeviceInfoPayload {
                device_model: "Unknown".to_string(),
                device_platform: ReqPlatform::Unknown,
                country_code: "ZZ".to_string(),
                manufacturer: "Unknown".to_string(),
                device_name: "Unknown".to_string(),
                device_form_factor: DeviceType::Unknown,
                service_information: Vec::new(),
                session_id: local_session_id.to_vec(),
            },
        },
    };
    let bytes = ControlFrame::try_from(req)
        .map_err(|e| TransportError::TransportUnavailable(e.to_string()))?
        .serialize()
        .unwrap_or_default();
    if let Err(e) = http3_client.send_control_message(&bytes).await {
        return Err(TransportError::TransportUnavailable(format!(
            "Failed to send DeviceInfo: {e}"
        )));
    }

    let await_response = async {
        match rx.recv().await {
            Some(frame) => {
                if frame.has_error_response() {
                    Err(TransportError::InternalError(format!(
                        "Server rejected DeviceInfo with error code: {:?}",
                        frame.error_response().error_code()
                    )))
                } else if frame.has_device_info_response() {
                    Ok(())
                } else {
                    Err(TransportError::InternalError(
                        "Received unexpected response type while waiting for DeviceInfoResponse"
                            .into(),
                    ))
                }
            }
            None => Err(TransportError::ConnectionBroken(
                "Disconnected waiting for DeviceInfoResponse".into(),
            )),
        }
    };

    match tokio::time::timeout(std::time::Duration::from_secs(5), await_response).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e),
        Err(_) => {
            Err(TransportError::InternalError("Timeout waiting for DeviceInfoResponse".into()))
        }
    }
}

#[cfg(test)]
impl PeerTransportClientImpl {
    pub(crate) fn test_spawn_auth_updater(&self, sequence_id: i64) -> PinCodeCompareInitiator {
        let (pin_compare_event_tx, pin_compare_event_rx) = mpsc::channel(64);
        let pin_compare_initiator = PinCodeCompareInitiator::new(
            sequence_id,
            self.control_channel.clone(),
            pin_compare_event_tx,
        );

        let state_ctx_clone = self.state_ctx.clone();
        std::mem::drop(tokio::spawn(async move {
            Self::run_auth_state_updater(state_ctx_clone, pin_compare_event_rx).await;
        }));
        pin_compare_initiator
    }

    pub(crate) async fn test_update_pin_code_status(
        &self,
        connection: ActiveClient,
        pin_code: String,
        pin_compare_seq_id: i64,
    ) {
        self.state_ctx.modify_transport_state(|state| {
            *state = ClientTransportState::WaitingUserAccept {
                connection,
                local_accepted: false,
                peer_accepted: false,
                pin_code: Some(pin_code),
                unsecured_metadata: String::new(),
                pin_compare_sequence_id: Some(pin_compare_seq_id),
            };
        });
    }

    pub(crate) fn test_inbound_control_frame_tx(&self) -> mpsc::Sender<ControlFrame> {
        self.inbound_control_frame_tx.clone()
    }

    pub(crate) fn test_transport_state_rx(&self) -> watch::Receiver<ClientTransportState> {
        self.state_ctx.state_sender.subscribe()
    }

    pub(crate) fn test_accept_pin_compare(&self) {
        self.state_ctx.modify_transport_state(|state| state.accept_pin_compare());
    }
}
