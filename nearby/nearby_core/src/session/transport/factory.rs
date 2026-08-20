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

use super::{ClientPeerTransport, TransportError, TransportFactory};
use crate::api::DeviceToDeviceError;
use crate::api::ServiceId;
use crate::discovery::DeviceUniqueId;
use crate::medium::{IncomingConnectionListener, ServerSocket};
use crate::service_registration::ActiveServiceConfig;
use crate::session::transport::control::requests::ControlRequest;
use crate::session::transport::control::responses::{
    ControlResponse, DeviceInfoResponsePayload, ErrorCode, ErrorResponsePayload,
};
use crate::session::transport::multiplexing_packet_io::MultiplexerHandle;
use crate::session::transport::server_transport::{
    PeerConnectionBundleExt, PeerConnectionWrapper, PeerTransportServerImpl,
};
use crate::session::transport::IncomingPeerConnection;
use crate::session::transport::TlsSecurityContext;
use async_trait::async_trait;
use http3::v2::{Http3Server, Http3ServerEvent};
use http3::{PacketReceiver, PacketSender};
use identity_manager::api::Authentication;
use protobuf::Message;
use protobuf::Serialize;
use std::collections::HashMap;
use std::convert::TryFrom;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};
use up_wire_proto::proto::ControlFrame;

/// Represents an active HTTP/3 server and its underlying socket listener.
/// This struct acts as the core RAII resource manager.
///
/// Lifecycle: Dropped by the background lifecycle management task when the underlying
/// listener becomes inactive AND all its `PeerConnectionWrapper`s have been dropped.
/// When dropped, it initiates asynchronous teardown of both the HTTP/3 server and the
/// physical socket listener.
pub(in crate::session) struct ServerHandle {
    /// The underlying physical socket listener. Stored as an Option to allow taking ownership
    /// during Drop without requiring Arc or Mutex wrappers.
    listener: Option<Box<dyn IncomingConnectionListener>>,
    /// The HTTP/3 server instance.
    http3_server: Arc<dyn Http3Server>,
    /// Background task handle for the server event loop.
    event_loop_task: tokio::task::JoinHandle<()>,
}

impl ServerHandle {
    fn new(
        listener: Box<dyn IncomingConnectionListener>,
        http3_server: Arc<dyn Http3Server>,
        incoming_tx: mpsc::Sender<IncomingPeerConnection>,
        keep_alive_tx: mpsc::Sender<()>,
        mux_handle: Option<MultiplexerHandle>,
    ) -> Self {
        let server = http3_server.clone();
        let event_loop_task = tokio::spawn(async move {
            while let Some(event) = server.next_event().await {
                match event {
                    Http3ServerEvent::OnPeerConnected { peer_connection, auth_status: _ } => {
                        let incoming_tx = incoming_tx.clone();
                        let keep_alive_tx = keep_alive_tx.clone();
                        let physical_socket = mux_handle
                            .as_ref()
                            .and_then(|h| h.take_socket(&peer_connection.peer_info().addr));
                        drop(tokio::spawn(async move {
                            let mut wrapper = PeerConnectionWrapper::new(
                                peer_connection,
                                keep_alive_tx.clone(),
                                physical_socket,
                            );
                            if let Some(device_unique_id) =
                                process_device_info_handshake(&mut wrapper).await
                            {
                                // TODO: get TLS secure context from OnPeerConnected event when supported by http3 library
                                let tls_security_context =
                                    Some(crate::session::transport::auth::TlsSecurityContext {});
                                let incoming_peer = IncomingPeerConnection {
                                    device_unique_id,
                                    connection: wrapper,
                                    tls_security_context,
                                };
                                let _ = incoming_tx.send(incoming_peer).await;
                            } else {
                                log::error!(
                                    "Failed to get device info, aborting the peer connection"
                                );
                            }
                        }));
                    }
                    Http3ServerEvent::OnPeerDisconnected { peer_info, .. } => {
                        // We do not need to explicitly handle disconnection here.
                        // When a peer disconnects, the underlying HTTP/3 server drops the internal channel sender,
                        // causing `peer_connection.next_event()` in `PeerConnectionWrapper` to return `None`.
                        // The wrapper will then gracefully shut down its event loop task.
                        // However, we should make sure to drop any unconsumed socket from mux_handle to prevent leaks
                        // in case the connection failed before OnPeerConnected.
                        if let Some(h) = &mux_handle {
                            let _ = h.take_socket(&peer_info.addr);
                        }
                    }
                }
            }
        });

        Self { listener: Some(listener), http3_server, event_loop_task }
    }
    pub(in crate::session) fn abort_event_loop(&mut self) {
        self.event_loop_task.abort();
    }
    pub(in crate::session) async fn stop_listener(&mut self) {
        if let Some(l) = self.listener.as_mut() {
            l.stop().await;
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        // TODO: negotiate with peer before closing.
        log::info!("ServerHandle dropped (all PeerConnections and active references closed). Initiating teardown.");
        self.abort_event_loop();
        let server = self.http3_server.clone();
        let listener = self.listener.take();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            drop(handle.spawn(async move {
                let _ = server.close(None).await;
                if let Some(mut l) = listener {
                    l.stop().await;
                }
            }));
        }
    }
}

