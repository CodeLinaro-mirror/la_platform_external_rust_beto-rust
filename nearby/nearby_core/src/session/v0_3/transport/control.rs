// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

mod auth;
mod broadcast;
mod requests;
mod responses;
mod save_device;
mod session;
mod version;

pub(crate) use auth::*;
pub(crate) use broadcast::*;
pub(crate) use requests::*;
pub(crate) use responses::*;
pub(crate) use save_device::*;
pub(crate) use session::*;
pub(crate) use version::*;

pub(crate) type ControlSequenceId = i64;

use crate::session::v0_3::transport::quic_connection::{
    IncomingQuicConnection, OutgoingQuicConnection,
};
use crate::session::v0_3::transport::TransportError;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use up_wire_proto::proto::v0_3::ControlFrame;

pub(crate) fn format_control_frame(frame: &ControlFrame) -> String {
    if let Ok(req) = ControlRequest::try_from(frame.clone()) {
        format!("Request({req:?})")
    } else if let Ok(resp) = ControlResponse::try_from(frame.clone()) {
        format!("Response({resp:?})")
    } else {
        format!("ControlFrame(seq_id={})", frame.sequence_id())
    }
}

type ResponseListenersMap =
    Arc<std::sync::Mutex<HashMap<ControlSequenceId, oneshot::Sender<ControlResponse>>>>;
type RequestHandlersMap = Arc<
    std::sync::Mutex<HashMap<ControlRequestType, mpsc::Sender<(ControlRequest, FrameDirection)>>>,
>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FrameDirection {
    Incoming,
    Outgoing,
}

/// A control channel delegating outgoing requests and incoming responses.
pub(crate) struct ControlChannel {
    outgoing_conn: Arc<std::sync::Mutex<Option<Arc<dyn OutgoingQuicConnection>>>>,
    incoming_conn: Arc<std::sync::Mutex<Option<Arc<dyn IncomingQuicConnection>>>>,
    merged_tx: mpsc::Sender<(FrameDirection, ControlFrame)>,
    response_listeners: ResponseListenersMap,
    request_handlers: RequestHandlersMap,
    _dispatcher_task: Arc<tokio::task::JoinHandle<()>>,
}

impl ControlChannel {
    pub(crate) fn new(
        outgoing_conn: Option<Arc<dyn OutgoingQuicConnection>>,
        incoming_conn: Option<Arc<dyn IncomingQuicConnection>>,
    ) -> Self {
        let (merged_tx, mut merged_rx) = mpsc::channel::<(FrameDirection, ControlFrame)>(128);

        let outgoing_slot = Arc::new(std::sync::Mutex::new(outgoing_conn.clone()));
        let incoming_slot = Arc::new(std::sync::Mutex::new(incoming_conn.clone()));

        if let Some(out) = outgoing_conn {
            Self::spawn_forwarder_outgoing(&merged_tx, out.as_ref());
        }

        if let Some(inc) = incoming_conn {
            Self::spawn_forwarder_incoming(&merged_tx, inc.as_ref());
        }

        let response_listeners: ResponseListenersMap =
            Arc::new(std::sync::Mutex::new(HashMap::new()));
        let request_handlers: RequestHandlersMap = Arc::new(std::sync::Mutex::new(HashMap::new()));

        let response_listeners_clone = response_listeners.clone();
        let request_handlers_clone = request_handlers.clone();

        // The unified dispatcher task
        let dispatcher_task = tokio::spawn(async move {
            while let Some((direction, frame)) = merged_rx.recv().await {
                log::info!("ControlChannel dispatcher: Received {}", format_control_frame(&frame));
                let seq_id = frame.sequence_id();
                match ControlResponse::try_from(frame.clone()) {
                    Ok(response) => {
                        // Safety: The mutex is only locked briefly to retrieve listeners and is not held across panic boundaries, so it cannot be poisoned.
                        #[allow(clippy::unwrap_used)]
                        let mut listeners = response_listeners_clone.lock().unwrap();
                        if let Some(tx) = listeners.remove(&seq_id) {
                            if let Err(e) = tx.send(response) {
                                log::error!("ControlChannel dispatcher: Failed to send response to listener: {e:?}");
                            }
                        } else {
                            log::warn!(
                                "ControlChannel dispatcher: No listener found for seq_id={seq_id}"
                            );
                        }
                    }
                    Err(resp_err) => {
                        match ControlRequest::try_from(frame.clone()) {
                            Ok(request) => {
                                let req_type = request.request_type();
                                let tx_opt = {
                                    // Safety: The mutex is only locked briefly to retrieve handlers and is not held across panic boundaries, so it cannot be poisoned.
                                    #[allow(clippy::unwrap_used)]
                                    let handlers = request_handlers_clone.lock().unwrap();
                                    handlers.get(&req_type).cloned()
                                };
                                if let Some(tx) = tx_opt {
                                    if let Err(e) = tx.send((request, direction)).await {
                                        log::error!("ControlChannel dispatcher: Failed to send request to handler: {e:?}");
                                    }
                                } else {
                                    log::warn!(
                                        "ControlChannel dispatcher: No handler found for request type {req_type:?}"
                                    );
                                }
                            }
                            Err(req_err) => {
                                log::error!(
                                    "Failed to parse frame as response ({resp_err:?}) or request ({req_err:?})"
                                );
                            }
                        }
                    }
                }
            }
        });

        Self {
            outgoing_conn: outgoing_slot,
            incoming_conn: incoming_slot,
            merged_tx,
            response_listeners,
            request_handlers,
            _dispatcher_task: Arc::new(dispatcher_task),
        }
    }

