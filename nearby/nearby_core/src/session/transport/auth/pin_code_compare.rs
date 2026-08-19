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

use crate::session::transport::control::requests::ControlRequest;
use crate::session::transport::control::AuthenticationRequestPayload;
use crate::session::transport::control::AuthenticationResponsePayload;
use crate::session::transport::control::ControlChannel;
use crate::session::transport::control::ControlResponse;
use crate::session::transport::TransportError;
use crypto_provider::hkdf::Hkdf;
use crypto_provider::CryptoProvider;
use rand::{thread_rng, Rng};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio::sync::watch;
use tokio::task::{self, JoinHandle};
use up_wire_proto::proto::ControlFrame;

// For client_pin_generation
use crate::session::transport::client_transport::ActiveClient;

// For server_pin_generation
use crate::session::transport::control::requests::ControlRequestType;
use crate::session::transport::control::responses::ErrorCode;
use crate::session::transport::control::ErrorResponsePayload;
use crate::session::transport::server_transport::{
    PeerConnectionBundle, PeerConnectionBundleExt, ServerTransportState,
};
use crypto_provider_default::CryptoProviderImpl;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::session::transport) enum PinCompareInitiatorEvent {
    FinishPinCompareReceived { sequence_id: i64, approved: bool },
    ProtocolError,
}

pub(in crate::session) struct PinCodeCompareInitiator {
    task_handle: JoinHandle<()>,
}

impl Drop for PinCodeCompareInitiator {
    fn drop(&mut self) {
        self.task_handle.abort();
    }
}

impl PinCodeCompareInitiator {
    pub(in crate::session::transport) fn new(
        sequence_id: i64,
        control_channel: ControlChannel,
        event_tx: mpsc::Sender<PinCompareInitiatorEvent>,
    ) -> Self {
        let auth_req_rx =
            control_channel.register_request_handler(ControlRequestType::Authentication);
        let task_handle = tokio::spawn(async move {
            Self::pin_compare_initiator_loop(sequence_id, auth_req_rx, control_channel, event_tx)
                .await;
        });
        Self { task_handle }
    }

    async fn pin_compare_initiator_loop(
        sequence_id: i64,
        // TODO: split register_request_handler's input ControlRequestType to fine grained types
        mut auth_req_rx: mpsc::Receiver<ControlRequest>,
        control_channel: ControlChannel,
        event_tx: mpsc::Sender<PinCompareInitiatorEvent>,
    ) {
        // This is for receiving the FinishPinCompare response.
        while let Some(req) = auth_req_rx.recv().await {
            match req {
                ControlRequest::Authentication {
                    sequence_id: req_sequence_id,
                    request: AuthenticationRequestPayload::FinishPinCompare { approved },
                } => {
                    if req_sequence_id != sequence_id {
                        log::warn!("pin code compare initiator: sequence id mismatched.");
                        let _ = event_tx.send(PinCompareInitiatorEvent::ProtocolError).await;
                        break;
                    }

                    let resp = ControlResponse::Authentication(
                        AuthenticationResponsePayload::FinishPinCompare { approved },
                    );
                    let mut frame = ControlFrame::from(resp);
                    frame.set_sequence_id(req_sequence_id);
                    if let Err(e) = control_channel.send_frame(frame).await {
                        log::warn!("pin code compare initiator: failed to send response: {e:?}");
                    }

                    let _ = event_tx
                        .send(PinCompareInitiatorEvent::FinishPinCompareReceived {
                            sequence_id: req_sequence_id,
                            approved,
                        })
                        .await;
                }
                other => {
                    log::warn!(
                        "pin code compare initiator: received unexpected request: {other:?}"
                    );
                    let _ = event_tx.send(PinCompareInitiatorEvent::ProtocolError).await;
                    break;
                }
            }
        }
    }