/// Concrete implementation of TransportFactory managing server lifecycles and peer connections.
pub(in crate::session) struct TransportFactoryImpl {
    /// A randomly generated session ID used to identify this client across reconnections.
    /// TODO: Change client identity establishment to use BroadcastInfoRequest.
    /// Once implemented, `local_session_id` can be removed.
    local_session_id: Vec<u8>,
    /// Sender for dispatching incoming peer connections to the session manager.
    incoming_tx: mpsc::Sender<IncomingPeerConnection>,
    /// Receiver for incoming peer connections. Taken during initialization.
    incoming_rx: Option<mpsc::Receiver<IncomingPeerConnection>>,
    /// Tracks the background lifecycle tasks of all spawned servers.
    /// If the `TransportFactoryImpl` is dropped, these tasks are explicitly aborted
    /// to forcefully tear down running servers immediately.
    server_tasks: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
    /// Number of currently active transport servers.
    active_server_count: Arc<AtomicUsize>,
    /// Sender to notify when all transport servers have shut down.
    server_shutdown_tx: mpsc::Sender<()>,
    /// Receiver for the server shutdown notification. Taken during initialization.
    server_shutdown_rx: Option<mpsc::Receiver<()>>,
    /// Receiver for the active service configurations.
    active_service_configs: watch::Receiver<HashMap<ServiceId, ActiveServiceConfig>>,
    /// Authenticator for TLS handshake.
    identity_authenticator: Arc<dyn Authentication>,
}

impl Drop for TransportFactoryImpl {
    fn drop(&mut self) {
        if let Ok(mut tasks) = self.server_tasks.lock() {
            for task in tasks.drain(..) {
                task.abort();
            }
        }
    }
}

#[cfg_attr(test, mockall::automock)]
impl TransportFactoryImpl {
    pub(in crate::session) fn new(
        active_service_configs: watch::Receiver<HashMap<ServiceId, ActiveServiceConfig>>,
        identity_authenticator: Arc<dyn Authentication>,
    ) -> Self {
        let (incoming_tx, incoming_rx) = mpsc::channel(100);
        let (server_shutdown_tx, server_shutdown_rx) = mpsc::channel(10);
        let local_session_id = rand::random::<[u8; 5]>().to_vec();
        Self {
            local_session_id,
            incoming_tx,
            incoming_rx: Some(incoming_rx),
            server_shutdown_tx,
            server_shutdown_rx: Some(server_shutdown_rx),
            server_tasks: Arc::new(Mutex::new(Vec::new())),
            active_server_count: Arc::new(AtomicUsize::new(0)),
            active_service_configs,
            identity_authenticator,
        }
    }
}

#[async_trait]
impl TransportFactory for TransportFactoryImpl {
    fn create_peer_transport_client(
        &self,
        device_unique_id: DeviceUniqueId,
        cleanup_tx: tokio::sync::mpsc::Sender<()>,
    ) -> Box<dyn ClientPeerTransport> {
        Box::new(crate::session::transport::PeerTransportClientImpl::new(
            device_unique_id,
            self.local_session_id.clone(),
            cleanup_tx,
            self.identity_authenticator.clone(),
        ))
    }

