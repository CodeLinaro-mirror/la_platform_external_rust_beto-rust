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

use super::auth::SecurityContext;
use super::TransportError;
use super::TransportReadiness;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::session) struct SupplementaryPairingState {
    pub(in crate::session) local_accepted: bool,
    pub(in crate::session) peer_accepted: bool,
    /// The in-flight PIN code being verified.
    pub(in crate::session) pin_code: Option<String>,
    pub(in crate::session) unsecured_metadata: String,
    pub(in crate::session) pin_compare_sequence_id: Option<i64>,
}

/// Represents the unified connection, authentication, and pairing state machine for a transport layer.
#[derive(Debug, Clone)]
pub(in crate::session) enum TransportState<C> {
    /// No physical socket connection is active.
    Disconnected,
    /// Bootstrap socket is connected, but not authenticated yet.
    Unauthenticated {
        /// The active unauthenticated connection handle.
        connection: C,
    },
    /// Initial authentication handshake requires PIN code comparison. Tracking acceptance from both sides.
    WaitingUserAccept {
        /// The active connection handle being authenticated.
        connection: C,
        /// True if the local user has accepted the PIN code.
        local_accepted: bool,
        /// True if the remote peer has confirmed PIN code acceptance.
        peer_accepted: bool,
        /// The in-flight PIN code being verified.
        pin_code: Option<String>,
        unsecured_metadata: String,
        pin_compare_sequence_id: Option<i64>,
    },
    /// Transport is fully authenticated and ready for application traffic matching its security context.
    Authenticated {
        /// The active authenticated connection handle.
        connection: C,
        /// The established security context profile of this transport.
        security_context: SecurityContext,
        /// An optional ongoing supplementary pairing handshake (e.g., subsequent session requiring PIN compare).
        supplementary_pairing: Option<SupplementaryPairingState>,
    },
}

impl<C: Clone> TransportState<C> {
    /// Extracts and returns a clone of the underlying connection handle if a socket is connected.
    pub(super) fn connection(&self) -> Option<C> {
        match self {
            Self::Disconnected => None,
            Self::Unauthenticated { connection } => Some(connection.clone()),
            Self::WaitingUserAccept { connection, .. } => Some(connection.clone()),
            Self::Authenticated { connection, .. } => Some(connection.clone()),
        }
    }

    /// Extracts and returns a clone of the underlying connection handle only if the transport is fully authenticated.
    pub(super) fn authenticated_connection(&self) -> Result<C, super::TransportError> {
        match self {
            Self::Authenticated { connection, .. } => Ok(connection.clone()),
            Self::Disconnected => {
                Err(super::TransportError::TransportUnavailable("Transport disconnected".into()))
            }
            Self::Unauthenticated { .. } | Self::WaitingUserAccept { .. } => Err(
                super::TransportError::TransportUnavailable("Transport not authenticated".into()),
            ),
        }
    }

    /// Returns the current security context of the transport.
    pub(super) fn security_context(&self) -> SecurityContext {
        match self {
            Self::Authenticated { security_context, .. } => *security_context,
            Self::WaitingUserAccept { .. } | Self::Unauthenticated { .. } | Self::Disconnected => {
                SecurityContext::new()
            }
        }
    }

    /// Returns the PIN compare sequence ID if applicable.
    pub(super) fn pin_compare_sequence_id(&self) -> Option<i64> {
        match self {
            Self::WaitingUserAccept { pin_compare_sequence_id, .. } => *pin_compare_sequence_id,
            Self::Authenticated { supplementary_pairing: Some(supp), .. } => {
                supp.pin_compare_sequence_id
            }
            _ => None,
        }
    }

    /// This transition happens when the client/server are about to start the PIN compare process.
    pub(super) fn start_pin_compare(&mut self) {
        let mut next_state = None;
        match self {
            Self::Unauthenticated { connection } => {
                next_state = Some(Self::WaitingUserAccept {
                    connection: connection.clone(),
                    local_accepted: false,
                    peer_accepted: false,
                    pin_code: None,
                    unsecured_metadata: String::new(),
                    pin_compare_sequence_id: None,
                });
            }
            Self::Authenticated { supplementary_pairing, security_context, .. } => {
                if security_context.pin_code_compared {
                    log::warn!("start_pin_compare: already authenticated with PIN code");
                } else if supplementary_pairing.is_none() {
                    *supplementary_pairing = Some(SupplementaryPairingState {
                        local_accepted: false,
                        peer_accepted: false,
                        pin_code: None,
                        unsecured_metadata: String::new(),
                        pin_compare_sequence_id: None,
                    });
                } else {
                    log::warn!("start_pin_compare: supplementary pairing is already ongoing");
                }
            }
            Self::WaitingUserAccept { .. } => {
                log::warn!("start_pin_compare: already in WaitingUserAccept state");
            }
            _ => {}
        }
        if let Some(ns) = next_state {
            *self = ns;
        }
    }

