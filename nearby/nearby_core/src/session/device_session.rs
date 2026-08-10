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

use crate::api::ClientSessionId;
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::session::connection_info_monitor::ConnectionInfoMonitor;
use crate::session::data_link::{
    ClientSideLinkResult, ConnectionConstraints, DataLinkFactory, DeviceDataLink, RequestId,
};
use crate::session::transport::IncomingServerSession;
use crate::session::transport::{ClientPeerTransport, ServerPeerTransport, TransportFactory};
use crate::session::SessionError;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio::sync::Mutex as AsyncMutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingRequestScope {
    #[allow(dead_code)]
    LowBandwidth,
    HighBandwidth,
    All,
}

struct PendingRequest {
    request_id: RequestId,
    /// Whether this request was created as a bootstrap connection request.
    is_bootstrap: bool,
    /// This is not the aggregated constraint for this pending request, but the new constraint that
    /// triggered the pending update request. This is used for handling constraint update partial success case.
    trigger_constraint: ConnectionConstraints,
    result_tx: oneshot::Sender<Result<(), SessionError>>,
}

/// The outcome of triggering a connection update on a device session.
#[derive(Debug)]
pub(super) enum ConnectionUpdateOutcome {
    /// A physical link constraint update is ongoing; the receiver will yield the steady-state result.
    ConstraintUpdating(oneshot::Receiver<Result<(), SessionError>>),
    /// The data link was being disconnected because no active sessions remain.
    /// It doesn't have a Receiver because we usually don't need to wait for disconnection.
    Disconnecting,
}

/// Represents a connected device session among the self device and a specific remote device.
/// It is used to faciliate SessionManager to manage sessions with the specific remote device.
///
/// It coordinates the L2 data link layer and L4 transport layers (both client
/// and server). It also tracks the active client and server sessions among the two devices and handles
/// connection update requests.
pub(super) struct DeviceSession {
    /// Unique identifier of the remote device.
    #[allow(dead_code)]
    device_unique_id: DeviceUniqueId,

    // -----------------------------------------------------------------
    // - L2 Data Link Layer and the monitor of link status changes -
    /// The L2 data link layer connection.
    pub(super) data_link: Arc<dyn DeviceDataLink>,
    /// Background task monitoring data link updates.
    monitor_task: tokio::task::JoinHandle<()>,
    /// Monotonically increasing request ID used to sequence connection updates.
    next_request_id: AtomicU64,
    /// Tracks pending connection update requests: (RequestId, ConnectionConstraints, oneshot::Sender)
    /// Naturally kept sorted because request IDs are monotonically increasing.
    pending_requests: Arc<std::sync::Mutex<Vec<PendingRequest>>>,
    /// Lock to serialize connection update requests.
    connection_update_lock: AsyncMutex<()>,

    // -----------------------------------------------------------------
    // - L4 Transport Layer -
    /// The client transport for outgoing requests.
    pub(super) client_peer_transport: Arc<dyn ClientPeerTransport>,
    /// The server transport for incoming requests.
    #[allow(dead_code)]
    pub(super) server_peer_transport: Arc<dyn ServerPeerTransport>,

    // -----------------------------------------------------------------
    // - Session Management -
    /// Map of active client sessions associated with this device: ClientSessionId -> ConnectionConstraints.
    pub(super) active_client_sessions:
        std::sync::Mutex<HashMap<ClientSessionId, ConnectionConstraints>>,
    /// Number of peer connections that are currently being established and added to the transport.
    /// This prevents a race condition where the background garbage collection task might mistakenly
    /// delete a `DeviceSession` while a new connection is asynchronously being added to it.
    pub(super) pending_incoming_connections: AtomicUsize,
}