    fn create_peer_transport_server(
        &self,
        device_unique_id: DeviceUniqueId,
        cleanup_tx: tokio::sync::mpsc::Sender<()>,
    ) -> Box<dyn crate::session::transport::ServerPeerTransport> {
        Box::new(crate::session::transport::PeerTransportServerImpl::new(
            device_unique_id,
            self.active_service_configs.clone(),
            cleanup_tx,
        ))
    }

    /// Binds a socket listener to an HTTP/3 server and starts its event loop.
    async fn setup_transport_server(
        &self,
        mut listener: Box<dyn IncomingConnectionListener>,
    ) -> Result<(), TransportError> {
        log::info!("TransportFactoryImpl::setup_transport_server called");
        let server_socket = match listener.take_server_socket() {
            Some(socket) => socket,
            None => {
                listener.stop().await;
                return Ok(());
            }
        };

        let (sender, receiver, local_addr, mux_handle): (
            Box<dyn PacketSender>,
            Box<dyn PacketReceiver>,
            SocketAddr,
            Option<MultiplexerHandle>,
        ) = match server_socket {
            ServerSocket::Udp(socket) => {
                // UDP socket lifecycle:
                // The Arc<dyn UdpSocket> is split into a Box<dyn PacketSender> and Box<dyn PacketReceiver>,
                // which are passed into the `http3::v2::new_server_with_packet_io` method below.
                // The Http3Server then takes ownership of these IO objects.
                // When the server closes (e.g. from `ServerHandle::drop()`), it drops these IO objects,
                // automatically closing the UDP socket.
                let local_addr = match socket.local_addr() {
                    Ok(addr) => addr,
                    Err(e) => {
                        listener.stop().await;
                        return Err(TransportError::TransportUnavailable(e.to_string()));
                    }
                };
                (Box::new(socket.clone()), Box::new(socket), local_addr, None)
            }
            ServerSocket::Custom(rx) => {
                let (sender, receiver, handle) =
                    crate::session::transport::multiplexing_packet_io::new(rx);
                let local_addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);
                (Box::new(sender), Box::new(receiver), local_addr, Some(handle))
            }
        };

        let server = match http3::v2::new_server_with_packet_io(
            sender,
            receiver,
            local_addr,
            http3::AuthMode::Unauthenticated,
        ) {
            Ok(server) => server,
            Err(e) => {
                listener.stop().await;
                return Err(TransportError::Http3(Arc::new(e)));
            }
        };
        let server: Arc<dyn Http3Server> = Arc::from(server);

        // Create server handle for the socket and server life cycle management.
        let mut active_state_rx = listener.active_state();
        let (keep_alive_tx, mut keep_alive_rx) = mpsc::channel::<()>(1);
        let handle = ServerHandle::new(
            listener,
            server,
            self.incoming_tx.clone(),
            keep_alive_tx.clone(),
            mux_handle,
        );

        // Start the lifecycle management task for this server.
        // This task ensures the server is kept alive as long as:
        // 1. The listener is still active.
        // 2. There are still active PeerConnections holding the keep-alive token.
        let active_server_count_clone = self.active_server_count.clone();
        let _ = active_server_count_clone.fetch_add(1, Ordering::SeqCst);

