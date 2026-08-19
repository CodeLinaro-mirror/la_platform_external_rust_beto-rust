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

use super::{OutgoingQuicConnection, QuicConnection, TlsAuthStatus};
use crate::api::AuthenticationPolicy;
use crate::medium::ConnectionMedium;
use crate::session::v0_3::transport::client::ClientPeerTransportImpl;
use crate::session::v0_3::transport::control::requests::ClientSessionRequestPayload;
use crate::session::v0_3::transport::control::ControlRequest;
use crate::session::v0_3::transport::{
    AuthContext, ClientPeerTransport, HttpRequestSender, TransportError,
};
use crate::session::SessionError;
use crate::{ClientSessionId, OptimizationProfile};
use async_trait::async_trait;
use http3::v2::Http3ClientEvent;
use http3::{Http3Error, HttpRequest, HttpResponse};
use protobuf::{Parse, Serialize};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};
use unified_protocol_common::ServiceId;
use up_wire_proto::proto::v0_3::ControlFrame;

struct Http3ClientRequestSender {
    client: Arc<dyn http3::v2::Http3Client>,
}

#[async_trait]
impl HttpRequestSender for Http3ClientRequestSender {
    async fn send_request(&self, request: HttpRequest) -> Result<HttpResponse, Http3Error> {
        self.client.send_request(request).await
    }
}

/// Concrete implementation of `OutgoingQuicConnection` managing an `Http3Client`.
pub(crate) struct OutgoingQuicConnectionImpl {
    medium: ConnectionMedium,
    client: Arc<dyn http3::v2::Http3Client>,
    tls_auth_status: TlsAuthStatus,
    active_state_tx: watch::Sender<bool>,
    active_state_rx: watch::Receiver<bool>,
    inbound_control_frame_rx: Mutex<Option<mpsc::Receiver<ControlFrame>>>,
    outbound_control_frame_tx: mpsc::Sender<ControlFrame>,
    event_loop_task: tokio::task::JoinHandle<()>,
    outbound_task: tokio::task::JoinHandle<()>,
}

impl OutgoingQuicConnectionImpl {
    pub(crate) fn new(
        medium: ConnectionMedium,
        client: Arc<dyn http3::v2::Http3Client>,
        tls_auth_status: TlsAuthStatus,
    ) -> Self {
        let (active_state_tx, active_state_rx) = watch::channel(true);
        let (inbound_tx, inbound_rx) = mpsc::channel(64);
        let (outbound_tx, mut outbound_rx) = mpsc::channel::<ControlFrame>(64);

        let client_event_loop = client.clone();
        let active_tx_clone = active_state_tx.clone();
        let event_loop_task = tokio::spawn(async move {
            while let Some(event) = client_event_loop.next_event().await {
                match event {
                    Http3ClientEvent::OnControlMessageReceived(bytes) => {
                        match ControlFrame::parse(&bytes) {
                            Ok(frame) => {
                                let _ = inbound_tx.send(frame).await;
                            }
                            Err(e) => {
                                log::error!(
                                    "OutgoingQuicConnectionImpl: Failed to parse control frame: {e:?}"
                                );
                            }
                        }
                    }
                    Http3ClientEvent::OnDisconnected { reason } => {
                        log::info!("OutgoingQuicConnectionImpl: Client disconnected: {reason:?}");
                        let _ = active_tx_clone.send(false);
                        break;
                    }
                }
            }
            let _ = active_tx_clone.send(false);
        });

        let client_outbound = client.clone();
        let outbound_task = tokio::spawn(async move {
            while let Some(frame) = outbound_rx.recv().await {
                if let Ok(bytes) = frame.serialize() {
                    let bytes_ref: &[u8] = &bytes;
                    if let Err(e) = client_outbound.send_control_message(bytes_ref).await {
                        log::error!(
                            "OutgoingQuicConnectionImpl: Failed to send control message: {e:?}"
                        );
                    }
                }
            }
        });

        Self {
            medium,
            client,
            tls_auth_status,
            active_state_tx,
            active_state_rx,
            inbound_control_frame_rx: Mutex::new(Some(inbound_rx)),
            outbound_control_frame_tx: outbound_tx,
            event_loop_task,
            outbound_task,
        }
    }
}

impl Drop for OutgoingQuicConnectionImpl {
    fn drop(&mut self) {
        log::info!("OutgoingQuicConnectionImpl dropped, canceling tasks and closing client");
        self.event_loop_task.abort();
        self.outbound_task.abort();
        let _ = self.active_state_tx.send(false);
        let client = self.client.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            drop(handle.spawn(async move {
                let _ = client.close(Some(b"OutgoingQuicConnectionImpl dropped")).await;
            }));
        }
    }
}

#[async_trait]
impl QuicConnection for OutgoingQuicConnectionImpl {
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
        self.client
            .export_tls_keying_material(length, label)
            .await
            .map_err(|e| TransportError::InternalError(e.to_string()))
    }
}

#[async_trait]
impl OutgoingQuicConnection for OutgoingQuicConnectionImpl {
    async fn get_client_transport(&self) -> Result<Box<dyn ClientPeerTransport>, SessionError> {
        let sender = Arc::new(Http3ClientRequestSender { client: self.client.clone() });
        Ok(Box::new(ClientPeerTransportImpl::new(sender)))
    }
}