impl DeviceSession {
    pub(super) fn new(
        device_unique_id: DeviceUniqueId,
        data_link_factory: Arc<dyn DataLinkFactory>,
        transport_factory: Arc<dyn TransportFactory>,
        connection_info_monitor: Arc<ConnectionInfoMonitor>,
        central_incoming_server_session_tx: mpsc::Sender<IncomingServerSession>,
        // Used to tell `session_manager` to trigger cleanup on potential inactive device sessions.
        cleanup_tx: tokio::sync::mpsc::Sender<()>,
    ) -> Arc<Self> {
        let client_peer_transport: Arc<dyn ClientPeerTransport> = Arc::from(
            transport_factory
                .create_peer_transport_client(device_unique_id.clone(), cleanup_tx.clone()),
        );
        let server_peer_transport: Arc<dyn ServerPeerTransport> = Arc::from(
            transport_factory
                .create_peer_transport_server(device_unique_id.clone(), cleanup_tx.clone()),
        );

        if let Some(mut server_session_rx) = server_peer_transport.take_incoming_server_session_rx()
        {
            std::mem::drop(tokio::spawn(async move {
                while let Some(session_data) = server_session_rx.recv().await {
                    if central_incoming_server_session_tx.send(session_data).await.is_err() {
                        log::debug!("Central server session tx closed. Exiting routing task.");
                        break;
                    }
                }
            }));
        }

        #[allow(clippy::expect_used)]
        let migration_initiator = client_peer_transport
            .take_migration_initiator()
            .expect("Failed to take migration initiator");
        #[allow(clippy::expect_used)]
        let migration_responder = server_peer_transport
            .take_migration_responder()
            .expect("Failed to take migration responder");

        let observer = connection_info_monitor.subscribe(&device_unique_id);
        let mut dl = data_link_factory.create(observer, migration_initiator, migration_responder);
        #[allow(clippy::expect_used)]
        let rx = dl
            .take_client_side_link_update_receiver()
            .expect("Client side link update receiver should be present");
        let data_link: Arc<dyn DeviceDataLink> = Arc::from(dl);

        let pending_requests = Arc::new(std::sync::Mutex::new(Vec::new()));
        let monitor_handle = Self::spawn_data_link_update_monitor(
            client_peer_transport.clone(),
            pending_requests.clone(),
            rx,
        );

        Arc::new(Self {
            data_link,
            monitor_task: monitor_handle,
            client_peer_transport,
            server_peer_transport,
            active_client_sessions: std::sync::Mutex::new(HashMap::new()),
            pending_incoming_connections: AtomicUsize::new(0),
            next_request_id: AtomicU64::new(1),
            device_unique_id,
            pending_requests,
            connection_update_lock: AsyncMutex::new(()),
        })
    }