    /// Transitions the state machine to `WaitingUserAccept` (or updates the supplementary pairing
    /// state) with the given PIN code.
    pub(super) fn pin_code_generated(
        &mut self,
        pin_code: String,
        unsecured_metadata: String,
        pin_compare_sequence_id: i64,
    ) {
        let mut next_state = None;
        match self {
            Self::Unauthenticated { .. } => {
                next_state = Some(Self::Disconnected);
            }
            Self::WaitingUserAccept {
                pin_code: state_pin_code,
                unsecured_metadata: state_metadata,
                pin_compare_sequence_id: state_pin_compare_sequence_id,
                ..
            } => {
                *state_pin_code = Some(pin_code);
                *state_metadata = unsecured_metadata;
                *state_pin_compare_sequence_id = Some(pin_compare_sequence_id);
            }
            Self::Authenticated { supplementary_pairing, security_context, .. } => {
                if security_context.pin_code_compared {
                    log::warn!("pin_code_generated: already authenticated with PIN code");
                } else if supplementary_pairing.is_none() {
                    log::warn!(
                        "pin_code_generated: no ongoing supplementary pairing, disconnecting"
                    );
                    next_state = Some(Self::Disconnected);
                } else if let Some(supp) = supplementary_pairing {
                    supp.pin_code = Some(pin_code);
                    supp.unsecured_metadata = unsecured_metadata;
                    supp.pin_compare_sequence_id = Some(pin_compare_sequence_id);
                }
            }
            _ => {}
        }
        if let Some(ns) = next_state {
            *self = ns;
        }
    }

    /// Mutates the state machine to record local PIN acceptance.
    /// If the remote peer already accepted, transitions to Authenticated.
    pub(super) fn accept_pin_compare(&mut self) {
        let mut next_state = None;
        match self {
            Self::WaitingUserAccept { connection, local_accepted, peer_accepted, .. } => {
                *local_accepted = true;
                if *peer_accepted {
                    next_state = Some(Self::Authenticated {
                        connection: connection.clone(),
                        security_context: SecurityContext { pin_code_compared: true },
                        supplementary_pairing: None,
                    });
                }
            }
            Self::Authenticated {
                supplementary_pairing: Some(supp),
                security_context,
                connection,
            } => {
                supp.local_accepted = true;
                if supp.peer_accepted {
                    let mut new_props = *security_context;
                    new_props.pin_code_compared = true;
                    next_state = Some(Self::Authenticated {
                        connection: connection.clone(),
                        security_context: new_props,
                        supplementary_pairing: None,
                    });
                }
            }
            _ => {}
        }
        if let Some(ns) = next_state {
            *self = ns;
        }
    }

    pub(super) fn peer_accepted(&mut self) {
        let mut next_state = None;
        match self {
            Self::WaitingUserAccept { connection, local_accepted, peer_accepted, .. } => {
                *peer_accepted = true;
                if *local_accepted {
                    next_state = Some(Self::Authenticated {
                        connection: connection.clone(),
                        security_context: SecurityContext { pin_code_compared: true },
                        supplementary_pairing: None,
                    });
                }
            }
            Self::Authenticated {
                supplementary_pairing: Some(supp),
                security_context,
                connection,
            } => {
                supp.peer_accepted = true;
                if supp.local_accepted {
                    let mut new_props = *security_context;
                    new_props.pin_code_compared = true;
                    next_state = Some(Self::Authenticated {
                        connection: connection.clone(),
                        security_context: new_props,
                        supplementary_pairing: None,
                    });
                }
            }
            _ => {}
        }
        if let Some(ns) = next_state {
            *self = ns;
        }
    }

    pub(super) fn peer_rejected(&mut self) {
        *self = Self::Disconnected;
    }

    pub(super) fn pin_compare_ongoing(&self) -> bool {
        match self {
            Self::WaitingUserAccept { .. } => true,
            Self::Authenticated { security_context, supplementary_pairing: Some(_), .. } => {
                !security_context.pin_code_compared
            }
            _ => false,
        }
    }
}

impl<T> TransportState<Option<T>> {
    /// Clears the active connection while preserving the overall state machine structure (e.g., Authenticated).
    pub(super) fn clear_connection(&mut self) {
        match self {
            Self::Disconnected => {}
            Self::Unauthenticated { connection } => *connection = None,
            Self::WaitingUserAccept { connection, .. } => *connection = None,
            Self::Authenticated { connection, .. } => *connection = None,
        }
    }
}

