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

use super::device_session::{ConnectionUpdateOutcome, DeviceSession};
use crate::api::{
    AuthenticationResult, ClientSession, ClientSessionId, OptimizationProfile,
    ServerAuthenticationResult, ServiceId as ServiceIdV2, Session, SessionConfig,
};
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::medium::{ConnectionInfo, IncomingConnectionListener};
use crate::session::client_sessions::{ClientSessionImpl, ClientSessionImplInner};
use crate::session::connection_info_monitor::ConnectionInfoMonitor;
use crate::session::data_link::{ConnectionConstraints, DataLinkFactory, DataLinkFactoryImpl};
use crate::session::pin_compare_handler::{PeerTransportWrapper, PinCompareHandlerImpl};
use crate::session::transport::{
    IncomingPeerConnection, IncomingServerSession, SessionAuthenticationResult, TransportFactory,
};
use crate::session::{SessionError, SessionManager};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::IOContext;

/// Implementation of the session manager that orchestrates both client and server session lifecycles.
#[derive(Clone)]
pub(crate) struct SessionManagerImpl {
    /// The shared inner state of the session manager.
    pub(crate) inner: Arc<SessionManagerInner>,
}

/// Inner state shared across clones of `SessionManagerImpl`.
type ServerSessionListenerMap = HashMap<ServiceIdV2, mpsc::Sender<ServerAuthenticationResult>>;

pub(crate) struct SessionManagerInner {
    /// Factory for creating L2 data links.
    data_link_factory: Arc<dyn DataLinkFactory>,
    /// Factory for creating L4 transports.
    transport_factory: Arc<dyn TransportFactory>,
    /// Manager for physical mediums (BLE, Wi-Fi, etc.).
    medium_manager: Arc<dyn crate::medium::MediumManager>,

    /// Monitor that tracks outgoing connection info for devices.
    connection_info_monitor: Arc<ConnectionInfoMonitor>,
    /// Active device-level sessions mapped by remote device unique ID.
    active_device_sessions: Arc<std::sync::Mutex<HashMap<DeviceUniqueId, Arc<DeviceSession>>>>,

    /// Background task spawned during initialization to listen for incoming server sockets.
    server_listening_task: tokio::task::JoinHandle<()>,
    /// Background task spawned to listen for incoming server peer connections.
    peer_connection_listening_task: tokio::task::JoinHandle<()>,

    /// Channel used to trigger a device session cleanup check.
    cleanup_tx: mpsc::Sender<()>,
    /// Background task to watch the above cleanup channel and trigger clean up of idle device sessions.
    gc_task: tokio::task::JoinHandle<()>,

    /// Registry of active listeners for incoming server sessions, keyed by service ID.
    server_session_listeners: Arc<std::sync::Mutex<ServerSessionListenerMap>>,
    /// Central channel for routing incoming server sessions to the background dispatch task.
    central_incoming_server_session_tx: mpsc::Sender<IncomingServerSession>,
}

impl Drop for SessionManagerInner {
    fn drop(&mut self) {
        log::info!("SessionManagerInner dropped. Aborting background tasks.");
        self.server_listening_task.abort();
        self.peer_connection_listening_task.abort();
        self.gc_task.abort();
    }
}

struct SessionCleanupGuard<'a> {
    session_manager: &'a Arc<SessionManagerInner>,
    device_id: DeviceUniqueId,
    session_id: ClientSessionId,
    cleaned_up: bool,
}

impl<'a> SessionCleanupGuard<'a> {
    fn new(
        session_manager: &'a Arc<SessionManagerInner>,
        device_id: DeviceUniqueId,
        session_id: ClientSessionId,
    ) -> Self {
        Self { session_manager, device_id, session_id, cleaned_up: false }
    }

    /// Defuses the guard once session creation successfully completes, preventing cleanup on drop.
    fn defuse(mut self) {
        self.cleaned_up = true;
    }

    /// Explicitly cleans up/rolls back the session on error paths and marks the guard as cleaned up.
    async fn rollback(mut self) {
        if !self.cleaned_up {
            self.cleaned_up = true;
            log::info!(
                "Session creation failed; explicitly rolling back session {:?}",
                self.session_id
            );
            self.session_manager
                .remove_client_session_and_update(&self.device_id, &self.session_id)
                .await;
        }
    }
}