    /// Spawns a background task to monitor updates from the L2 data link layer.
    ///
    /// It listens for new socket links, automatically establishes or upgrades the
    /// L4 client peer transport, and broadcasts the update results (success/failure) to waiters.
    fn spawn_data_link_update_monitor(
        client_peer_transport: Arc<dyn ClientPeerTransport>,
        pending_requests: Arc<std::sync::Mutex<Vec<PendingRequest>>>,
        mut rx: mpsc::Receiver<ClientSideLinkResult>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            while let Some(result) = rx.recv().await {
                let request_id = result.request_id;

                // If result.error is Some, we have a failure:
                //   - If result.client_side_link is error, then we have a partial satisfied case.
                //     Resolve high bandwidth with failure, leave low bandwith requests later;
                //   - If result.client_side_link is None, then we have a complete failure.
                //     Resolve all requests with error.
                if let Some(err) = &result.error {
                    if result.client_side_link.is_some() {
                        log::error!("data link update failed with partial fallback: {err}");
                        Self::resolve_pending_requests(
                            &pending_requests,
                            request_id,
                            PendingRequestScope::HighBandwidth,
                            Err(err.clone().into()),
                        );
                    } else {
                        log::error!("data link update failed completely: {err}");
                        Self::resolve_pending_requests(
                            &pending_requests,
                            request_id,
                            PendingRequestScope::All,
                            Err(err.clone().into()),
                        );
                    }
                }

                // The transport layer should always respond to ClientSideLinkResult (even if
                // result.client_side_link is None).
                //   - If the transport layer update succeeds, we resolve all still pending requests.
                //   - If the transport layer update fails, we resolve all pending requests with the
                // transport layer failure.
                match client_peer_transport
                    .update_with_new_socket(result.client_side_link.clone())
                    .await
                {
                    Ok(_) => {
                        Self::resolve_pending_requests(
                            &pending_requests,
                            request_id,
                            PendingRequestScope::All,
                            Ok(()),
                        );
                    }
                    Err(e) => {
                        log::error!("client peer transport update failed: {e}");
                        Self::resolve_pending_requests(
                            &pending_requests,
                            request_id,
                            PendingRequestScope::All,
                            Err(e.into()),
                        );
                    }
                }
            }

            log::error!("data_link_update_monitor loop exited before DeviceSession was dropped! This should NOT happen. Clearing pending requests.");
        })
    }

    /// Triggers an update to the underlying L2 data link and L4 transport layers based on aggregated constraints.
    ///
    /// If `is_bootstrap` is true, it initializes the data link with minimum constraints (LowBandwidth)
    /// to establish a baseline connection for the purpose of binding a migration initiator.
    /// If false, it aggregates the connection constraints from all active client sessions and updates the physical link.
    ///
    /// Returns the unique `RequestId` generated for this update request.
    pub(super) async fn trigger_connection_update(
        self: &Arc<Self>,
        is_bootstrap: bool,
        identity_handle: Option<IdentityHandle>,
        caller_constraint: Option<ConnectionConstraints>,
    ) -> ConnectionUpdateOutcome {
        let _guard = self.connection_update_lock.lock().await;
        self.client_peer_transport.set_identity_handle(identity_handle).await;

        // There could be concurrency trigger_connection_update call for bootstrap, double-Check if this is a bootstrap request but a concurrent task
        // already completed the bootstrap while we were waiting for the lock, short-circuit.
        if is_bootstrap && self.client_peer_transport.active_client_available().await {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Ok(()));
            return ConnectionUpdateOutcome::ConstraintUpdating(rx);
        }

        let constraints_opt = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let active_sessions = self.active_client_sessions.lock().unwrap();
            if is_bootstrap {
                // TODO: support LAN as initial connection.
                // When is_bootstrap is true, we should also use aggregated constraints to update
                // DataLink. DataLink could return LAN if possible, and SessionManager should treat
                // partial success (as long as ClientSideLink is not None) as a success bootstrap.
                Some(ConnectionConstraints::LowBandwidth)
            } else {
                ConnectionConstraints::aggregate(active_sessions.values())
            }
        };

        match constraints_opt {
            Some(c) => {
                let (tx, rx) = oneshot::channel();
                let request_id = self.next_request_id.fetch_add(1, Ordering::SeqCst);
                let queue_constraint = caller_constraint.unwrap_or(c);
                // SAFETY: A poisoned lock is a panic condition and indicates a bug.
                #[allow(clippy::unwrap_used)]
                self.pending_requests.lock().unwrap().push(PendingRequest {
                    request_id,
                    is_bootstrap,
                    trigger_constraint: queue_constraint,
                    result_tx: tx,
                });
                log::info!("trigger_connection_update: request_id={request_id}, constraints={c:?}, queue_constraint={queue_constraint:?}");
                self.data_link.update_connection_constraints(request_id, c).await;
                ConnectionUpdateOutcome::ConstraintUpdating(rx)
            }
            None => {
                self.data_link.disconnect().await;
                ConnectionUpdateOutcome::Disconnecting
            }
        }
    }

    fn resolve_pending_requests(
        pending_requests: &std::sync::Mutex<Vec<PendingRequest>>,
        target_id: RequestId,
        scope: PendingRequestScope,
        result: Result<(), SessionError>,
    ) {
        log::info!(
            "resolve_pending_requests: target_id={target_id}, scope={scope:?}, result={result:?}"
        );
        let requests_to_resolve = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::unwrap_used)]
            let mut pending = pending_requests.lock().unwrap();
            let split_idx = pending.partition_point(|req| req.request_id <= target_id);
            let candidates: Vec<_> = pending.drain(..split_idx).collect();
            let mut to_resolve = Vec::new();
            let mut to_keep = Vec::new();
            for item in candidates {
                // Bootstrap request just needs ANY connection to be established, so we unconditionally
                // resolve bootstrap requests here instead of filtering by their trigger_constraint.
                let should_resolve = item.is_bootstrap
                    || match scope {
                        PendingRequestScope::All => true,
                        PendingRequestScope::LowBandwidth => {
                            matches!(item.trigger_constraint, ConnectionConstraints::LowBandwidth)
                        }
                        PendingRequestScope::HighBandwidth => {
                            matches!(
                                item.trigger_constraint,
                                ConnectionConstraints::HighBandwidth { .. }
                            )
                        }
                    };
                if should_resolve {
                    to_resolve.push(item);
                } else {
                    to_keep.push(item);
                }
            }
            to_keep.append(&mut pending);
            *pending = to_keep;
            to_resolve
        };
        for req in requests_to_resolve {
            let _ = req.result_tx.send(result.clone());
        }
    }

    fn clear_pending_requests(pending_requests: &std::sync::Mutex<Vec<PendingRequest>>) {
        // SAFETY: A poisoned lock is a panic condition and indicates a bug.
        #[allow(clippy::unwrap_used)]
        let remaining_requests = std::mem::take(&mut *pending_requests.lock().unwrap());
        for req in remaining_requests {
            let _ = req.result_tx.send(Err(SessionError::SessionTornDown));
        }
    }
}

impl Drop for DeviceSession {
    fn drop(&mut self) {
        self.monitor_task.abort();
        Self::clear_pending_requests(&self.pending_requests);
        let dl = self.data_link.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            drop(handle.spawn(async move {
                dl.disconnect().await;
            }));
        }
    }
}
