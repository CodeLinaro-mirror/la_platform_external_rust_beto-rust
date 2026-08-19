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

use crate::api::{AttestationProfile, AuthenticationPolicy, VisibilityScope};
use crate::session::v0_3::transport::auth::*;
use crate::session::SessionError;

#[test]
fn test_auth_state_evaluate_auth_level() {
    let policy = AuthenticationPolicy::default();
    let max_vis = VisibilityScope::Contacts;

    let mut state = AuthState::default();
    assert!(matches!(state.evaluate_auth_level(max_vis, &policy), AuthLevel::Unauthenticated));

    // 1. PIN comparison (considered Contacts scope)
    state.pin_code_compared = true;
    assert!(matches!(state.evaluate_auth_level(max_vis, &policy), AuthLevel::Authenticated));
    assert!(matches!(
        state.evaluate_auth_level(VisibilityScope::Everyone, &policy),
        AuthLevel::Authenticated
    ));
    // Narrower scopes (SelfScope, Family) reject PIN comparison
    assert!(matches!(
        state.evaluate_auth_level(VisibilityScope::SelfScope, &policy),
        AuthLevel::Unauthenticated
    ));
    assert!(matches!(
        state.evaluate_auth_level(VisibilityScope::Family, &policy),
        AuthLevel::Unauthenticated
    ));

    // 2. Fatal error overrides any authenticated claims -> Failure
    state.fatal_error = Some(SessionError::AuthenticationFailed("handshake failed".into()));
    assert!(matches!(
        state.evaluate_auth_level(max_vis, &policy),
        AuthLevel::Failure(SessionError::AuthenticationFailed(msg)) if msg == "handshake failed"
    ));
    state.fatal_error = None;
    state.pin_code_compared = false;

    // 3. Public key mutual authentication
    state.public_key_auth = PublicKeyAuthState {
        local_scope: Some(VisibilityScope::SelfScope),
        remote_scope: Some(VisibilityScope::Contacts),
    };
    // Remote scope Contacts <= Contacts scope -> Authenticated
    assert!(matches!(state.evaluate_auth_level(max_vis, &policy), AuthLevel::Authenticated));
    // Remote scope Contacts > SelfScope -> Unauthenticated
    assert!(matches!(
        state.evaluate_auth_level(VisibilityScope::SelfScope, &policy),
        AuthLevel::Unauthenticated
    ));

    // Remote scope SelfScope <= SelfScope -> Authenticated
    state.public_key_auth.remote_scope = Some(VisibilityScope::SelfScope);
    assert!(matches!(
        state.evaluate_auth_level(VisibilityScope::SelfScope, &policy),
        AuthLevel::Authenticated
    ));

    // Non-mutual public key auth -> Unauthenticated
    state.public_key_auth.local_scope = None;
    assert!(matches!(state.evaluate_auth_level(max_vis, &policy), AuthLevel::Unauthenticated));
    state.public_key_auth = PublicKeyAuthState::default();

    // 4. Standalone PSK (e.g. NFC tap, QR code)
    state.psk_auth = PskAuthState::Authenticated;
    assert!(matches!(state.evaluate_auth_level(max_vis, &policy), AuthLevel::Authenticated));
    assert!(matches!(
        state.evaluate_auth_level(VisibilityScope::SelfScope, &policy),
        AuthLevel::Unauthenticated
    ));

    // Pending public key verification overrides PSK -> Unauthenticated
    state.psk_auth = PskAuthState::PendingPublicKeyVerification;
    assert!(matches!(state.evaluate_auth_level(max_vis, &policy), AuthLevel::Unauthenticated));
    state.psk_auth = PskAuthState::Unauthenticated;

    // 5. Attestation policy requirement
    let attestation_policy =
        AuthenticationPolicy::new(true, true, AttestationProfile::Basic, vec![]);
    state.public_key_auth = PublicKeyAuthState {
        local_scope: Some(VisibilityScope::SelfScope),
        remote_scope: Some(VisibilityScope::SelfScope),
    };
    // Remote not attested -> Unauthenticated
    assert!(matches!(
        state.evaluate_auth_level(VisibilityScope::SelfScope, &attestation_policy),
        AuthLevel::Unauthenticated
    ));
    // Remote attested -> Authenticated
    state.device_attestation.remote_attested = true;
    assert!(matches!(
        state.evaluate_auth_level(VisibilityScope::SelfScope, &attestation_policy),
        AuthLevel::Authenticated
    ));
    state.public_key_auth = PublicKeyAuthState::default();

    // 6. CredentialPossessionNotAllowed forces PIN comparison
    let forced_pin_policy =
        AuthenticationPolicy::new(true, false, AttestationProfile::None, vec![]);
    state.device_attestation.remote_attested = false;
    assert!(matches!(
        state.evaluate_auth_level(max_vis, &forced_pin_policy),
        AuthLevel::Unauthenticated
    ));
    state.pin_code_compared = true;
    assert!(matches!(
        state.evaluate_auth_level(max_vis, &forced_pin_policy),
        AuthLevel::Authenticated
    ));
}