    pub(in crate::session::transport) async fn client_pin_generation<C: CryptoProvider>(
        &mut self,
        connection: ActiveClient,
        control_channel: ControlChannel,
        sequence_id: i64,
        unsecured_metadata: Option<&[u8]>,
    ) -> Result<(String, String), TransportError> {
        let tls_binder = match &connection {
            Some(client_wrapper) => client_wrapper
                .client()
                .export_tls_keying_material(32, "UP_PinBinder")
                .await
                .map_err(|e| TransportError::AuthenticationFailed(e.to_string()))?,
            None => {
                return Err(TransportError::TransportUnavailable(
                    "No active client connection".into(),
                ))
            }
        };
        let initiator_nonce = generate_nonce();

        // Sends InitiatePinCompare request to peer and gets responder_unsecured_metadata and
        // responder_nonce_commitment.
        log::info!("client_pin_generation: sending InitiatePinCompare");
        let initiator_unsecured_metadata =
            match String::from_utf8(unsecured_metadata.unwrap_or_default().to_vec()) {
                Ok(s) => s,
                Err(e) => {
                    log::warn!("Failed to convert unsecured metadata to UTF-8: {e}");
                    String::new()
                }
            };
        let initiate_pin_compare_request = ControlRequest::Authentication {
            sequence_id,
            request: AuthenticationRequestPayload::InitiatePinCompare {
                initiator_unsecured_metadata,
            },
        };
        let resp = control_channel
            .set_request_and_await_response(
                Some(sequence_id),
                initiate_pin_compare_request,
                std::time::Duration::from_secs(5),
            )
            .await?;
        log::info!("client_pin_generation: got InitiatePinCompare response");
        let (responder_unsecured_metadata, responder_nonce_commitment) = match resp {
            ControlResponse::Authentication(
                AuthenticationResponsePayload::InitiatePinCompare {
                    responder_unsecured_metadata,
                    responder_nonce_commitment,
                },
            ) => (responder_unsecured_metadata, responder_nonce_commitment),
            _ => {
                return Err(TransportError::AuthenticationFailed(
                    "Failed to initiate PIN compare".into(),
                ))
            }
        };

        // Sends ContinuePinCompare request to peer and gets responder_nonce.
        log::info!("client_pin_generation: sending ContinuePinCompare");
        let continue_pin_compare_request = ControlRequest::Authentication {
            sequence_id,
            request: AuthenticationRequestPayload::ContinuePinCompare {
                initiator_nonce: initiator_nonce.clone(),
            },
        };
        let resp = control_channel
            .set_request_and_await_response(
                Some(sequence_id),
                continue_pin_compare_request,
                std::time::Duration::from_secs(5),
            )
            .await?;
        log::info!("client_pin_generation: got ContinuePinCompare response");
        let responder_nonce = match resp {
            ControlResponse::Authentication(
                AuthenticationResponsePayload::ContinuePinCompare { responder_nonce },
            ) => responder_nonce,
            _ => {
                return Err(TransportError::AuthenticationFailed(
                    "Failed to continue PIN compare".into(),
                ))
            }
        };

        // Verifies commitment
        let expected_commitment = calculate_commitment::<C>(&tls_binder, &responder_nonce);
        if responder_nonce_commitment != expected_commitment {
            return Err(TransportError::AuthenticationFailed("PIN commitment mismatch".into()));
        }
        let pin_code = derive_pin::<C>(&tls_binder, &initiator_nonce, &responder_nonce);
        Ok((pin_code, responder_unsecured_metadata))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::session::transport) enum PinCompareResponderEvent {
    PinCodeGenerated { sequence_id: i64, pin_code: String, peer_unsecured_metadata: String },
    FinishPinCompareReceived { sequence_id: i64, approved: bool },
    ProtocolError,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
enum PinCompareResponderState {
    ExpectingInitiatePinCompare,
    ExpectingContinuePinCompare {
        responder_nonce: Vec<u8>,
        tls_binder: Vec<u8>,
        initiator_unsecured_metadata: String,
    },
    ExpectingFinishPinCompare,
    Done,
    Error,
}

struct StateContext {
    // The sequence id has to be the same for the whole PinCompare dance.
    sequence_id: Option<i64>,
    // For generating tls binder.
    state_rx: watch::Receiver<ServerTransportState>,
    // For sending responses.
    control_channel: ControlChannel,
    // For reporting events.
    event_tx: mpsc::Sender<PinCompareResponderEvent>,
    // Responder's unsecured metadata.
    unsecured_metadata: Option<String>,
}

impl Drop for PinCodeCompareResponder {
    fn drop(&mut self) {
        self.task_handle.abort();
    }
}

pub(in crate::session::transport) struct PinCodeCompareResponder {
    task_handle: JoinHandle<()>,
}

impl PinCodeCompareResponder {
    pub(in crate::session::transport) fn new(
        auth_req_rx: mpsc::Receiver<ControlRequest>,
        state_rx: watch::Receiver<ServerTransportState>,
        control_channel: ControlChannel,
        event_tx: mpsc::Sender<PinCompareResponderEvent>,
        unsecured_metadata: Option<Vec<u8>>,
    ) -> Self {
        let local_unsecured_metadata =
            unsecured_metadata.and_then(|bytes| match String::from_utf8(bytes) {
                Ok(s) => Some(s),
                Err(e) => {
                    log::warn!("Failed to convert local unsecured metadata to UTF-8: {e}");
                    None
                }
            });

        let task_handle = tokio::spawn(async move {
            Self::pin_compare_responder_fsm(
                auth_req_rx,
                state_rx,
                control_channel,
                event_tx,
                local_unsecured_metadata,
            )
            .await;
        });
        Self { task_handle }
    }

    async fn pin_compare_responder_fsm(
        mut auth_req_rx: mpsc::Receiver<ControlRequest>,
        state_rx: watch::Receiver<ServerTransportState>,
        control_channel: ControlChannel,
        event_tx: mpsc::Sender<PinCompareResponderEvent>,
        // responder's unsecured metadata.
        unsecured_metadata: Option<String>,
    ) {
        let mut context = StateContext {
            sequence_id: None,
            state_rx,
            control_channel,
            event_tx,
            unsecured_metadata,
        };
        let mut state = PinCompareResponderState::ExpectingInitiatePinCompare;

        while let Some(auth_req) = auth_req_rx.recv().await {
            let (sequence_id, request) = match auth_req {
                ControlRequest::Authentication { sequence_id, request } => (sequence_id, request),
                _ => {
                    Self::protocol_error(
                        &mut context,
                        "pin_compare_responder: unknown request type",
                    )
                    .await;
                    break;
                }
            };
            if context.sequence_id.is_none() {
                if matches!(request, AuthenticationRequestPayload::InitiatePinCompare { .. }) {
                    context.sequence_id = Some(sequence_id);
                } else {
                    Self::protocol_error(
                        &mut context,
                        "pin_compare_responder: expected InitiatePinCompare request",
                    )
                    .await;
                    break;
                }
            } else if context.sequence_id != Some(sequence_id) {
                Self::protocol_error(&mut context, "pin_compare_responder: sequence id mismatched")
                    .await;
                break;
            }

            state = match (state, request) {
                (
                    PinCompareResponderState::ExpectingInitiatePinCompare,
                    AuthenticationRequestPayload::InitiatePinCompare {
                        initiator_unsecured_metadata,
                    },
                ) => {
                    Self::handle_initiate_pin_compare(&mut context, initiator_unsecured_metadata)
                        .await
                }
                (
                    PinCompareResponderState::ExpectingContinuePinCompare {
                        responder_nonce,
                        tls_binder,
                        initiator_unsecured_metadata,
                    },
                    AuthenticationRequestPayload::ContinuePinCompare { initiator_nonce },
                ) => {
                    Self::handle_continue_pin_compare(
                        &mut context,
                        responder_nonce,
                        tls_binder,
                        initiator_unsecured_metadata,
                        initiator_nonce,
                    )
                    .await
                }
                (
                    PinCompareResponderState::ExpectingFinishPinCompare,
                    AuthenticationRequestPayload::FinishPinCompare { approved },
                ) => Self::handle_finish_pin_compare(&mut context, approved).await,
                (state, request) => {
                    Self::protocol_error(
                        &mut context,
                        &format!(
                            "pin_compare_responder: unexpected state, expected {state:?}, received {request:?}"
                        ),
                    )
                    .await;
                    PinCompareResponderState::Error
                }
            };
            match state {
                PinCompareResponderState::Done => break,
                PinCompareResponderState::Error => break,
                _ => {}
            };
        }
    }

    /// Reports a protocol error.
    async fn protocol_error(context: &mut StateContext, error_message: &str) {
        log::error!("{error_message}");
        let _ = context.event_tx.send(PinCompareResponderEvent::ProtocolError).await;
    }

    async fn handle_initiate_pin_compare(
        context: &mut StateContext,
        initiator_unsecured_metadata: String,
    ) -> PinCompareResponderState {
        let connection_opt = context.state_rx.borrow().connection();
        if let Some(connection) = connection_opt {
            match Self::server_pin_generation_step1::<CryptoProviderImpl>(connection).await {
                Ok((responder_nonce, commitment, tls_binder)) => {
                    let resp = ControlResponse::Authentication(
                        AuthenticationResponsePayload::InitiatePinCompare {
                            responder_unsecured_metadata: context
                                .unsecured_metadata
                                .clone()
                                .unwrap_or_default(),
                            responder_nonce_commitment: commitment,
                        },
                    );
                    let mut frame = ControlFrame::from(resp);
                    frame.set_sequence_id(context.sequence_id.unwrap_or_default());
                    if context.control_channel.send_frame(frame).await.is_ok() {
                        PinCompareResponderState::ExpectingContinuePinCompare {
                            responder_nonce,
                            tls_binder,
                            initiator_unsecured_metadata,
                        }
                    } else {
                        Self::protocol_error(
                            context,
                            "pin_compare_responder: failed to send InitiatePinCompare response",
                        )
                        .await;
                        PinCompareResponderState::Error
                    }
                }
                Err(e) => {
                    Self::protocol_error(
                        context,
                        format!("pin_compare_responder: step1 failed: {e:?}").as_str(),
                    )
                    .await;
                    PinCompareResponderState::Error
                }
            }
        } else {
            Self::protocol_error(
                context,
                "pin_compare_responder: connection not available in state",
            )
            .await;
            PinCompareResponderState::Error
        }
    }

    async fn handle_continue_pin_compare(
        context: &mut StateContext,
        responder_nonce: Vec<u8>,
        tls_binder: Vec<u8>,
        initiator_unsecured_metadata: String,
        initiator_nonce: Vec<u8>,
    ) -> PinCompareResponderState {
        if let Ok(pin_code) = Self::server_pin_generation_step2::<CryptoProviderImpl>(
            &tls_binder,
            &responder_nonce,
            &initiator_nonce,
        ) {
            let resp = ControlResponse::Authentication(
                AuthenticationResponsePayload::ContinuePinCompare { responder_nonce },
            );
            let mut frame = ControlFrame::from(resp);
            frame.set_sequence_id(context.sequence_id.unwrap_or_default());
            if context.control_channel.send_frame(frame).await.is_ok() {
                log::info!("pin_compare_responder: pin code generated");
                let _ = context
                    .event_tx
                    .send(PinCompareResponderEvent::PinCodeGenerated {
                        sequence_id: context.sequence_id.unwrap_or_default(),
                        pin_code,
                        peer_unsecured_metadata: initiator_unsecured_metadata,
                    })
                    .await;
                PinCompareResponderState::ExpectingFinishPinCompare
            } else {
                Self::protocol_error(
                    context,
                    "pin_compare_responder: failed to send ContinuePinCompare response",
                )
                .await;
                PinCompareResponderState::Error
            }
        } else {
            Self::protocol_error(context, "pin_compare_responder: step2 failed").await;
            PinCompareResponderState::Error
        }
    }

    async fn handle_finish_pin_compare(
        context: &mut StateContext,
        approved: bool,
    ) -> PinCompareResponderState {
        let resp =
            ControlResponse::Authentication(AuthenticationResponsePayload::FinishPinCompare {
                approved,
            });
        let mut frame = ControlFrame::from(resp);
        frame.set_sequence_id(context.sequence_id.unwrap_or_default());
        if context.control_channel.send_frame(frame).await.is_ok() {
            let _ = context
                .event_tx
                .send(PinCompareResponderEvent::FinishPinCompareReceived {
                    sequence_id: context.sequence_id.unwrap_or_default(),
                    approved,
                })
                .await;
            PinCompareResponderState::Done
        } else {
            Self::protocol_error(
                context,
                "pin_compare_responder: failed to send FinishPinCompare response",
            )
            .await;
            PinCompareResponderState::Error
        }
    }

    /// Step 1 of server-side PIN generation: Handles `InitiatePinCompare`.
    /// Generates a responder nonce and commitment, and exports the TLS binder.
    pub(in crate::session::transport) async fn server_pin_generation_step1<C: CryptoProvider>(
        connection: Arc<Mutex<PeerConnectionBundle>>,
    ) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>), TransportError> {
        let responder_nonce = generate_nonce();

        let peer_connection_opt = if let Ok(conn) = connection.lock() {
            conn.active_connection()
        } else {
            return Err(TransportError::InternalError("Lock poisoned".into()));
        };
        let tls_binder = match peer_connection_opt {
            Some(peer_connection) => peer_connection
                .export_tls_keying_material(32, "UP_PinBinder")
                .await
                .map_err(|e| TransportError::AuthenticationFailed(e.to_string()))?,
            None => {
                return Err(TransportError::AuthenticationFailed(
                    "No active connection".to_string(),
                ));
            }
        };
        let responder_nonce_commitment = calculate_commitment::<C>(&tls_binder, &responder_nonce);

        Ok((responder_nonce, responder_nonce_commitment, tls_binder))
    }

    /// Step 2 of server-side PIN generation: Handles `ContinuePinCompare`.
    /// Derives the final PIN code using the initiator's nonce and the saved state from step 1.
    pub(in crate::session::transport) fn server_pin_generation_step2<C: CryptoProvider>(
        tls_binder: &[u8],
        responder_nonce: &[u8],
        initiator_nonce: &[u8],
    ) -> Result<String, TransportError> {
        let pin_code = derive_pin::<C>(tls_binder, initiator_nonce, responder_nonce);
        Ok(pin_code)
    }
}

pub(in crate::session::transport) async fn send_finish_pin_compare(
    control_channel: &ControlChannel,
    sequence_id: i64,
    approved: bool,
) -> Result<(), TransportError> {
    let finish_pin_compare_request = ControlRequest::Authentication {
        sequence_id,
        request: AuthenticationRequestPayload::FinishPinCompare { approved },
    };

    let resp = control_channel
        .set_request_and_await_response(
            Some(sequence_id),
            finish_pin_compare_request,
            std::time::Duration::from_secs(3),
        )
        .await?;

    match resp {
        ControlResponse::Authentication(AuthenticationResponsePayload::FinishPinCompare {
            ..
        }) => Ok(()),
        _ => {
            Err(TransportError::UnknownControlMessage("Expected FinishPinCompare response".into()))
        }
    }
}

const NONCE_LEN: usize = 16;
const COMMITMENT_LEN: usize = 32;
const PIN_BYTES_LEN: usize = 8;

pub(in crate::session::transport) fn generate_nonce() -> Vec<u8> {
    let mut nonce = vec![0u8; NONCE_LEN];
    thread_rng().fill(&mut nonce[..]);
    nonce
}

pub(in crate::session::transport) fn calculate_commitment<C: CryptoProvider>(
    tls_binder: &[u8],
    responder_nonce: &[u8],
) -> Vec<u8> {
    let hkdf = C::HkdfSha256::new(Some(tls_binder), responder_nonce);
    let mut commitment = vec![0u8; COMMITMENT_LEN];
    let _ = hkdf.expand(b"UP_DerivePinCommitment", &mut commitment);
    commitment
}

pub(in crate::session::transport) fn derive_pin<C: CryptoProvider>(
    tls_binder: &[u8],
    initiator_nonce: &[u8],
    responder_nonce: &[u8],
) -> String {
    let mut ikm = Vec::with_capacity(initiator_nonce.len() + responder_nonce.len());
    ikm.extend_from_slice(initiator_nonce);
    ikm.extend_from_slice(responder_nonce);
    let hkdf = C::HkdfSha256::new(Some(tls_binder), &ikm);
    let mut pin_bytes = [0u8; PIN_BYTES_LEN];
    let _ = hkdf.expand(b"UP_DerivePin", &mut pin_bytes);

    // Convert 8 bytes to an integer and modulo 10^6
    let pin_int = u64::from_le_bytes([
        pin_bytes[0],
        pin_bytes[1],
        pin_bytes[2],
        pin_bytes[3],
        pin_bytes[4],
        pin_bytes[5],
        pin_bytes[6],
        pin_bytes[7],
    ]);
    let pin_code = pin_int % 1_000_000;

    format!("{pin_code:06}")
}