impl<'a> Drop for SessionCleanupGuard<'a> {
    fn drop(&mut self) {
        if !self.cleaned_up {
            log::info!(
                "Session creation cancelled or failed; cleaning up session {:?}",
                self.session_id
            );
            let sm = self.session_manager.clone();
            let dev_id = self.device_id.clone();
            let sess_id = self.session_id.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                std::mem::drop(handle.spawn(async move {
                    sm.remove_client_session_and_update(&dev_id, &sess_id).await;
                }));
            } else {
                log::warn!(
                    "SessionCleanupGuard dropped outside of a tokio runtime context for session {:?}",
                    self.session_id
                );
            }
        }
    }
}

struct CreateClientSessionParams {
    service_id: ServiceIdV2,
    device_unique_id: DeviceUniqueId,
    identity_handle: Option<IdentityHandle>,
    session_config: SessionConfig,
    connection_constraint: ConnectionConstraints,
}

impl SessionManagerInner {
    /// Internal helper to create a new client-side session.
    ///
    /// It handles device session creation/lookup, registers the session constraints,
    /// bootstraps the connection if it's the first transport, and executes the physical link update.
    async fn create_client_session<S: ?Sized + Session + 'static>(
        self: &Arc<Self>,
        params: CreateClientSessionParams,
        cancellation_token: CancellationToken,
        wrap_session: impl FnOnce(ClientSessionImplInner) -> Box<S>,
    ) -> Result<AuthenticationResult<Box<S>>, SessionError> {
        if cancellation_token.is_cancelled() {
            return Err(SessionError::Cancelled);
        }

        let session_id = ClientSessionImplInner::generate_session_id();

        // Get or create a DeviceSession for this remote device.
        let device_session = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let mut sessions = self.active_device_sessions.lock().unwrap();
            let session = sessions.entry(params.device_unique_id.clone()).or_insert_with(|| {
                DeviceSession::new(
                    params.device_unique_id.clone(),
                    self.data_link_factory.clone(),
                    self.transport_factory.clone(),
                    self.connection_info_monitor.clone(),
                    self.central_incoming_server_session_tx.clone(),
                    self.cleanup_tx.clone(),
                )
            });
            // Register the connection constraints for this client session.
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let _ = session
                .active_client_sessions
                .lock()
                .unwrap()
                .insert(session_id.clone(), params.connection_constraint);
            session.clone()
        };

        // Instantiate the cleanup guard immediately after the session is registered in active_client_sessions.
        // If any subsequent `.await` fails or is cancelled, the guard will be dropped and execute cleanup.
        let guard =
            SessionCleanupGuard::new(self, params.device_unique_id.clone(), session_id.clone());

        let wait_connection_update_fn = |outcome: ConnectionUpdateOutcome| async move {
            let rx = match outcome {
                ConnectionUpdateOutcome::ConstraintUpdating(rx) => rx,
                ConnectionUpdateOutcome::Disconnecting => {
                    return Err(SessionError::Internal(
                        "Fatal internal error: unexpected disconnect during session creation/bootstrap".to_string(),
                    ));
                }
            };
            rx.await
                .unwrap_or_else(|_| Err(SessionError::Internal("oneshot cancelled".to_string())))?;
            Ok(())
        };

        let transport = device_session.client_peer_transport.clone();
        let session_id_clone = session_id.clone();
        let session_config_clone = params.session_config.clone();

        let connection_future = async {
            if !device_session.client_peer_transport.active_client_available().await {
                let outcome = device_session
                    .trigger_connection_update(
                        true,
                        params.identity_handle.clone(),
                        Some(params.connection_constraint),
                    )
                    .await;
                wait_connection_update_fn(outcome).await?;
            }

            let auth_result = transport
                .create_and_authenticate_client_session(
                    session_id_clone,
                    params.service_id,
                    params.connection_constraint,
                    session_config_clone,
                )
                .await?;

            Ok::<_, SessionError>(auth_result)
        };

        // Race the connection future against the cancellation token.
        // If cancellation occurs first, connection_future is dropped, which drops any pending oneshot receivers.
        // As create_client_session returns Err(Cancelled), `guard.rollback()` should be called to cleanup the session.
        let transport_auth = tokio::select! {
            res = connection_future => {
                match res {
                    Ok(auth) => auth,
                    Err(e) => {
                        guard.rollback().await;
                        return Err(e);
                    }
                }
            }
            _ = cancellation_token.cancelled() => {
                log::info!("Client session creation cancelled via token during bootstrap/authentication for session {session_id:?}");
                guard.rollback().await;
                return Err(SessionError::Cancelled);
            }
        };
        // Trigger a connection update based on aggregated constraints and wait for completion.
        // TODO: a small optimization would be to avoid trigger the update if the connection already
        // satisfied the constraints. Given data_link.update_connection_constraints returns quickly if
        // the constraints are already satisfied, this optimization may not be a must have.
        let outcome = device_session
            .trigger_connection_update(
                false,
                params.identity_handle.clone(),
                Some(params.connection_constraint),
            )
            .await;

        let connection_update_rx = match outcome {
            ConnectionUpdateOutcome::ConstraintUpdating(rx) => Some(rx),
            ConnectionUpdateOutcome::Disconnecting => {
                guard.rollback().await;
                return Err(SessionError::Internal(
                    "Fatal internal error: unexpected disconnect during session creation"
                        .to_string(),
                ));
            }
        };

        let inner = ClientSessionImplInner::new(
            self.clone(),
            params.service_id,
            params.device_unique_id,
            params.identity_handle,
            params.session_config,
            transport.clone(),
            session_id,
        );

        let session = wrap_session(inner);
        match transport_auth {
            SessionAuthenticationResult::Authenticated => {
                if let Some(rx) = connection_update_rx {
                    tokio::select! {
                        res = rx => {
                            let update_res = res.map_err(|_| {
                                SessionError::Internal(
                                    "oneshot rx for connection update cancelled".to_string(),
                                )
                            }).and_then(|r| r);
                            if let Err(e) = update_res {
                                guard.rollback().await;
                                return Err(e);
                            }
                        }
                        _ = cancellation_token.cancelled() => {
                            guard.rollback().await;
                            return Err(SessionError::Cancelled);
                        }
                    }
                }
                guard.defuse();
                Ok(AuthenticationResult::Authenticated {
                    session,
                    pin_code: None,
                    // TODO: pass in unsecured metadata from transport
                    unsecured_metadata: None,
                })
            }
            SessionAuthenticationResult::PinCodeCompareRequired {
                pin_code,
                peer_unsecured_metadata,
                pin_code_comparer,
            } => {
                guard.defuse();
                let unsecured_metadata = if peer_unsecured_metadata.is_empty() {
                    None
                } else {
                    Some(peer_unsecured_metadata.into_bytes())
                };
                Ok(AuthenticationResult::PinCodeCompareRequired {
                    pin_compare_handler: Box::new(PinCompareHandlerImpl::new(
                        pin_code,
                        session,
                        unsecured_metadata,
                        PeerTransportWrapper::Client(transport.clone()),
                        connection_update_rx,
                        cancellation_token.clone(),
                        pin_code_comparer,
                    )),
                })
            }
        }
    }

    /// Removes an active client session and triggers a connection update to adjust physical link constraints.
    ///
    /// If this was the last active session for the remote device (both client and server),
    /// it will automatically clean up the L4 transport and disconnect the physical L2 data link.
    pub(super) async fn remove_client_session_and_update(
        self: &Arc<Self>,
        device_id: &DeviceUniqueId,
        session_id: &ClientSessionId,
    ) {
        let (ds_to_update, active_client_to_close, is_last_session) = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let device_sessions_map = self.active_device_sessions.lock().unwrap();
            if let Some(ds) = device_sessions_map.get(device_id).cloned() {
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::unwrap_used)]
                let mut active_sessions = ds.active_client_sessions.lock().unwrap();
                let _ = active_sessions.remove(session_id);
                log::info!(
                    "remove_client_session_and_update: {} client sessions remaining for device_id={:?}",
                    active_sessions.len(),
                    device_id
                );
                let is_last = active_sessions.is_empty();
                let client_opt = if is_last {
                    ds.client_peer_transport.take_active_client_and_disconnect()
                } else {
                    None
                };
                drop(active_sessions);
                (Some(ds), client_opt, is_last)
            } else {
                (None, None, false)
            }
        };

        // Trigger async cleanup.
        if let Some(ds) = ds_to_update {
            if let Err(e) = ds
                .client_peer_transport
                .close_client_session(session_id.clone(), active_client_to_close)
                .await
            {
                log::warn!("Failed to notify peer of client session close: {e}");
            }
            // No need to hold lock here, because those async cleanup will check the latest aggregated situations again.
            let _ = ds.trigger_connection_update(false, None, None).await;
            if is_last_session {
                let _ = self.cleanup_tx.try_send(());
            }
        }
    }
}

