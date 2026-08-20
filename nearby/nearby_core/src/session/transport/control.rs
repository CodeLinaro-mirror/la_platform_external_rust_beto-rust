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
#![allow(clippy::expect_used)]

use crate::session::data_link::{
    AdhocWifiCapabilities, AdhocWifiCredentials, AdhocWifiInviteResult, AdhocWifiNegotiationResult,
    LowPowerMigrationResult, MediumMigrationInitiator, MediumMigrationResponder, WifiInfraSta,
};
use crate::session::transport::{TransportError, TransportReadiness};
use async_trait::async_trait;
use identity_manager::types::BroadcastSessionId;
use std::collections::HashMap;
use std::io::Error;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;
use up_wire_proto::proto::ControlFrame;
pub(in crate::session) type ControlSequenceId = i64;

pub(in crate::session) mod medium_migration;
pub(in crate::session) mod requests;
pub(in crate::session) mod responses;

pub(in crate::session) use medium_migration::*;
pub(in crate::session) use requests::*;
pub(in crate::session) use responses::*;

pub(in crate::session) fn format_control_frame(frame: &ControlFrame) -> String {
    if let Ok(req) = ControlRequest::try_from(frame.clone()) {
        format!("Request({req:?})")
    } else if let Ok(resp) = ControlResponse::try_from(frame.clone()) {
        format!("Response({resp:?})")
    } else {
        format!("ControlFrame(seq_id={})", frame.sequence_id())
    }
}

#[derive(Clone)]
pub(in crate::session) struct ControlChannel {
    sender: mpsc::Sender<ControlFrame>,
    response_listeners:
        Arc<std::sync::Mutex<HashMap<ControlSequenceId, oneshot::Sender<ControlResponse>>>>,
    request_handlers:
        Arc<std::sync::Mutex<HashMap<ControlRequestType, mpsc::Sender<ControlRequest>>>>,
    _dispatcher_task: Arc<tokio::task::JoinHandle<()>>,
}

impl ControlChannel {
    pub(in crate::session) fn new(
        sender: mpsc::Sender<ControlFrame>,
        receiver: mpsc::Receiver<ControlFrame>,
    ) -> Self {
        let response_listeners: Arc<
            std::sync::Mutex<HashMap<ControlSequenceId, oneshot::Sender<ControlResponse>>>,
        > = Arc::new(std::sync::Mutex::new(HashMap::new()));
        let request_handlers: Arc<
            std::sync::Mutex<HashMap<ControlRequestType, mpsc::Sender<ControlRequest>>>,
        > = Arc::new(std::sync::Mutex::new(HashMap::new()));

        let response_listeners_clone = response_listeners.clone();
        let request_handlers_clone = request_handlers.clone();

        let mut receiver = receiver;
        let dispatcher_task = tokio::spawn(async move {
            while let Some(frame) = receiver.recv().await {
                log::info!("ControlChannel dispatcher: Received {}", format_control_frame(&frame));
                let seq_id = frame.sequence_id();
                match ControlResponse::try_from(frame.clone()) {
                    Ok(response) => {
                        // Safety: The mutex is only locked briefly to retrieve listeners and is not held across panic boundaries, so it cannot be poisoned.
                        let mut listeners =
                            response_listeners_clone.lock().expect("Mutex should not be poisoned");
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
                                    let handlers = request_handlers_clone
                                        .lock()
                                        .expect("Mutex should not be poisoned");
                                    handlers.get(&req_type).cloned()
                                };
                                if let Some(tx) = tx_opt {
                                    if let Err(e) = tx.send(request).await {
                                        log::error!("ControlChannel dispatcher: Failed to send request to handler: {e:?}");
                                    }
                                } else {
                                    log::warn!("ControlChannel dispatcher: No handler found for request type {req_type:?}");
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
            sender,
            response_listeners,
            request_handlers,
            _dispatcher_task: Arc::new(dispatcher_task),
        }
    }

    pub(in crate::session) fn register_response_listener(
        &self,
        control_sequence_id: ControlSequenceId,
    ) -> oneshot::Receiver<ControlResponse> {
        let (tx, rx) = oneshot::channel();
        // Safety: The mutex is only locked briefly to insert a listener and is not held across panic boundaries, so it cannot be poisoned.
        let mut listeners = self.response_listeners.lock().expect("Mutex should not be poisoned");
        let _ = listeners.insert(control_sequence_id, tx);
        rx
    }

    pub(in crate::session) fn remove_response_listener(
        &self,
        control_sequence_id: ControlSequenceId,
    ) {
        // Safety: The mutex is only locked briefly to remove a listener and is not held across panic boundaries, so it cannot be poisoned.
        let mut listeners = self.response_listeners.lock().expect("Mutex should not be poisoned");
        let _ = listeners.remove(&control_sequence_id);
    }

    pub(in crate::session) fn register_request_handler(
        &self,
        control_request_type: ControlRequestType,
    ) -> mpsc::Receiver<ControlRequest> {
        let (tx, rx) = mpsc::channel(64);
        // Safety: The mutex is only locked briefly to insert a handler and is not held across panic boundaries, so it cannot be poisoned.
        let mut handlers = self.request_handlers.lock().expect("Mutex should not be poisoned");
        let _ = handlers.insert(control_request_type, tx);
        rx
    }

    pub(in crate::session) async fn send_frame(
        &self,
        frame: ControlFrame,
    ) -> Result<(), TransportError> {
        log::info!("ControlChannel sending frame: {}", format_control_frame(&frame));
        self.sender.send(frame).await.map_err(|e| {
            TransportError::ConnectionBroken(format!(
                "Control channel closed while sending frame: {e}"
            ))
        })
    }

    pub(in crate::session) async fn set_request_and_await_response(
        &self,
        control_sequence_id: Option<ControlSequenceId>,
        request: ControlRequest,
        timeout: Duration,
    ) -> Result<ControlResponse, TransportError> {
        let seq_id = control_sequence_id.unwrap_or_else(|| rand::random::<i64>() | 1);

        let rx = self.register_response_listener(seq_id);

        let req_type = request.request_type();
        let mut frame = ControlFrame::try_from(request)
            .map_err(|e| TransportError::UnknownControlMessage(e.to_string()))?;
        frame.set_sequence_id(seq_id);

        if self.sender.send(frame).await.is_err() {
            self.remove_response_listener(seq_id);
            return Err(TransportError::ConnectionBroken(
                "Failed to transmit control frame".to_string(),
            ));
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(response)) => {
                if let ControlResponse::Error(err) = &response {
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

#[allow(clippy::panic, clippy::unwrap_used)]
#[cfg(test)]
mod tests;
