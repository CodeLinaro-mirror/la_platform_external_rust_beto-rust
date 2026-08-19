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

use super::{IncomingQuicConnection, QuicConnection, TlsAuthStatus};
use crate::medium::ConnectionMedium;
use crate::session::v0_3::transport::server::ServerPeerTransportImpl;
use crate::session::v0_3::transport::{ServerPeerTransport, TransportError};
use crate::session::SessionError;
use async_trait::async_trait;
use http3::v2::{HttpResponder, PeerConnectionEvent};
use http3::HttpRequest;
use protobuf::{Parse, Serialize};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};
use up_wire_proto::proto::v0_3::ControlFrame;

type IncomingHttpRequest = (HttpRequest, Box<dyn HttpResponder>);

/// Concrete implementation of `IncomingQuicConnection` managing a `PeerConnection`.
pub(crate) struct IncomingQuicConnectionImpl {
    medium: ConnectionMedium,
    connection: Arc<dyn http3::v2::PeerConnection>,
    tls_auth_status: TlsAuthStatus,
    active_state_tx: watch::Sender<bool>,
    active_state_rx: watch::Receiver<bool>,
    inbound_control_frame_rx: Mutex<Option<mpsc::Receiver<ControlFrame>>>,
    outbound_control_frame_tx: mpsc::Sender<ControlFrame>,
    incoming_request_rx: Mutex<Option<mpsc::Receiver<IncomingHttpRequest>>>,
    event_loop_task: tokio::task::JoinHandle<()>,
    outbound_task: tokio::task::JoinHandle<()>,
}

impl IncomingQuicConnectionImpl {
    pub(crate) fn new(
        medium: ConnectionMedium,
        connection: Arc<dyn http3::v2::PeerConnection>,
        tls_auth_status: TlsAuthStatus,
    ) -> Self {
        let (active_state_tx, active_state_rx) = watch::channel(true);
        let (inbound_ctrl_tx, inbound_ctrl_rx) = mpsc::channel(64);
        let (outbound_ctrl_tx, mut outbound_ctrl_rx) = mpsc::channel::<ControlFrame>(64);
        let (incoming_request_tx, incoming_request_rx) = mpsc::channel(64);

        let conn_events = connection.clone();
        let active_tx_clone = active_state_tx.clone();
        let event_loop_task = tokio::spawn(async move {
            while let Some(event) = conn_events.next_event().await {
                match event {
                    PeerConnectionEvent::Request { request, responder } => {
                        let _ = incoming_request_tx.send((request, responder)).await;
                    }
                    PeerConnectionEvent::ControlMessageReceived(bytes) => {
                        match ControlFrame::parse(&bytes) {
                            Ok(frame) => {
                                let _ = inbound_ctrl_tx.send(frame).await;
                            }
                            Err(e) => {
                                log::error!(
                                    "IncomingQuicConnectionImpl: Failed to parse control frame: {e:?}"
                                );
                            }
                        }
                    }
                    PeerConnectionEvent::PathEvent(path_ev) => {
                        log::info!("IncomingQuicConnectionImpl: PathEvent received: {path_ev:?}");
                        // TODO: Implement handling for PathEvent.
                    }
                    PeerConnectionEvent::OnDisconnected { reason } => {
                        log::info!(
                            "IncomingQuicConnectionImpl: Peer connection disconnected: {reason:?}"
                        );
                        let _ = active_tx_clone.send(false);
                        break;
                    }
                }
            }
            let _ = active_tx_clone.send(false);
        });

        let conn_outbound = connection.clone();
        let outbound_task = tokio::spawn(async move {
            while let Some(frame) = outbound_ctrl_rx.recv().await {
                if let Ok(bytes) = frame.serialize() {
                    let bytes_ref: &[u8] = &bytes;
                    if let Err(e) = conn_outbound.send_control_message(bytes_ref).await {
                        log::error!(
                            "IncomingQuicConnectionImpl: Failed to send control message: {e:?}"
                        );
                    }
                }
            }
        });

        Self {
            medium,
            connection,
            tls_auth_status,
            active_state_tx,
            active_state_rx,
            inbound_control_frame_rx: Mutex::new(Some(inbound_ctrl_rx)),
            outbound_control_frame_tx: outbound_ctrl_tx,
            incoming_request_rx: Mutex::new(Some(incoming_request_rx)),
            event_loop_task,
            outbound_task,
        }
    }
}

impl Drop for IncomingQuicConnectionImpl {
    fn drop(&mut self) {
        log::info!("IncomingQuicConnectionImpl dropped, canceling tasks");
        self.event_loop_task.abort();
        self.outbound_task.abort();
        let _ = self.active_state_tx.send(false);
    }
}

#[async_trait]
impl QuicConnection for IncomingQuicConnectionImpl {
    fn connection_medium(&self) -> ConnectionMedium {
        self.medium
    }

    fn tls_auth_status(&self) -> TlsAuthStatus {
        self.tls_auth_status.clone()
    }

    fn active_state(&self) -> watch::Receiver<bool> {
        self.active_state_rx.clone()
    }

    fn take_control_frame_rx(&self) -> Option<mpsc::Receiver<ControlFrame>> {
        let mut lock = match self.inbound_control_frame_rx.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        lock.take()
    }

    fn return_control_frame_rx(&self, rx: mpsc::Receiver<ControlFrame>) {
        let mut lock = match self.inbound_control_frame_rx.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *lock = Some(rx);
    }

    async fn send_control_frame(&self, frame: ControlFrame) -> Result<(), TransportError> {
        self.outbound_control_frame_tx
            .send(frame)
            .await
            .map_err(|e| TransportError::InternalError(e.to_string()))
    }

    async fn export_keying_material(
        &self,
        label: &str,
        _context: &[u8],
        length: usize,
    ) -> Result<Vec<u8>, TransportError> {
        self.connection
            .export_tls_keying_material(length, label)
            .await
            .map_err(|e| TransportError::InternalError(e.to_string()))
    }
}

#[async_trait]
impl IncomingQuicConnection for IncomingQuicConnectionImpl {
    async fn get_server_transport(
        &self,
    ) -> Result<Option<Box<dyn ServerPeerTransport>>, SessionError> {
        let mut req_rx_guard = match self.incoming_request_rx.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };

        if let Some(req_rx) = req_rx_guard.take() {
            Ok(Some(Box::new(ServerPeerTransportImpl::new(req_rx))))
        } else {
            Ok(None)
        }
    }
}