    pub(crate) fn add_outgoing(&self, conn: Arc<dyn OutgoingQuicConnection>) {
        Self::spawn_forwarder_outgoing(&self.merged_tx, conn.as_ref());
        // Safety: The mutex is only locked briefly to insert an outgoing connection and is not held across panic boundaries, so it cannot be poisoned.
        #[allow(clippy::unwrap_used)]
        let mut slot = self.outgoing_conn.lock().unwrap();
        *slot = Some(conn);
    }

    pub(crate) fn add_incoming(&self, conn: Arc<dyn IncomingQuicConnection>) {
        Self::spawn_forwarder_incoming(&self.merged_tx, conn.as_ref());
        // Safety: The mutex is only locked briefly to insert an incoming connection and is not held across panic boundaries, so it cannot be poisoned.
        #[allow(clippy::unwrap_used)]
        let mut slot = self.incoming_conn.lock().unwrap();
        *slot = Some(conn);
    }

    fn spawn_forwarder_incoming(
        merged_tx: &mpsc::Sender<(FrameDirection, ControlFrame)>,
        conn: &dyn IncomingQuicConnection,
    ) {
        if let Some(mut rx) = conn.take_control_frame_rx() {
            let tx = merged_tx.clone();
            drop(tokio::spawn(async move {
                while let Some(frame) = rx.recv().await {
                    if tx.send((FrameDirection::Incoming, frame)).await.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    fn spawn_forwarder_outgoing(
        merged_tx: &mpsc::Sender<(FrameDirection, ControlFrame)>,
        conn: &dyn OutgoingQuicConnection,
    ) {
        if let Some(mut rx) = conn.take_control_frame_rx() {
            let tx = merged_tx.clone();
            drop(tokio::spawn(async move {
                while let Some(frame) = rx.recv().await {
                    if tx.send((FrameDirection::Outgoing, frame)).await.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    pub(crate) fn register_response_listener(
        &self,
        control_sequence_id: ControlSequenceId,
    ) -> oneshot::Receiver<ControlResponse> {
        let (tx, rx) = oneshot::channel();
        // Safety: The mutex is only locked briefly to insert a listener and is not held across panic boundaries, so it cannot be poisoned.
        #[allow(clippy::unwrap_used)]
        let mut listeners = self.response_listeners.lock().unwrap();
        let _ = listeners.insert(control_sequence_id, tx);
        rx
    }

    pub(crate) fn remove_response_listener(&self, control_sequence_id: ControlSequenceId) {
        // Safety: The mutex is only locked briefly to remove a listener and is not held across panic boundaries, so it cannot be poisoned.
        #[allow(clippy::unwrap_used)]
        let mut listeners = self.response_listeners.lock().unwrap();
        let _ = listeners.remove(&control_sequence_id);
    }

    pub(crate) fn register_request_handler(
        &self,
        control_request_type: ControlRequestType,
    ) -> mpsc::Receiver<(ControlRequest, FrameDirection)> {
        let (tx, rx) = mpsc::channel(64);
        // Safety: The mutex is only locked briefly to insert a handler and is not held across panic boundaries, so it cannot be poisoned.
        #[allow(clippy::unwrap_used)]
        let mut handlers = self.request_handlers.lock().unwrap();
        let _ = handlers.insert(control_request_type, tx);
        rx
    }

    async fn send_on_direction(
        &self,
        dir: FrameDirection,
        frame: &ControlFrame,
    ) -> Result<(), TransportError> {
        match dir {
            FrameDirection::Incoming => {
                // Safety: The mutex is only locked briefly to clone the connection handle and is not held across panic boundaries, so it cannot be poisoned.
                #[allow(clippy::unwrap_used)]
                let conn_opt = self.incoming_conn.lock().unwrap().clone();
                if let Some(inc) = conn_opt {
                    match inc.send_control_frame(frame.clone()).await {
                        Ok(()) => return Ok(()),
                        Err(_) => {
                            // Automatically evict broken handle
                            // Safety: The mutex is only locked briefly to evict a broken handle and is not held across panic boundaries, so it cannot be poisoned.
                            #[allow(clippy::unwrap_used)]
                            let mut slot = self.incoming_conn.lock().unwrap();
                            *slot = None;
                        }
                    }
                }
            }
            FrameDirection::Outgoing => {
                // Safety: The mutex is only locked briefly to clone the connection handle and is not held across panic boundaries, so it cannot be poisoned.
                #[allow(clippy::unwrap_used)]
                let conn_opt = self.outgoing_conn.lock().unwrap().clone();
                if let Some(out) = conn_opt {
                    match out.send_control_frame(frame.clone()).await {
                        Ok(()) => return Ok(()),
                        Err(_) => {
                            // Automatically evict broken handle
                            // Safety: The mutex is only locked briefly to evict a broken handle and is not held across panic boundaries, so it cannot be poisoned.
                            #[allow(clippy::unwrap_used)]
                            let mut slot = self.outgoing_conn.lock().unwrap();
                            *slot = None;
                        }
                    }
                }
            }
        }
        Err(TransportError::ConnectionBroken("Direction unavailable or inactive".into()))
    }

    /// Sends a request, prioritizing outgoing connection with fallback to incoming.
    pub(crate) async fn send_request(&self, request: ControlRequest) -> Result<(), TransportError> {
        let frame = ControlFrame::try_from(request)
            .map_err(|e| TransportError::UnknownControlMessage(e.to_string()))?;
        log::info!("ControlChannel sending request: {}", format_control_frame(&frame));
        if self.send_on_direction(FrameDirection::Outgoing, &frame).await.is_ok() {
            return Ok(());
        }
        if self.send_on_direction(FrameDirection::Incoming, &frame).await.is_ok() {
            return Ok(());
        }
        Err(TransportError::ConnectionBroken(
            "No active connection direction available to send request".into(),
        ))
    }

    /// Sends a response frame, prioritizing target_direction with fallback to the opposite connection.
    pub(crate) async fn send_response(
        &self,
        response: ControlResponse,
        target_direction: Option<FrameDirection>,
    ) -> Result<(), TransportError> {
        let frame = ControlFrame::from(response);
        log::info!(
            "ControlChannel sending response: {} (target={:?})",
            format_control_frame(&frame),
            target_direction
        );
        let (primary_dir, fallback_dir) = match target_direction {
            Some(FrameDirection::Outgoing) => (FrameDirection::Outgoing, FrameDirection::Incoming),
            Some(FrameDirection::Incoming) | None => {
                (FrameDirection::Incoming, FrameDirection::Outgoing)
            }
        };

        if self.send_on_direction(primary_dir, &frame).await.is_ok() {
            return Ok(());
        }
        if self.send_on_direction(fallback_dir, &frame).await.is_ok() {
            return Ok(());
        }

        Err(TransportError::ConnectionBroken(
            "No active connection direction available to send response".into(),
        ))
    }

    pub(crate) async fn set_request_and_await_response(
        &self,
        request: ControlRequest,
        timeout: Duration,
    ) -> Result<ControlResponse, TransportError> {
        let seq_id = request.sequence_id;

        let rx = self.register_response_listener(seq_id);
        let req_type = request.request_type();

        if self.send_request(request).await.is_err() {
            self.remove_response_listener(seq_id);
            return Err(TransportError::ConnectionBroken(
                "Failed to transmit control frame".to_string(),
            ));
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(response)) => {
                if let ControlResponsePayload::Error(err) = &response.payload {
                    return Err(TransportError::InternalError(format!(
                        "Control request failed with error code: {:?}",
                        err.error_code
                    )));
                }
                if response.matches_request_type(req_type) {
                    Ok(response)
                } else {
                    Err(TransportError::InternalError(format!(
                        "Received unexpected response type: {response:?} for the given request type: {req_type:?}"
                    )))
                }
            }
            Ok(Err(_)) => Err(TransportError::ConnectionBroken(
                "Control channel closed while awaiting response".to_string(),
            )),
            Err(_) => {
                self.remove_response_listener(seq_id);
                Err(TransportError::InternalError("Control request timed out".to_string()))
            }
        }
    }
}