impl SessionManagerImpl {
    /// Creates a new instance of the session manager.
    pub(super) fn new(
        transport_factory: Box<dyn TransportFactory>,
        medium_manager: Arc<dyn crate::medium::MediumManager>,
        connection_info_listener: watch::Receiver<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
        io_context: IOContext,
    ) -> Self {
        let data_link_factory =
            Box::new(DataLinkFactoryImpl::new(medium_manager.clone(), io_context));
        Self::new_with_factory(
            data_link_factory,
            transport_factory,
            medium_manager,
            connection_info_listener,
        )
    }

    /// Creates a new instance of the session manager with a custom data link factory (for testing).
    pub(super) fn new_with_factory(
        mut data_link_factory: Box<dyn DataLinkFactory>,
        mut transport_factory: Box<dyn TransportFactory>,
        medium_manager: Arc<dyn crate::medium::MediumManager>,
        connection_info_listener: watch::Receiver<HashMap<DeviceUniqueId, Vec<ConnectionInfo>>>,
    ) -> Self {
        let incoming_conn_rx = data_link_factory.take_incoming_connection_receiver();
        let incoming_peer_rx = transport_factory.take_incoming_peer_connection_receiver();
        let server_shutdown_rx = transport_factory.take_server_shutdown_receiver();

        let data_link_factory: Arc<dyn DataLinkFactory> = Arc::from(data_link_factory);
        let transport_factory: Arc<dyn TransportFactory> = Arc::from(transport_factory);

        #[allow(clippy::expect_used)]
        let server_listening_task = incoming_conn_rx
            .map(|rx| Self::listen_server_sockets(transport_factory.clone(), rx))
            .expect("Failed to get incoming connection receiver");

        let active_device_sessions: Arc<
            std::sync::Mutex<HashMap<DeviceUniqueId, Arc<DeviceSession>>>,
        > = Arc::new(std::sync::Mutex::new(HashMap::new()));
        let connection_info_monitor =
            Arc::new(ConnectionInfoMonitor::new(connection_info_listener));
        #[allow(clippy::expect_used)]
        let incoming_peer_rx =
            incoming_peer_rx.expect("Failed to get incoming peer connection receiver");

        let (central_incoming_server_session_tx, central_incoming_server_session_rx) =
            tokio::sync::mpsc::channel::<IncomingServerSession>(100);
        let server_session_listeners: Arc<
            std::sync::Mutex<HashMap<ServiceIdV2, mpsc::Sender<ServerAuthenticationResult>>>,
        > = Arc::new(std::sync::Mutex::new(HashMap::new()));

        std::mem::drop(Self::spawn_server_session_dispatcher_task(
            active_device_sessions.clone(),
            server_session_listeners.clone(),
            central_incoming_server_session_rx,
        ));

        let (cleanup_tx, mut cleanup_rx) = mpsc::channel::<()>(100);

        let peer_connection_listening_task = Self::listen_peer_connections(
            active_device_sessions.clone(),
            data_link_factory.clone(),
            transport_factory.clone(),
            connection_info_monitor.clone(),
            central_incoming_server_session_tx.clone(),
            cleanup_tx.clone(),
            incoming_peer_rx,
        );

        let active_device_sessions_clone = active_device_sessions.clone();
        let gc_task = tokio::spawn(async move {
            while let Some(()) = cleanup_rx.recv().await {
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::unwrap_used)]
                let mut sessions = active_device_sessions_clone.lock().unwrap();
                sessions.retain(|device_id, ds| {
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::unwrap_used)]
                    let has_clients = !ds.active_client_sessions.lock().unwrap().is_empty();
                    let has_active_peer_connection =
                        ds.server_peer_transport.has_active_peer_connection();
                    // Check if there are any incoming connections currently being added asynchronously.
                    // This avoids deleting a session that seems empty but is in the middle of being established.
                    let has_pending_connections =
                        ds.pending_incoming_connections.load(Ordering::SeqCst) > 0;
                    let remain =
                        has_clients || has_active_peer_connection || has_pending_connections;
                    if !remain {
                        log::info!("DeviceSession removed by gc_task for device_id: {device_id:?}");
                    }
                    remain
                });
            }
        });

        if let Some(mut rx) = server_shutdown_rx {
            let cleanup_tx_clone = cleanup_tx.clone();
            drop(tokio::spawn(async move {
                while rx.recv().await.is_some() {
                    let _ = cleanup_tx_clone.try_send(());
                }
            }));
        }

        let inner = Arc::new(SessionManagerInner {
            data_link_factory,
            transport_factory,
            medium_manager,
            connection_info_monitor,
            active_device_sessions,
            cleanup_tx,
            server_listening_task,
            peer_connection_listening_task,
            gc_task,
            server_session_listeners,
            central_incoming_server_session_tx,
        });

        Self { inner }
    }

    fn listen_server_sockets(
        transport_factory: Arc<dyn TransportFactory>,
        mut rx: mpsc::Receiver<Box<dyn IncomingConnectionListener>>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(listener) = rx.recv().await {
                if let Err(e) = transport_factory.setup_transport_server(listener).await {
                    log::error!("Failed to setup transport server: {e}");
                }
            }
        })
    }

    fn listen_peer_connections(
        active_device_sessions: Arc<std::sync::Mutex<HashMap<DeviceUniqueId, Arc<DeviceSession>>>>,
        data_link_factory: Arc<dyn DataLinkFactory>,
        transport_factory: Arc<dyn TransportFactory>,
        connection_info_monitor: Arc<ConnectionInfoMonitor>,
        central_incoming_server_session_tx: mpsc::Sender<IncomingServerSession>,
        cleanup_tx: mpsc::Sender<()>,
        mut incoming_peer_rx: mpsc::Receiver<IncomingPeerConnection>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(incoming_peer) = incoming_peer_rx.recv().await {
                let device_unique_id = incoming_peer.device_unique_id;
                let peer_connection = incoming_peer.connection;
                let tls_security_context = incoming_peer.tls_security_context;
                let device_session = {
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::unwrap_used)]
                    let mut sessions = active_device_sessions.lock().unwrap();
                    let ds = sessions
                        .entry(device_unique_id.clone())
                        .or_insert_with(|| {
                            log::info!("DeviceSession created for device_id: {device_unique_id:?}");
                            DeviceSession::new(
                                device_unique_id.clone(),
                                data_link_factory.clone(),
                                transport_factory.clone(),
                                connection_info_monitor.clone(),
                                central_incoming_server_session_tx.clone(),
                                cleanup_tx.clone(),
                            )
                        })
                        .clone();
                    // Increment pending counter synchronously before releasing the map lock.
                    // This prevents the GC task from deleting this DeviceSession during the `.await` window below.
                    let _ = ds.pending_incoming_connections.fetch_add(1, Ordering::SeqCst);
                    ds
                };

                if let Err(e) = device_session
                    .server_peer_transport
                    .update_with_new_peer_connection(peer_connection, tls_security_context)
                    .await
                {
                    log::error!(
                        "Failed to update server peer transport with new peer connection: {e}"
                    );
                }

                // Decrement the pending counter. If successful, the connection is now tracked internally
                // by the transport. If failed, it's discarded. Either way, it's no longer "pending".
                let _ = device_session.pending_incoming_connections.fetch_sub(1, Ordering::SeqCst);
            }
        })
    }

    /// Background task: Listens for incoming server sessions from all peer transports.
    /// It routes each newly established session to the corresponding registered service
    /// listener (e.g., RegisteredServiceImpl) using the service ID.
    fn spawn_server_session_dispatcher_task(
        active_device_sessions: Arc<std::sync::Mutex<HashMap<DeviceUniqueId, Arc<DeviceSession>>>>,
        server_session_listeners: Arc<
            std::sync::Mutex<HashMap<ServiceIdV2, mpsc::Sender<ServerAuthenticationResult>>>,
        >,
        mut central_incoming_server_session_rx: tokio::sync::mpsc::Receiver<IncomingServerSession>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(incoming_session) = central_incoming_server_session_rx.recv().await {
                let listener_tx = {
                    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                    #[allow(clippy::unwrap_used)]
                    let listeners = server_session_listeners.lock().unwrap();
                    listeners.get(&incoming_session.service_id).cloned()
                };
                if let Some(tx) = listener_tx {
                    match incoming_session.auth_result {
                        SessionAuthenticationResult::Authenticated => {
                            if let Err(e) = tx
                                .send(ServerAuthenticationResult::Authenticated {
                                    session: incoming_session.session,
                                    pin_code: None,
                                    unsecured_metadata: incoming_session.unsecured_metadata,
                                })
                                .await
                            {
                                log::error!("Failed to send Authenticated result to listener: {e}");
                            }
                        }
                        SessionAuthenticationResult::PinCodeCompareRequired {
                            pin_code,
                            peer_unsecured_metadata,
                            pin_code_comparer,
                        } => {
                            let server_peer_transport_opt = {
                                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                                #[allow(clippy::unwrap_used)]
                                let sessions = active_device_sessions.lock().unwrap();
                                sessions
                                    .get(&incoming_session.device_unique_id)
                                    .map(|ds| ds.server_peer_transport.clone())
                            };

                            if let Some(server_transport) = server_peer_transport_opt {
                                let unsecured_metadata = if peer_unsecured_metadata.is_empty() {
                                    None
                                } else {
                                    Some(peer_unsecured_metadata.clone().into_bytes())
                                };
                                let handler = PinCompareHandlerImpl::new(
                                    pin_code,
                                    incoming_session.session,
                                    unsecured_metadata,
                                    PeerTransportWrapper::Server(server_transport),
                                    None, // Server-side doesn't wait on connection update Future like client does
                                    tokio_util::sync::CancellationToken::new(), // Not used for server-side
                                    pin_code_comparer,
                                );
                                if let Err(e) = tx
                                    .send(ServerAuthenticationResult::PinCodeCompareRequired {
                                        pin_compare_handler: Box::new(handler),
                                    })
                                    .await
                                {
                                    log::error!("Failed to send PinCodeCompareRequired result to listener: {e}");
                                }
                            } else {
                                log::error!(
                                    "Device session not found for incoming server session: {:?}",
                                    incoming_session.device_unique_id
                                );
                            }
                        }
                    }
                } else {
                    log::error!(
                        "No listener found for incoming server session for service {:?}",
                        incoming_session.service_id
                    );
                }
            }
        })
    }
}

