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

//! This module implements the V3 version of the Session Manager.
//!
//! The Session Manager is the top-level orchestrator of device sessions, coordinating
//! link creation, secure handshakes, transport listeners, and client session requests.

#![allow(dead_code, unused)]

use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::medium::{ConnectionMedium, IncomingConnectionListener, MediumManager};
use crate::session::v0_3::connection_info_monitor::ConnectionInfoMonitor;
use crate::session::v0_3::data_link::DataLinkFactory;
use crate::session::v0_3::device_session::{DeviceSession, DeviceSessionFactory};
use crate::session::v0_3::transport::{IncomingPeerConnection, ServerSocketId, TransportFactory};
use crate::session::{SessionError, SessionManager};
use crate::{
    AuthenticationResult, ClientSession, OptimizationProfile, ServerAuthenticationResult,
    SessionConfig,
};
use async_trait::async_trait;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;
use unified_protocol_common::ServiceId;

/// Internal tracking entry for active server listeners and sockets.
pub(super) struct ServerSocketEntry {
    /// The physical/medium connection listener.
    pub(super) listener: Box<dyn IncomingConnectionListener>,
    /// Communication medium for sockets created by this listener.
    pub(super) medium: ConnectionMedium,
    /// Device unique IDs currently associated with active QUIC connections on this socket.
    pub(super) active_device_sessions: HashSet<DeviceUniqueId>,
    /// Set to true when broadcast/listener deactivation is requested, pending session completion.
    pub(super) stop_pending: bool,
}

type ServerSessionListenerMap = HashMap<ServiceId, mpsc::Sender<ServerAuthenticationResult>>;

/// Shared inner state for [`SessionManagerImpl`].
pub(super) struct SessionManagerInner {
    medium_manager: Arc<dyn MediumManager>,
    connection_info_monitor: Arc<ConnectionInfoMonitor>,
    data_link_factory: Arc<dyn DataLinkFactory>,
    transport_factory: Arc<dyn TransportFactory>,
    device_session_factory: Arc<dyn DeviceSessionFactory>,
    codec: Arc<dyn identity_codec::api::Codec>,
    device_sessions: AsyncMutex<HashMap<DeviceUniqueId, Weak<dyn DeviceSession>>>,
    server_session_listeners: std::sync::Mutex<ServerSessionListenerMap>,
    pub(super) active_server_sockets: AsyncMutex<HashMap<ServerSocketId, ServerSocketEntry>>,
}

/// Concrete implementation of the high-level [`SessionManager`] trait for V3 API.
pub(super) struct SessionManagerImpl {
    pub(super) inner: Arc<SessionManagerInner>,
    _server_listening_task: tokio::task::JoinHandle<()>,
    _peer_connection_listening_task: tokio::task::JoinHandle<()>,
}

impl Drop for SessionManagerImpl {
    fn drop(&mut self) {
        log::info!("SessionManagerImpl dropped. Aborting background tasks.");
        self._server_listening_task.abort();
        self._peer_connection_listening_task.abort();
    }
}

impl SessionManagerImpl {
    /// Creates a new [`SessionManagerImpl`].
    #[allow(dead_code)]
    pub(super) fn new(
        medium_manager: Arc<dyn MediumManager>,
        connection_info_monitor: Arc<ConnectionInfoMonitor>,
        data_link_factory: Arc<dyn DataLinkFactory>,
        mut transport_factory: Box<dyn TransportFactory>,
        device_session_factory: Arc<dyn DeviceSessionFactory>,
        codec: Arc<dyn identity_codec::api::Codec>,
    ) -> Self {
        let peer_conn_rx = transport_factory.take_incoming_peer_connection_receiver();
        let transport_factory: Arc<dyn TransportFactory> = Arc::from(transport_factory);

        let inner = Arc::new(SessionManagerInner {
            medium_manager,
            connection_info_monitor,
            data_link_factory,
            transport_factory,
            device_session_factory,
            codec,
            device_sessions: AsyncMutex::new(HashMap::new()),
            server_session_listeners: std::sync::Mutex::new(HashMap::new()),
            active_server_sockets: AsyncMutex::new(HashMap::new()),
        });

        let weak_for_listeners = Arc::downgrade(&inner);
        let _server_listening_task = tokio::spawn(async move {
            Self::listen_for_server_sockets(weak_for_listeners).await;
        });

        let weak_for_peers = Arc::downgrade(&inner);
        let _peer_connection_listening_task = tokio::spawn(async move {
            if let Some(mut rx) = peer_conn_rx {
                while let Some(incoming) = rx.recv().await {
                    if let Some(inner) = weak_for_peers.upgrade() {
                        inner.handle_incoming_peer_connection(incoming).await;
                    } else {
                        break;
                    }
                }
            }
        });

        Self { inner, _server_listening_task, _peer_connection_listening_task }
    }