        let shutdown_tx = self.server_shutdown_tx.clone();
        let mut handle = handle; // make handle mutable for abort
        let task = tokio::spawn(async move {
            // Wait until the listener becomes inactive
            loop {
                if !*active_state_rx.borrow() {
                    break;
                }
                if active_state_rx.changed().await.is_err() {
                    break;
                }
            }
            log::info!("IncomingConnectionListener is no longer active.");
            // Stop accepting new connections. This also drops the event loop's keep_alive_tx.
            handle.abort_event_loop();
            // Stop the underlying medium listener immediately to prevent new socket connections.
            handle.stop_listener().await;
            // Drop our copy of the keep_alive_tx so the channel can close
            // when all peer connections drop their copies.
            drop(keep_alive_tx);
            // Wait until all PeerConnectionWrappers have been dropped
            let _ = keep_alive_rx.recv().await;
            // Now drop the handle, which cleanly closes the server
            drop(handle);

            // Only notify if this was the last active server
            let prev_count = active_server_count_clone.fetch_sub(1, Ordering::SeqCst);
            if prev_count == 1 {
                let _ = shutdown_tx.try_send(());
            }
        });
        if let Ok(mut tasks) = self.server_tasks.lock() {
            tasks.retain(|t| !t.is_finished());
            tasks.push(task);
        }

        Ok(())
    }

    /// Takes a receiver that emits an event when all http servers shut down.
    fn take_server_shutdown_receiver(&mut self) -> Option<mpsc::Receiver<()>> {
        self.server_shutdown_rx.take()
    }

    /// Returns true if there are any active transport servers (e.g., listening HTTP/3 servers).
    fn has_active_servers(&self) -> bool {
        self.active_server_count.load(Ordering::Relaxed) > 0
    }

    /// Takes the receiver that yields the server-side peer connection.
    fn take_incoming_peer_connection_receiver(
        &mut self,
    ) -> Option<mpsc::Receiver<IncomingPeerConnection>> {
        self.incoming_rx.take()
    }
}

async fn process_device_info_handshake(
    wrapper: &mut PeerConnectionWrapper,
) -> Option<DeviceUniqueId> {
    // Await the first control frame, expecting DeviceInfoRequest
    let mut rx = wrapper.take_inbound_control_frame_rx()?;
    let (session_id, sequence_id, device_info) =
        match tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await {
            Ok(Some(frame)) => {
                let seq_id = frame.sequence_id();
                if let Ok(ControlRequest::DeviceInfo { sequence_id, request }) =
                    ControlRequest::try_from(frame)
                {
                    (request.device_info.session_id.clone(), sequence_id, request.device_info)
                } else {
                    send_error_response_frame(wrapper, seq_id, ErrorCode::InvalidRequest).await;
                    return None;
                }
            }
            _ => {
                send_error_response_frame(wrapper, 1, ErrorCode::Unspecified).await;
                return None;
            }
        };

    wrapper.return_inbound_control_frame_rx(rx);

    // Parse the session ID into BroadcastSessionId
    let broadcast_session_id = {
        let mut buf = [0u8; 5];
        if let Some(slice) = session_id.get(..5) {
            buf.copy_from_slice(slice);
        }
        identity_manager::types::BroadcastSessionId::new(buf)
    };
    let device_unique_id = DeviceUniqueId::Public(broadcast_session_id);

    send_success_response_frame(wrapper, sequence_id, DeviceInfoResponsePayload { device_info })
        .await;

    Some(device_unique_id)
}

async fn send_error_response_frame(
    wrapper: &PeerConnectionWrapper,
    sequence_id: i64,
    error_code: ErrorCode,
) {
    let error_req = ControlResponse::Error(ErrorResponsePayload { error_code });
    let mut err_frame = ControlFrame::from(error_req);
    err_frame.set_sequence_id(sequence_id);
    if let Some(active_conn) = wrapper.active_connection() {
        let bytes = err_frame.serialize().unwrap_or_default();
        if let Err(e) = active_conn.send_control_message(&bytes).await {
            log::error!("Failed to send error response frame: {e}");
        }
    }
}

async fn send_success_response_frame(
    wrapper: &PeerConnectionWrapper,
    sequence_id: i64,
    payload: DeviceInfoResponsePayload,
) {
    let response_req = ControlResponse::DeviceInfo(payload);
    let mut resp_frame = ControlFrame::from(response_req);
    resp_frame.set_sequence_id(sequence_id);
    if let Some(active_conn) = wrapper.active_connection() {
        let bytes = resp_frame.serialize().unwrap_or_default();
        if let Err(e) = active_conn.send_control_message(&bytes).await {
            log::error!("Failed to send success response frame: {e}");
        }
    }
}
