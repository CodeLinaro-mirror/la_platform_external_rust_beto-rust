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

use super::super::auth::SecurityContext;
use super::super::state::{wait_for_pairing_complete, SupplementaryPairingState, TransportState};
use super::super::TransportError;
use tokio::sync::watch;

#[derive(Debug, Clone, PartialEq, Eq)]
struct FakeConn {
    id: u32,
}

#[test]
fn test_connection_extraction() {
    let conn = FakeConn { id: 42 };

    let state_disc: TransportState<FakeConn> = TransportState::Disconnected;
    assert_eq!(state_disc.connection(), None);

    let state_unauth = TransportState::Unauthenticated { connection: conn.clone() };
    assert_eq!(state_unauth.connection(), Some(conn.clone()));

    let state_wait = TransportState::WaitingUserAccept {
        connection: conn.clone(),
        local_accepted: false,
        peer_accepted: false,
        pin_code: Some("1234".into()),
        unsecured_metadata: String::new(),
        pin_compare_sequence_id: Some(0),
    };
    assert_eq!(state_wait.connection(), Some(conn.clone()));

    let state_auth = TransportState::Authenticated {
        connection: conn.clone(),
        security_context: SecurityContext { pin_code_compared: true },
        supplementary_pairing: None,
    };
    assert_eq!(state_auth.connection(), Some(conn));
}

#[test]
fn test_authenticated_connection_extraction() {
    let conn = FakeConn { id: 42 };

    let state_disc: TransportState<FakeConn> = TransportState::Disconnected;
    assert!(matches!(
        state_disc.authenticated_connection(),
        Err(TransportError::TransportUnavailable(_))
    ));

    let state_unauth = TransportState::Unauthenticated { connection: conn.clone() };
    assert!(matches!(
        state_unauth.authenticated_connection(),
        Err(TransportError::TransportUnavailable(_))
    ));

    let state_wait = TransportState::WaitingUserAccept {
        connection: conn.clone(),
        local_accepted: false,
        peer_accepted: false,
        pin_code: Some("1234".into()),
        unsecured_metadata: String::new(),
        pin_compare_sequence_id: Some(0),
    };
    assert!(matches!(
        state_wait.authenticated_connection(),
        Err(TransportError::TransportUnavailable(_))
    ));

    let state_auth = TransportState::Authenticated {
        connection: conn.clone(),
        security_context: SecurityContext { pin_code_compared: true },
        supplementary_pairing: None,
    };
    assert_eq!(state_auth.authenticated_connection().unwrap(), conn);
}

#[test]
fn test_security_context_extraction() {
    let conn = FakeConn { id: 42 };

    let state_disc: TransportState<FakeConn> = TransportState::Disconnected;
    assert!(!state_disc.security_context().pin_code_compared);

    let state_unauth = TransportState::Unauthenticated { connection: conn.clone() };
    assert!(!state_unauth.security_context().pin_code_compared);

    let state_wait = TransportState::WaitingUserAccept {
        connection: conn.clone(),
        local_accepted: false,
        peer_accepted: false,
        pin_code: Some("1234".into()),
        unsecured_metadata: String::new(),
        pin_compare_sequence_id: Some(0),
    };
    assert!(!state_wait.security_context().pin_code_compared);

    let state_auth = TransportState::Authenticated {
        connection: conn.clone(),
        security_context: SecurityContext { pin_code_compared: true },
        supplementary_pairing: None,
    };
    assert!(state_auth.security_context().pin_code_compared);
}

#[test]
fn test_accept_pin_initial_pairing() {
    let conn = FakeConn { id: 42 };

    // Case 1: Peer already accepted
    let mut state = TransportState::WaitingUserAccept {
        connection: conn.clone(),
        local_accepted: false,
        peer_accepted: true,
        pin_code: Some("1234".into()),
        unsecured_metadata: String::new(),
        pin_compare_sequence_id: Some(0),
    };
    state.accept_pin_compare();
    match state {
        TransportState::Authenticated { connection, security_context, supplementary_pairing } => {
            assert_eq!(connection, conn);
            assert!(security_context.pin_code_compared);
            assert_eq!(supplementary_pairing, None);
        }
        _ => panic!("Expected transition to Authenticated"),
    }

    // Case 2: Peer has not accepted yet
    let mut state_pending = TransportState::WaitingUserAccept {
        connection: conn.clone(),
        local_accepted: false,
        peer_accepted: false,
        pin_code: Some("1234".into()),
        unsecured_metadata: String::new(),
        pin_compare_sequence_id: Some(0),
    };
    state_pending.accept_pin_compare();
    match state_pending {
        TransportState::WaitingUserAccept { local_accepted, peer_accepted, .. } => {
            assert!(local_accepted);
            assert!(!peer_accepted);
        }
        _ => panic!("Expected to remain WaitingUserAccept"),
    }

    // TODO: add more test cases
}