    /// Background task listening for incoming server sockets from MediumManager.
    async fn listen_for_server_sockets(weak_inner: Weak<SessionManagerInner>) {
        let medium_manager = match weak_inner.upgrade() {
            Some(inner) => inner.medium_manager.clone(),
            None => return,
        };

        let Ok(mut listener_rx) = medium_manager.active_server_sockets() else {
            return;
        };

        static NEXT_SOCKET_ID: AtomicU64 = AtomicU64::new(1);

        while let Some(mut incoming_listener) = listener_rx.recv().await {
            let Some(inner) = weak_inner.upgrade() else { break };

            let socket_id = NEXT_SOCKET_ID.fetch_add(1, Ordering::Relaxed);
            let medium = incoming_listener.medium();
            let active_state_rx = incoming_listener.active_state();

            if let Some(server_socket) = incoming_listener.take_server_socket() {
                if let Err(e) =
                    inner.transport_factory.setup_transport_server(socket_id, server_socket).await
                {
                    log::error!("Failed to setup transport server for socket {socket_id}: {e:?}");
                    continue;
                }

                {
                    let mut sockets = inner.active_server_sockets.lock().await;
                    let _ = sockets.insert(
                        socket_id,
                        ServerSocketEntry {
                            listener: incoming_listener,
                            medium,
                            active_device_sessions: HashSet::new(),
                            stop_pending: false,
                        },
                    );
                }

                let weak_inner_clone = weak_inner.clone();
                let mut active_state_rx = active_state_rx;
                let _socket_deactivation_task = tokio::spawn(async move {
                    loop {
                        if !*active_state_rx.borrow() {
                            if let Some(inner) = weak_inner_clone.upgrade() {
                                inner.handle_socket_deactivation(socket_id).await;
                            }
                            break;
                        }
                        if active_state_rx.changed().await.is_err() {
                            break;
                        }
                    }
                });
            }
        }
    }
}

impl SessionManagerInner {
    /// Retrieves an existing active device session or starts a new connection attempt.
    pub(super) async fn get_or_create_device_session(
        self: &Arc<Self>,
        device_id: &DeviceUniqueId,
    ) -> Arc<dyn DeviceSession> {
        let mut sessions = self.device_sessions.lock().await;
        if let Some(weak) = sessions.get(device_id) {
            if let Some(session) = weak.upgrade() {
                return session;
            }
        }

        let connection_info_rx = self.connection_info_monitor.subscribe(device_id);
        let session = self.device_session_factory.create_device_session(
            device_id,
            self.medium_manager.clone(),
            self.data_link_factory.clone(),
            self.transport_factory.clone(),
            connection_info_rx,
        );

        let mut active_state_rx = session.active_state();
        let weak_self = Arc::downgrade(self);
        let weak_session = Arc::downgrade(&session);
        let device_id_clone = device_id.clone();
        let _device_session_state_monitor_task = tokio::spawn(async move {
            while active_state_rx.changed().await.is_ok() {
                if !*active_state_rx.borrow() {
                    if let Some(inner) = weak_self.upgrade() {
                        let mut sessions = inner.device_sessions.lock().await;
                        if let Some(weak_existing) = sessions.get(&device_id_clone) {
                            if weak_existing.ptr_eq(&weak_session) {
                                let _ = sessions.remove(&device_id_clone);
                            }
                        }
                    }
                    break;
                }
            }
        });

        if let Some(mut rx) = session.take_incoming_client_session_receiver() {
            let weak_self = Arc::downgrade(self);
            let _incoming_session_forwarder_task = tokio::spawn(async move {
                while let Some(opt) = rx.recv().await {
                    let Some(inner) = weak_self.upgrade() else {
                        break;
                    };
                    if let Some((service_id, server_auth_result)) = opt {
                        #[allow(clippy::expect_used)]
                        let tx_opt = {
                            let listeners = inner
                                .server_session_listeners
                                .lock()
                                .expect("Lock should not be poisoned");
                            listeners.get(&service_id).cloned()
                        };
                        if let Some(tx) = tx_opt {
                            let _ = tx.send(server_auth_result).await;
                        }
                    }
                }
            });
        }

        let _ = sessions.insert(device_id.clone(), Arc::downgrade(&session));
        session
    }