#[test]
fn test_auth_state_merge() {
    let mut primary = AuthState {
        public_key_auth: PublicKeyAuthState {
            local_scope: Some(VisibilityScope::SelfScope),
            remote_scope: None,
        },
        ..Default::default()
    };

    let secondary = AuthState {
        fatal_error: Some(SessionError::AuthenticationFailed("auth error".into())),
        public_key_auth: PublicKeyAuthState {
            local_scope: None,
            remote_scope: Some(VisibilityScope::Contacts),
        },
        pin_code_compared: true,
        ..Default::default()
    };

    primary.merge(&secondary);
    assert!(matches!(
        &primary.fatal_error,
        Some(SessionError::AuthenticationFailed(msg)) if msg == "auth error"
    ));
    assert_eq!(
        primary.public_key_auth,
        PublicKeyAuthState {
            local_scope: Some(VisibilityScope::SelfScope),
            remote_scope: Some(VisibilityScope::Contacts),
        }
    );
    assert!(primary.public_key_auth.is_mutual());
    assert!(primary.pin_code_compared);

    // Verify merging two non-None scopes takes the narrowest (min) scope
    let mut state_a = AuthState {
        public_key_auth: PublicKeyAuthState {
            local_scope: Some(VisibilityScope::Contacts),
            remote_scope: Some(VisibilityScope::Contacts),
        },
        ..Default::default()
    };
    let state_b = AuthState {
        public_key_auth: PublicKeyAuthState {
            local_scope: Some(VisibilityScope::SelfScope),
            remote_scope: Some(VisibilityScope::Family),
        },
        ..Default::default()
    };

    state_a.merge(&state_b);
    assert_eq!(
        state_a.public_key_auth,
        PublicKeyAuthState {
            local_scope: Some(VisibilityScope::SelfScope),
            remote_scope: Some(VisibilityScope::Family),
        }
    );

    // Verify PSK auth merging logic
    let mut state_psk1 =
        AuthState { psk_auth: PskAuthState::Unauthenticated, ..Default::default() };
    let state_psk2 =
        AuthState { psk_auth: PskAuthState::PendingPublicKeyVerification, ..Default::default() };
    state_psk1.merge(&state_psk2);
    assert_eq!(state_psk1.psk_auth, PskAuthState::PendingPublicKeyVerification);

    let state_psk3 = AuthState { psk_auth: PskAuthState::Authenticated, ..Default::default() };
    state_psk1.merge(&state_psk3);
    assert_eq!(state_psk1.psk_auth, PskAuthState::Authenticated);

    // Verify attestation merging
    let mut state_att1 = AuthState {
        device_attestation: DeviceAttestationState { local_attested: true, remote_attested: false },
        app_attestation: AppAttestationState {
            local_app_ids: vec!["app_a".into()].into_iter().collect(),
            remote_app_ids: vec!["app_x".into()].into_iter().collect(),
        },
        ..Default::default()
    };
    let state_att2 = AuthState {
        device_attestation: DeviceAttestationState { local_attested: false, remote_attested: true },
        app_attestation: AppAttestationState {
            local_app_ids: vec!["app_b".into()].into_iter().collect(),
            remote_app_ids: vec!["app_y".into()].into_iter().collect(),
        },
        ..Default::default()
    };
    state_att1.merge(&state_att2);
    assert!(state_att1.device_attestation.local_attested);
    assert!(state_att1.device_attestation.remote_attested);
    assert!(state_att1.app_attestation.local_app_ids.contains("app_a"));
    assert!(state_att1.device_attestation.local_attested);
    assert!(state_att1.app_attestation.local_app_ids.contains("app_b"));
    assert!(state_att1.app_attestation.remote_app_ids.contains("app_x"));
    assert!(state_att1.app_attestation.remote_app_ids.contains("app_y"));
}

struct TestAuthContext {
    rx: tokio::sync::watch::Receiver<AuthState>,
}

impl AuthContext for TestAuthContext {
    fn auth_state(&self) -> tokio::sync::watch::Receiver<AuthState> {
        self.rx.clone()
    }
}

#[test]
fn test_auth_context_default_methods() {
    let state = AuthState { pin_code_compared: true, ..Default::default() };
    let (_tx, rx) = tokio::sync::watch::channel(state);
    let ctx = TestAuthContext { rx };

    // Default evaluate_auth_level (None, None) defaults to Contacts scope and default policy
    assert!(matches!(ctx.evaluate_auth_level(None, None), AuthLevel::Authenticated));
    assert!(matches!(ctx.evaluate_default_auth_level(), AuthLevel::Authenticated));
    assert!(matches!(*ctx.auth_level().borrow(), AuthLevel::Authenticated));
}