#[test]
fn test_accept_pin_supplementary() {
    let conn = FakeConn { id: 42 };

    // Case 1: Peer already accepted supplementary pairing
    let mut state = TransportState::Authenticated {
        connection: conn.clone(),
        security_context: SecurityContext { pin_code_compared: false },
        supplementary_pairing: Some(SupplementaryPairingState {
            local_accepted: false,
            peer_accepted: true,
            pin_code: Some("5678".into()),
            unsecured_metadata: String::new(),
            pin_compare_sequence_id: Some(0),
        }),
    };
    state.accept_pin_compare();
    match state {
        TransportState::Authenticated { connection, security_context, supplementary_pairing } => {
            assert_eq!(connection, conn);
            assert!(security_context.pin_code_compared);
            assert_eq!(supplementary_pairing, None);
        }
        _ => panic!("Expected to remain Authenticated with updated security context"),
    }

    // Case 2: Peer has not accepted supplementary pairing yet
    let mut state_pending = TransportState::Authenticated {
        connection: conn.clone(),
        security_context: SecurityContext { pin_code_compared: false },
        supplementary_pairing: Some(SupplementaryPairingState {
            local_accepted: false,
            peer_accepted: false,
            pin_code: Some("5678".into()),
            unsecured_metadata: String::new(),
            pin_compare_sequence_id: Some(0),
        }),
    };
    state_pending.accept_pin_compare();
    match state_pending {
        TransportState::Authenticated { supplementary_pairing: Some(supp), .. } => {
            assert!(supp.local_accepted);
            assert!(!supp.peer_accepted);
        }
        _ => panic!("Expected to remain Authenticated with pending supplementary pairing"),
    }

    // TODO: add more test cases
}

#[tokio::test]
async fn test_wait_already_authenticated() {
    let conn = FakeConn { id: 42 };
    let (tx, _) = watch::channel(TransportState::Authenticated {
        connection: conn,
        security_context: SecurityContext { pin_code_compared: true },
        supplementary_pairing: None,
    });

    let result = wait_for_pairing_complete(&tx).await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_wait_successful_transition() {
    let conn = FakeConn { id: 42 };
    let (tx, _) = watch::channel(TransportState::WaitingUserAccept {
        connection: conn.clone(),
        local_accepted: true,
        peer_accepted: false,
        pin_code: Some("1234".into()),
        unsecured_metadata: String::new(),
        pin_compare_sequence_id: Some(0),
    });

    let tx_clone = tx.clone();
    let handle = tokio::spawn(async move { wait_for_pairing_complete(&tx_clone).await });

    // Yield to allow spawned task to subscribe
    tokio::task::yield_now().await;

    tx.send(TransportState::Authenticated {
        connection: conn,
        security_context: SecurityContext { pin_code_compared: true },
        supplementary_pairing: None,
    })
    .unwrap();

    let result = handle.await.unwrap();
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_wait_disconnection_error() {
    let conn = FakeConn { id: 42 };
    let (tx, _) = watch::channel(TransportState::WaitingUserAccept {
        connection: conn.clone(),
        local_accepted: true,
        peer_accepted: false,
        pin_code: Some("1234".into()),
        unsecured_metadata: String::new(),
        pin_compare_sequence_id: Some(0),
    });

    let tx_clone = tx.clone();
    let handle = tokio::spawn(async move { wait_for_pairing_complete(&tx_clone).await });

    tokio::task::yield_now().await;

    tx.send(TransportState::Disconnected).unwrap();

    let result = handle.await.unwrap();
    match result {
        Err(TransportError::AuthenticationFailed(msg)) => {
            assert_eq!(msg, "Transport not initialized or disconnected");
        }
        _ => panic!("Expected AuthenticationFailed error"),
    }
}

#[test]
fn test_clear_connection() {
    let conn = FakeConn { id: 42 };

    let mut state_disc: TransportState<Option<FakeConn>> = TransportState::Disconnected;
    state_disc.clear_connection();
    assert_eq!(state_disc.connection(), None);

    let mut state_unauth = TransportState::Unauthenticated { connection: Some(conn.clone()) };
    state_unauth.clear_connection();
    assert_eq!(state_unauth.connection(), Some(None));

    let mut state_wait = TransportState::WaitingUserAccept {
        connection: Some(conn.clone()),
        local_accepted: false,
        peer_accepted: false,
        pin_code: Some("1234".into()),
        unsecured_metadata: String::new(),
        pin_compare_sequence_id: Some(0),
    };
    state_wait.clear_connection();
    assert_eq!(state_wait.connection(), Some(None));

    let mut state_auth = TransportState::Authenticated {
        connection: Some(conn.clone()),
        security_context: SecurityContext { pin_code_compared: true },
        supplementary_pairing: None,
    };
    state_auth.clear_connection();
    assert_eq!(state_auth.connection(), Some(None));
}