/// Awaits watch channel transitions until the transport becomes Authenticated or Disconnected.
pub(in crate::session) async fn wait_for_pairing_complete<C: Clone + Send + Sync>(
    state_sender: &tokio::sync::watch::Sender<TransportState<C>>,
) -> Result<(), TransportError> {
    let mut state_rx = state_sender.subscribe();
    loop {
        {
            let state = state_rx.borrow().clone();
            match state {
                TransportState::Authenticated {
                    security_context,
                    supplementary_pairing: None,
                    ..
                } => {
                    log::info!(
                        "wait_for_pairing_complete: pin_code_compared = {}",
                        security_context.pin_code_compared
                    );
                    if security_context.pin_code_compared {
                        return Ok(());
                    } else {
                        return Err(TransportError::AuthenticationFailed(
                            "Transport not initialized or disconnected".into(),
                        ));
                    }
                }
                TransportState::Authenticated {
                    security_context: _,
                    supplementary_pairing: Some(_),
                    ..
                } => {
                    log::info!("wait_for_pairing_complete: supplementary pairing is ongoing");
                }
                TransportState::WaitingUserAccept { .. } => {
                    log::info!("wait_for_pairing_complete: waiting for user accepted.");
                }
                TransportState::Unauthenticated { .. } | TransportState::Disconnected => {
                    return Err(TransportError::AuthenticationFailed(
                        "Transport not initialized or disconnected".into(),
                    ));
                }
            }
        }
        if state_rx.changed().await.is_err() {
            break;
        }
    }
    Err(TransportError::TransportUnavailable("Transport closed during pairing".into()))
}
/// Awaits watch channel transitions until a PIN code and unsecured metadata become available or until timeout.
pub(in crate::session) async fn wait_for_pin<C: Clone + Send + Sync>(
    state_tx: &tokio::sync::watch::Sender<TransportState<C>>,
    timeout: Duration,
) -> Result<(String, String), TransportError> {
    let mut state_rx = state_tx.subscribe();
    let get_pin = |state: &TransportState<C>| -> Option<(String, String)> {
        match state {
            TransportState::WaitingUserAccept {
                pin_code: pin, unsecured_metadata: meta, ..
            } => pin.as_ref().map(|p| (p.clone(), meta.clone())),
            TransportState::Authenticated { supplementary_pairing: Some(supp), .. } => {
                supp.pin_code.as_ref().map(|p| (p.clone(), supp.unsecured_metadata.clone()))
            }
            _ => None,
        }
    };

    if let Some(pin_and_metadata) = get_pin(&state_rx.borrow()) {
        return Ok(pin_and_metadata);
    }

    let pin_res = tokio::time::timeout(timeout, async {
        loop {
            state_rx
                .changed()
                .await
                .map_err(|_| TransportError::InternalError("State channel closed".into()))?;
            let state = state_rx.borrow();
            if let Some(pin_and_metadata) = get_pin(&state) {
                return Ok(pin_and_metadata);
            } else if matches!(
                *state,
                TransportState::Unauthenticated { .. } | TransportState::Disconnected
            ) {
                log::info!("wait_for_pin: transport not initialized or disconnected");
                return Err(TransportError::AuthenticationFailed(
                    "Transport not initialized or disconnected".into(),
                ));
            }
        }
    })
    .await
    .map_err(|_| TransportError::InternalError("Timeout waiting for PIN".into()))?;

    pin_res
}

/// Context containing state sender, readiness sender, and cleanup trigger sender for a transport layer.
#[derive(Debug, Clone)]
pub(in crate::session) struct TransportStateContext<C> {
    pub(in crate::session) state_sender: watch::Sender<TransportState<C>>,
    pub(in crate::session) readiness_sender: watch::Sender<TransportReadiness>,
    pub(in crate::session) cleanup_trigger_tx: mpsc::Sender<()>,
}

impl<C> TransportStateContext<C> {
    pub(in crate::session) fn new(
        state_sender: watch::Sender<TransportState<C>>,
        readiness_sender: watch::Sender<TransportReadiness>,
        cleanup_trigger_tx: mpsc::Sender<()>,
    ) -> Self {
        Self { state_sender, readiness_sender, cleanup_trigger_tx }
    }

    /// Modifies the transport state using a closure, ensuring that any resulting
    /// readiness changes or disconnect cleanup triggers are properly broadcasted.
    pub(in crate::session) fn modify_transport_state<F>(&self, modify_fn: F)
    where
        F: FnOnce(&mut TransportState<C>),
    {
        modify_transport_state(self, modify_fn)
    }
}

/// Modifies the transport state using a closure, ensuring that any resulting
/// readiness changes or disconnect cleanup triggers are properly broadcasted.
pub(in crate::session) fn modify_transport_state<C, F>(ctx: &TransportStateContext<C>, modify_fn: F)
where
    F: FnOnce(&mut TransportState<C>),
{
    let mut is_authenticated = false;
    let mut needs_cleanup = false;
    ctx.state_sender.send_modify(|state| {
        modify_fn(state);
        is_authenticated = matches!(state, TransportState::Authenticated { .. });
        needs_cleanup = matches!(state, TransportState::Disconnected);
    });
    let status =
        if is_authenticated { TransportReadiness::Ready } else { TransportReadiness::NotReady };
    let _ = ctx.readiness_sender.send(status);
    if needs_cleanup {
        let _ = ctx.cleanup_trigger_tx.try_send(());
    }
}