    /// Handles deactivation signal from `IncomingConnectionListener` active state.
    async fn handle_socket_deactivation(&self, socket_id: ServerSocketId) {
        let listener_to_stop = {
            let mut sockets = self.active_server_sockets.lock().await;
            if let Some(entry) = sockets.get_mut(&socket_id) {
                if entry.active_device_sessions.is_empty() {
                    sockets.remove(&socket_id).map(|e| e.listener)
                } else {
                    entry.stop_pending = true;
                    None
                }
            } else {
                None
            }
        };

        if let Some(mut listener) = listener_to_stop {
            listener.stop().await;
        }
    }

    /// Handles deactivation signal from a QUIC connection associated with a server socket path.
    async fn handle_quic_connection_deactivation(
        &self,
        socket_id: ServerSocketId,
        device_id: &DeviceUniqueId,
    ) {
        let listener_to_stop = {
            let mut sockets = self.active_server_sockets.lock().await;
            if let Some(entry) = sockets.get_mut(&socket_id) {
                let _ = entry.active_device_sessions.remove(device_id);
                if entry.stop_pending && entry.active_device_sessions.is_empty() {
                    sockets.remove(&socket_id).map(|e| e.listener)
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some(mut listener) = listener_to_stop {
            listener.stop().await;
        }
    }

    /// Processes an incoming peer connection from the transport factory.
    async fn handle_incoming_peer_connection(self: &Arc<Self>, incoming: IncomingPeerConnection) {
        let device_session = self.get_or_create_device_session(&incoming.device_unique_id).await;

        let medium = {
            let mut sockets = self.active_server_sockets.lock().await;
            if let Some(entry) = sockets.get_mut(&incoming.server_socket_id) {
                let _ = entry.active_device_sessions.insert(incoming.device_unique_id.clone());
                entry.medium
            } else {
                ConnectionMedium::default()
            }
        };

        let mut quic_active_state_rx = incoming.quic_connection.active_state();
        let weak_self = Arc::downgrade(self);
        let server_socket_id = incoming.server_socket_id;
        let device_id = incoming.device_unique_id.clone();
        let _quic_conn_monitor_task = tokio::spawn(async move {
            loop {
                if !*quic_active_state_rx.borrow_and_update() {
                    if let Some(inner) = weak_self.upgrade() {
                        inner
                            .handle_quic_connection_deactivation(server_socket_id, &device_id)
                            .await;
                    }
                    break;
                }
                if quic_active_state_rx.changed().await.is_err() {
                    break;
                }
            }
        });

        device_session.inject_incoming_quic_connection(medium, incoming.quic_connection).await;
    }
}

#[async_trait]
impl SessionManager for SessionManagerImpl {
    async fn create_session(
        &self,
        service_id: ServiceId,
        device_unique_id: DeviceUniqueId,
        identity_handle: Option<IdentityHandle>,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
        cancellation_token: CancellationToken,
    ) -> Result<AuthenticationResult<Box<dyn ClientSession>>, SessionError> {
        let device_session = self.inner.get_or_create_device_session(&device_unique_id).await;
        device_session
            .create_session(
                service_id,
                identity_handle,
                optimization_profile,
                session_config,
                cancellation_token,
            )
            .await
    }

    fn register_server_listener(
        &self,
        service_id: ServiceId,
    ) -> mpsc::Receiver<ServerAuthenticationResult> {
        let (tx, rx) = mpsc::channel(100);
        // A poisoned lock indicates a bug in the code.
        #[allow(clippy::expect_used)]
        let mut listeners =
            self.inner.server_session_listeners.lock().expect("Lock should not be poisoned");
        let _ = listeners.insert(service_id, tx);
        rx
    }
}