#[async_trait]
impl SessionManager for SessionManagerImpl {
    async fn create_session(
        &self,
        service_id: ServiceIdV2,
        device_unique_id: DeviceUniqueId,
        identity_handle: Option<IdentityHandle>,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
        cancellation_token: CancellationToken,
    ) -> Result<AuthenticationResult<Box<dyn ClientSession>>, SessionError> {
        let connection_constraint = match optimization_profile {
            OptimizationProfile::SmallMessage => ConnectionConstraints::LowBandwidth,
            _ => ConnectionConstraints::HighBandwidth {
                optimization_profile,
                expect_concurrent_sessions: session_config.expect_concurrent_sessions(),
            },
        };
        let params = CreateClientSessionParams {
            service_id,
            device_unique_id,
            identity_handle,
            session_config,
            connection_constraint,
        };
        self.inner
            .create_client_session(params, cancellation_token, |inner| {
                let session: Box<dyn ClientSession> = Box::new(ClientSessionImpl { inner });
                session
            })
            .await
    }

    /// Registers a listener for incoming server sessions and returns a receiver.
    fn register_server_listener(
        &self,
        service_id: ServiceIdV2,
    ) -> mpsc::Receiver<ServerAuthenticationResult> {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        let mut listeners = self.inner.server_session_listeners.lock().unwrap();
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        let _ = listeners.insert(service_id, tx);
        rx
    }
}

#[cfg(test)]
impl SessionManagerImpl {
    /// Returns true if there is an active device session for the specified remote device.
    pub(super) fn is_device_session_active(&self, device_id: &DeviceUniqueId) -> bool {
        if let Ok(guard) = self.inner.active_device_sessions.try_lock() {
            return guard.contains_key(device_id);
        }
        tokio::task::block_in_place(|| {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            self.inner.active_device_sessions.lock().unwrap().contains_key(device_id)
        })
    }
}
