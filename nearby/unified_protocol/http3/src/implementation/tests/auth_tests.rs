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

use super::test_utils::*;
use crate::v2::Http3ServerEvent;
use crate::{
    AuthError, AuthMode, AuthStatus, ClientAuthDelegate, ClientAuthOffers,
    ClientConnectionAuthSession, PreSharedKey, PskIdentity, ServerAuthDecision, ServerAuthDelegate,
    ServerConnectionAuthSession,
};
use bssl_crypto::digest::Sha256;
use bssl_crypto::hkdf::{HkdfSha256, Salt};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::OnceLock;
use tokio::time::{timeout, Duration};
use unified_protocol_common::{PublicKeyIdentities, Sshf32FilterWrapper, SubjectPublicKeyInfo};

struct TestKeyPair {
    private_der: Vec<u8>,
    public_spki: Vec<u8>,
}

static TEST_KEY: OnceLock<TestKeyPair> = OnceLock::new();

fn get_test_key() -> &'static TestKeyPair {
    TEST_KEY.get_or_init(|| {
        let key = bssl_crypto::rsa::PrivateKey::generate(bssl_crypto::rsa::KeySize::Rsa2048);
        TestKeyPair {
            private_der: key.to_der_private_key_info().as_ref().to_vec(),
            public_spki: key.as_public().to_der_subject_public_key_info().as_ref().to_vec(),
        }
    })
}

fn mock_sign_transcript(handle_der: &[u8], transcript: &[u8]) -> Result<Vec<u8>, AuthError> {
    let key = bssl_crypto::rsa::PrivateKey::from_der_private_key_info(handle_der)
        .ok_or(AuthError::FinishedMacMismatch)?;
    Ok(key.sign_pss::<bssl_crypto::digest::Sha256>(transcript))
}

fn test_derive_psk(seed: &[u8]) -> PreSharedKey {
    let derived = crate::implementation::auth::DerivedPsk::derive(seed).unwrap();
    PreSharedKey { psk: derived.psk, identity: PskIdentity(derived.identity) }
}

#[derive(Debug)]
struct MockServerConnectionAuthSession {
    local_priv_der: Vec<u8>,
    expected_client_public_key: SubjectPublicKeyInfo,
}

impl ServerConnectionAuthSession for MockServerConnectionAuthSession {
    fn verify_client_key(
        &self,
        presented_client_key: &SubjectPublicKeyInfo,
    ) -> Result<(), AuthError> {
        if presented_client_key == &self.expected_client_public_key {
            Ok(())
        } else {
            Err(AuthError::PeerKeyMismatch)
        }
    }

    fn sign_certificate_verify(
        &self,
        _sig_alg: u16,
        transcript: &[u8],
    ) -> Result<Vec<u8>, AuthError> {
        mock_sign_transcript(&self.local_priv_der, transcript)
    }
}

#[derive(Debug)]
struct MockClientConnectionAuthSession {
    local_priv_der: Vec<u8>,
}

impl ClientConnectionAuthSession for MockClientConnectionAuthSession {
    fn sign_certificate_verify(
        &self,
        _sig_alg: u16,
        transcript: &[u8],
    ) -> Result<Vec<u8>, AuthError> {
        mock_sign_transcript(&self.local_priv_der, transcript)
    }
}

#[derive(Debug)]
struct MockClientAuthDelegate {
    local_pub: SubjectPublicKeyInfo,
    expected_server_public_key: SubjectPublicKeyInfo,
}

impl ClientAuthDelegate for MockClientAuthDelegate {
    fn verify_server_identity(
        &self,
        server_public_key: &SubjectPublicKeyInfo,
        public_key_identities: &PublicKeyIdentities,
    ) -> Result<(), AuthError> {
        if server_public_key != &self.expected_server_public_key {
            return Err(AuthError::PeerKeyMismatch);
        }

        let returned_chosen_peer_hash = public_key_identities
            .chosen_peer_identity_hash
            .as_ref()
            .ok_or(AuthError::FinishedMacMismatch)?;
        let expected_hash = derive_up_hash(&self.local_pub.0, &public_key_identities.salt)
            .ok_or(AuthError::FinishedMacMismatch)?;

        if expected_hash == *returned_chosen_peer_hash {
            Ok(())
        } else {
            Err(AuthError::PeerKeyMismatch)
        }
    }

    fn resolve_client_identity(
        &self,
        _public_key_identities: &PublicKeyIdentities,
    ) -> Result<(Arc<dyn ClientConnectionAuthSession>, SubjectPublicKeyInfo), AuthError> {
        let session = Arc::new(MockClientConnectionAuthSession {
            local_priv_der: get_test_key().private_der.clone(),
        });
        Ok((session, self.local_pub.clone()))
    }

    fn get_auth_offers(&self) -> ClientAuthOffers {
        let proof = helper_create_public_key_identities(
            &self.local_pub,
            Some(&self.expected_server_public_key),
        );
        ClientAuthOffers { public_key_identities: Some(proof), pre_shared_keys: None }
    }
}

#[derive(Debug)]
struct MockServerAuthDelegate {
    local_priv_der: Vec<u8>,
    local_pub: SubjectPublicKeyInfo,
    trusted_client_public_keys: Vec<SubjectPublicKeyInfo>,
}

impl ServerAuthDelegate for MockServerAuthDelegate {
    fn resolve_handshake_auth(
        &self,
        public_key_identities: Option<&PublicKeyIdentities>,
        _offered_psk_identities: &[PskIdentity],
    ) -> Result<ServerAuthDecision, AuthError> {
        let Some(pki) = public_key_identities else {
            let psk = test_derive_psk(unified_protocol_common::WELL_KNOWN_PSK_SEED);
            return Ok(ServerAuthDecision::PreSharedKey { psk });
        };
        let salt = &pki.salt;
        if let Some(chosen_peer_hash) = &pki.chosen_peer_identity_hash {
            let local_pub_hash =
                derive_up_hash(&self.local_pub.0, salt).ok_or(AuthError::FinishedMacMismatch)?;
            if local_pub_hash != *chosen_peer_hash {
                return Ok(ServerAuthDecision::Abort);
            }
        }

        let offered_hashes = &pki.offered_identities.hashes;

        let matched_client = self.trusted_client_public_keys.iter().find(|trusted_key| {
            let client_hash = sshf32_hash(salt, &trusted_key.0);
            offered_hashes.contains(&client_hash)
        });

        if let Some(matched_client) = matched_client {
            let return_public_key_identities = PublicKeyIdentities {
                salt: *salt,
                chosen_peer_identity_hash: Some(derive_up_hash(&matched_client.0, salt).unwrap()),
                offered_identities: Sshf32FilterWrapper {
                    hashes: vec![sshf32_hash(salt, &self.local_pub.0)],
                },
            };

            let session = Arc::new(MockServerConnectionAuthSession {
                local_priv_der: self.local_priv_der.clone(),
                expected_client_public_key: matched_client.clone(),
            });

            Ok(ServerAuthDecision::MutualRpk {
                local_public_key: self.local_pub.clone(),
                return_public_key_identities,
                session,
            })
        } else {
            Ok(ServerAuthDecision::Abort)
        }
    }
}

#[derive(Debug)]
struct ErroringServerAuthDelegate;

impl ServerAuthDelegate for ErroringServerAuthDelegate {
    fn resolve_handshake_auth(
        &self,
        _public_key_identities: Option<&PublicKeyIdentities>,
        _offered_psk_identities: &[PskIdentity],
    ) -> Result<ServerAuthDecision, AuthError> {
        Err(AuthError::TlsProtocolError("Database lookup failed".to_string()))
    }
}

// TODO: This mock implementation uses Sha256, which does not follow the
// specification. Switch to XXH3 hash engine (e.g., xxhash_rust or twox_hash) when needed.
fn sshf32_hash(salt: &[u8; 4], input: &[u8]) -> u32 {
    let mut hasher = Sha256::new();
    hasher.update(salt);
    hasher.update(input);
    let digest = hasher.digest();
    u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]])
}

fn derive_up_hash(public_key: &[u8], salt: &[u8; 4]) -> Option<[u8; 8]> {
    let mut h = [0u8; 8];
    HkdfSha256::derive_into(
        public_key,
        Salt::NonEmpty(salt),
        b"UP_CertificateAuthoritiesHash",
        &mut h,
    )
    .ok()
    .map(|_| h)
}

fn helper_create_public_key_identities(
    local_pub: &SubjectPublicKeyInfo,
    chosen_peer: Option<&SubjectPublicKeyInfo>,
) -> PublicKeyIdentities {
    let salt = [0x11, 0x22, 0x33, 0x44];
    let chosen_peer_identity_hash = chosen_peer.and_then(|pk| derive_up_hash(&pk.0, &salt));
    let filter_hash = sshf32_hash(&salt, &local_pub.0);
    PublicKeyIdentities {
        salt,
        chosen_peer_identity_hash,
        offered_identities: Sshf32FilterWrapper { hashes: vec![filter_hash] },
    }
}

/// Executes an API v2 QUIC connection attempt and asserts exact expected handshake completion
/// status.
async fn run_auth_test_v2(
    server_auth: AuthMode,
    client_auth: AuthMode,
    expect_success: bool,
    expected_status: Option<AuthStatus>,
) {
    init_logger();
    let (server, client) = setup_server_and_client_with_auth_v2(server_auth, client_auth);
    let server = Arc::new(server);
    let client = Arc::new(client);

    let server_clone = server.clone();
    let server_task =
        tokio::spawn(
            async move { timeout(Duration::from_secs(3), server_clone.next_event()).await },
        );

    let client_clone = client.clone();
    let client_res = timeout(Duration::from_secs(3), client_clone.connect()).await;

    let server_res = server_task.await.unwrap();

    if expect_success {
        match &client_res {
            Ok(Ok(status)) => {
                if let Some(expected) = &expected_status {
                    assert_eq!(status, expected);
                }
            }
            Ok(Err(e)) => panic!("Client connect failed with error: {:?}", e),
            Err(_) => panic!("Client connect timed out"),
        }
        match &server_res {
            Ok(Some(Http3ServerEvent::OnPeerConnected { auth_status, .. })) => {
                if let Some(expected) = &expected_status {
                    assert_eq!(auth_status, expected);
                }
            }
            Ok(Some(Http3ServerEvent::OnPeerDisconnected { peer_info, reason })) => {
                panic!(
                    "Server connect finished with unexpected Disconnected event: peer_info={:?}, reason={:?}",
                    peer_info, reason
                )
            }
            Ok(None) => panic!("Server connect finished with None"),
            Err(_) => panic!("Server connect timed out"),
        }
    } else {
        assert!(
            client_res.is_err() || client_res.as_ref().unwrap().is_err(),
            "Client connect succeeded unexpectedly"
        );
    }
}

/// Verifies: Mutual RPK handshake where both peers enroll matching SPKI keys.
/// - Client offer: [Client_RPK]
/// - Server choose: Mutual_RPK
#[tokio::test]
async fn test_verify_mutual_asymmetric_rpk_handshake() {
    let key_pair = get_test_key();
    let client_delegate = Arc::new(MockClientAuthDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        expected_server_public_key: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
    });
    let server_delegate = Arc::new(MockServerAuthDelegate {
        local_priv_der: key_pair.private_der.clone(),
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        trusted_client_public_keys: vec![SubjectPublicKeyInfo(key_pair.public_spki.clone())],
    });

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        true,
        Some(AuthStatus::MutualRpkAuthenticated),
    )
    .await;
}

/// Verifies: Manual PIN fallback where cold devices execute Well-Known PSK links.
/// - Client offer: [Well-Known_PSK]
/// - Server choose: PreSharedKey(Well-Known_PSK)
#[tokio::test]
async fn test_verify_manual_pin_fallback_via_auth_config() {
    let client_delegate = Arc::new(FallbackClientAuthDelegate);
    let server_delegate = Arc::new(MockServerAuthDelegate {
        local_priv_der: vec![],
        local_pub: SubjectPublicKeyInfo(vec![]),
        trusted_client_public_keys: vec![],
    });

    let expected_identity = test_derive_psk(unified_protocol_common::WELL_KNOWN_PSK_SEED).identity;
    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        true,
        Some(AuthStatus::PskAuthenticated { selected_identity: expected_identity }),
    )
    .await;
}

/// Verifies: Handshake aborts when client and server credentials mismatch.
/// - Client offer: [Client_RPK]
/// - Server choose: Abort
#[tokio::test]
async fn test_verify_unauthorized_connection_abortion_on_mismatch() {
    let key_pair = get_test_key();
    let client_delegate = Arc::new(MockClientAuthDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        expected_server_public_key: SubjectPublicKeyInfo(vec![1, 2, 3]),
    });
    let server_delegate = Arc::new(MockServerAuthDelegate {
        local_priv_der: key_pair.private_der.clone(),
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        trusted_client_public_keys: vec![SubjectPublicKeyInfo(vec![1, 2, 3])],
    });

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        false,
        None,
    )
    .await;
}

/// Verifies: Client handshake fails loud when client uses a corrupt key.
/// - Client offer: [Client_RPK]
/// - Server choose: Mutual_RPK
#[tokio::test]
async fn test_verify_client_corrupt_key_fails_loud() {
    let key_pair = get_test_key();
    let client_delegate = Arc::new(CorruptKeyClientAuthDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        expected_server_public_key: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
    });
    let server_delegate = Arc::new(MockServerAuthDelegate {
        local_priv_der: key_pair.private_der.clone(),
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        trusted_client_public_keys: vec![SubjectPublicKeyInfo(key_pair.public_spki.clone())],
    });

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        false,
        None,
    )
    .await;
}

/// Verifies: Server handshake fails loud when server uses a corrupt key.
/// - Client offer: [Client_RPK]
/// - Server choose: Mutual_RPK
#[tokio::test]
async fn test_verify_server_corrupt_key_fails_loud() {
    let key_pair = get_test_key();
    let client_delegate = Arc::new(MockClientAuthDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        expected_server_public_key: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
    });
    let server_delegate = Arc::new(MockServerAuthDelegate {
        local_priv_der: b"dummy_handle".to_vec(),
        local_pub: SubjectPublicKeyInfo(vec![0xDE, 0xAD, 0xBE, 0xEF]),
        trusted_client_public_keys: vec![SubjectPublicKeyInfo(key_pair.public_spki.clone())],
    });

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        false,
        None,
    )
    .await;
}

/// Verifies: Handshake is aborted cleanly if the server delegate returns an error early.
/// - Client offer: [Client_RPK]
/// - Server choose: Abort
#[tokio::test]
async fn test_verify_early_selector_error_aborts_handshake() {
    let key_pair = get_test_key();
    let client_delegate = Arc::new(MockClientAuthDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        expected_server_public_key: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
    });
    let server_delegate = Arc::new(ErroringServerAuthDelegate);

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        false,
        None,
    )
    .await;
}

#[derive(Debug)]
struct FallbackServerAuthDelegate;

#[derive(Debug)]
struct FallbackClientAuthDelegate;

impl ClientAuthDelegate for FallbackClientAuthDelegate {
    fn verify_server_identity(
        &self,
        _server_public_key: &SubjectPublicKeyInfo,
        _public_key_identities: &PublicKeyIdentities,
    ) -> Result<(), AuthError> {
        Ok(())
    }

    fn resolve_client_identity(
        &self,
        _public_key_identities: &PublicKeyIdentities,
    ) -> Result<(Arc<dyn ClientConnectionAuthSession>, SubjectPublicKeyInfo), AuthError> {
        Err(AuthError::FinishedMacMismatch)
    }

    fn get_auth_offers(&self) -> ClientAuthOffers {
        ClientAuthOffers {
            public_key_identities: None,
            pre_shared_keys: Some(vec![test_derive_psk(
                unified_protocol_common::WELL_KNOWN_PSK_SEED,
            )]),
        }
    }
}

impl ServerAuthDelegate for FallbackServerAuthDelegate {
    fn resolve_handshake_auth(
        &self,
        public_key_identities: Option<&PublicKeyIdentities>,
        _offered_psk_identities: &[PskIdentity],
    ) -> Result<ServerAuthDecision, AuthError> {
        if public_key_identities.is_some() {
            Ok(ServerAuthDecision::Abort)
        } else {
            let psk = test_derive_psk(unified_protocol_common::WELL_KNOWN_PSK_SEED);
            Ok(ServerAuthDecision::PreSharedKey { psk })
        }
    }
}

/// Verifies: Well-known PSK fallback is forbidden when client CA extensions are offered.
/// - Client offer: [Client_RPK]
/// - Server choose: Abort
#[tokio::test]
async fn test_verify_manual_pin_fallback_forbidden_when_client_cas_present() {
    let key_pair = get_test_key();
    let client_delegate = Arc::new(MockClientAuthDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        expected_server_public_key: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
    });
    let server_delegate = Arc::new(FallbackServerAuthDelegate);

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        false,
        None,
    )
    .await;
}

#[derive(Debug)]
struct MultiIdentityClientAuthDelegate {
    // Map of chosen_peer_identity_hash -> (private_key_handle, public_key)
    identities: HashMap<[u8; 8], (Vec<u8>, SubjectPublicKeyInfo)>,
    expected_server_public_key: SubjectPublicKeyInfo,
    initial_proof: Option<PublicKeyIdentities>,
}

impl ClientAuthDelegate for MultiIdentityClientAuthDelegate {
    fn verify_server_identity(
        &self,
        server_public_key: &SubjectPublicKeyInfo,
        _public_key_identities: &PublicKeyIdentities,
    ) -> Result<(), AuthError> {
        if server_public_key != &self.expected_server_public_key {
            return Err(AuthError::PeerKeyMismatch);
        }
        Ok(())
    }

    fn resolve_client_identity(
        &self,
        public_key_identities: &PublicKeyIdentities,
    ) -> Result<(Arc<dyn ClientConnectionAuthSession>, SubjectPublicKeyInfo), AuthError> {
        let hash = public_key_identities
            .chosen_peer_identity_hash
            .as_ref()
            .ok_or(AuthError::FinishedMacMismatch)?;
        let (handle, public_key) =
            self.identities.get(hash).cloned().ok_or(AuthError::PeerKeyMismatch)?;
        let session = Arc::new(MockClientConnectionAuthSession { local_priv_der: handle });
        Ok((session, public_key))
    }

    fn get_auth_offers(&self) -> ClientAuthOffers {
        ClientAuthOffers {
            public_key_identities: self.initial_proof.clone(),
            pre_shared_keys: None,
        }
    }
}

#[derive(Debug)]
struct CorruptKeyClientAuthDelegate {
    local_pub: SubjectPublicKeyInfo,
    expected_server_public_key: SubjectPublicKeyInfo,
}

impl ClientAuthDelegate for CorruptKeyClientAuthDelegate {
    fn verify_server_identity(
        &self,
        _server_public_key: &SubjectPublicKeyInfo,
        _public_key_identities: &PublicKeyIdentities,
    ) -> Result<(), AuthError> {
        Ok(())
    }

    fn resolve_client_identity(
        &self,
        _public_key_identities: &PublicKeyIdentities,
    ) -> Result<(Arc<dyn ClientConnectionAuthSession>, SubjectPublicKeyInfo), AuthError> {
        let session = Arc::new(MockClientConnectionAuthSession { local_priv_der: vec![] });
        Ok((session, SubjectPublicKeyInfo(vec![0xDE, 0xAD, 0xBE, 0xEF])))
    }

    fn get_auth_offers(&self) -> ClientAuthOffers {
        let proof = helper_create_public_key_identities(
            &self.local_pub,
            Some(&self.expected_server_public_key),
        );
        ClientAuthOffers { public_key_identities: Some(proof), pre_shared_keys: None }
    }
}

/// Verifies: Dynamic resolution of the client private key handle upon receiving the server's
/// `CertificateRequest` specifying `chosen_peer_identity_hash`.
/// - Client offer: [Client_RPK]
/// - Server choose: Mutual_RPK
#[tokio::test]
async fn test_verify_dynamic_client_identity_resolution() {
    let key_pair = get_test_key();
    let spki = &key_pair.public_spki;
    let client_proof = helper_create_public_key_identities(
        &SubjectPublicKeyInfo(spki.clone()),
        Some(&SubjectPublicKeyInfo(spki.clone())),
    );

    let chosen_hash = derive_up_hash(spki, &client_proof.salt).expect("Failed to derive UP hash");
    let mut identities = HashMap::new();
    identities
        .insert(chosen_hash, (key_pair.private_der.clone(), SubjectPublicKeyInfo(spki.clone())));

    let client_delegate = Arc::new(MultiIdentityClientAuthDelegate {
        identities,
        expected_server_public_key: SubjectPublicKeyInfo(spki.clone()),
        initial_proof: Some(client_proof),
    });
    let server_delegate = Arc::new(MockServerAuthDelegate {
        local_priv_der: key_pair.private_der.clone(),
        local_pub: SubjectPublicKeyInfo(spki.clone()),
        trusted_client_public_keys: vec![SubjectPublicKeyInfo(spki.clone())],
    });

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        true,
        Some(AuthStatus::MutualRpkAuthenticated),
    )
    .await;
}

/// Verifies: Client handshake fails fast when resolve_client_identity returns an error.
/// - Client offer: [Client_RPK]
/// - Server choose: Mutual_RPK
#[tokio::test]
async fn test_verify_client_identity_resolution_error_fails_fast() {
    let key_pair = get_test_key();
    let spki = &key_pair.public_spki;
    let client_proof = helper_create_public_key_identities(
        &SubjectPublicKeyInfo(spki.clone()),
        Some(&SubjectPublicKeyInfo(spki.clone())),
    );

    // Configure client delegate with empty identities map so resolve_client_identity returns Err
    let client_delegate = Arc::new(MultiIdentityClientAuthDelegate {
        identities: HashMap::new(),
        expected_server_public_key: SubjectPublicKeyInfo(spki.clone()),
        initial_proof: Some(client_proof),
    });
    let server_delegate = Arc::new(MockServerAuthDelegate {
        local_priv_der: key_pair.private_der.clone(),
        local_pub: SubjectPublicKeyInfo(spki.clone()),
        trusted_client_public_keys: vec![SubjectPublicKeyInfo(spki.clone())],
    });

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        false,
        None,
    )
    .await;
}

fn new_psk_client(psk_seeds: Vec<Vec<u8>>) -> ConfigurableClientDelegate {
    ConfigurableClientDelegate {
        identities: HashMap::new(),
        default_local_pub: None,
        expected_server_pub: None,
        psk_seeds,
        corrupt_client_key: false,
        initial_proof: None,
    }
}

fn new_psk_server(known_psk_seeds: Vec<Vec<u8>>) -> ConfigurableServerDelegate {
    ConfigurableServerDelegate {
        local_pub: SubjectPublicKeyInfo(Vec::new()),
        local_priv_der: Vec::new(),
        trusted_clients: Vec::new(),
        known_psk_seeds,
        allow_pin_fallback: false,
        corrupt_server_key: false,
        force_early_error: false,
    }
}

fn new_one_way_client(
    local_pub: SubjectPublicKeyInfo,
    local_priv: Vec<u8>,
    expected_server_pub: SubjectPublicKeyInfo,
    psk_seeds: Vec<Vec<u8>>,
) -> ConfigurableClientDelegate {
    let mut delegate =
        ConfigurableClientDelegate::new_single(local_pub, local_priv, expected_server_pub);
    delegate.psk_seeds = psk_seeds;
    delegate
}

fn new_one_way_server(
    local_pub: SubjectPublicKeyInfo,
    known_psk_seeds: Vec<Vec<u8>>,
) -> ConfigurableServerDelegate {
    ConfigurableServerDelegate {
        local_pub,
        local_priv_der: Vec::new(),
        trusted_clients: Vec::new(),
        known_psk_seeds,
        allow_pin_fallback: true,
        corrupt_server_key: false,
        force_early_error: false,
    }
}

/// Verifies: PSK handshake where client offer a PSK and server resolves them.
/// - Client offer: [PSK]
/// - Server choose: PSK
#[tokio::test]
async fn test_verify_psk_handshake() {
    let key_seed = b"dynamic_key_seed_123456789012345";

    let client_delegate = Arc::new(new_psk_client(vec![key_seed.to_vec()]));
    let server_delegate = Arc::new(new_psk_server(vec![key_seed.to_vec()]));

    let label = crate::implementation::auth::DerivedPsk::derive(key_seed).unwrap().identity;

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        true,
        Some(AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label) }),
    )
    .await;
}

/// Verifies: PSK handshake aborts if the server rejects the PSK.
/// - Client offer: [PSK]
/// - Server rejects
#[tokio::test]
async fn test_verify_psk_handshake_abort_on_reject() {
    let key_seed = b"dynamic_key_seed_123456789012345";

    let client_delegate = Arc::new(new_psk_client(vec![key_seed.to_vec()]));
    // Server expects a different seed, so it will abort.
    let server_delegate = Arc::new(new_psk_server(vec![vec![1, 2, 3]]));

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        false,
        None,
    )
    .await;
}

/// Verifies: PSK Fallback (One-way Credential) where client offers RPK and PSK,
/// and server pivots to PSK because it doesn't recognize client's RPK.
/// - Client offer: [Client_RPK, PSK]
/// - Server choose: PSK
#[tokio::test]
async fn test_verify_one_way_psk_fallback_handshake() {
    let key_pair = get_test_key();
    let server_credential_seed = b"server_credential_seed_1234567890";
    let client_delegate = Arc::new(new_one_way_client(
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        key_pair.private_der.clone(),
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        vec![server_credential_seed.to_vec()],
    ));
    let server_delegate = Arc::new(new_one_way_server(
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        vec![server_credential_seed.to_vec()],
    ));

    let label =
        crate::implementation::auth::DerivedPsk::derive(server_credential_seed).unwrap().identity;

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        true,
        Some(AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label) }),
    )
    .await;
}

#[derive(Debug, Clone)]
struct ConfigurableClientDelegate {
    identities: HashMap<[u8; 8], (Vec<u8>, SubjectPublicKeyInfo)>,
    default_local_pub: Option<SubjectPublicKeyInfo>,
    expected_server_pub: Option<SubjectPublicKeyInfo>,
    psk_seeds: Vec<Vec<u8>>,
    corrupt_client_key: bool,
    initial_proof: Option<PublicKeyIdentities>,
}

impl ConfigurableClientDelegate {
    fn new_single(
        local_pub: SubjectPublicKeyInfo,
        local_priv: Vec<u8>,
        expected_server_pub: SubjectPublicKeyInfo,
    ) -> Self {
        let salt = [0x11, 0x22, 0x33, 0x44];
        let client_hash = derive_up_hash(&local_pub.0, &salt).unwrap();
        let mut identities = HashMap::new();
        identities.insert(client_hash, (local_priv, local_pub.clone()));

        Self {
            identities,
            default_local_pub: Some(local_pub),
            expected_server_pub: Some(expected_server_pub),
            psk_seeds: Vec::new(),
            corrupt_client_key: false,
            initial_proof: None,
        }
    }
}

impl ClientAuthDelegate for ConfigurableClientDelegate {
    fn verify_server_identity(
        &self,
        server_public_key: &SubjectPublicKeyInfo,
        public_key_identities: &PublicKeyIdentities,
    ) -> Result<(), AuthError> {
        if let Some(expected) = &self.expected_server_pub {
            if server_public_key != expected {
                return Err(AuthError::PeerKeyMismatch);
            }
        } else {
            return Err(AuthError::PeerKeyMismatch);
        }

        let returned_chosen_peer_hash = public_key_identities
            .chosen_peer_identity_hash
            .as_ref()
            .ok_or(AuthError::FinishedMacMismatch)?;

        if self.identities.contains_key(returned_chosen_peer_hash) {
            Ok(())
        } else {
            Err(AuthError::PeerKeyMismatch)
        }
    }

    fn resolve_client_identity(
        &self,
        public_key_identities: &PublicKeyIdentities,
    ) -> Result<(Arc<dyn ClientConnectionAuthSession>, SubjectPublicKeyInfo), AuthError> {
        let hash = public_key_identities
            .chosen_peer_identity_hash
            .as_ref()
            .ok_or(AuthError::FinishedMacMismatch)?;

        let (local_priv, local_pub) = if self.corrupt_client_key {
            (vec![], SubjectPublicKeyInfo(vec![0xDE, 0xAD, 0xBE, 0xEF]))
        } else {
            let (priv_key, pub_key) =
                self.identities.get(hash).cloned().ok_or(AuthError::PeerKeyMismatch)?;
            (priv_key, pub_key)
        };

        let session = Arc::new(MockClientConnectionAuthSession { local_priv_der: local_priv });
        Ok((session, local_pub))
    }

    fn get_auth_offers(&self) -> ClientAuthOffers {
        let public_key_identities = if let Some(proof) = &self.initial_proof {
            Some(proof.clone())
        } else if let Some(local_pub) = &self.default_local_pub {
            Some(helper_create_public_key_identities(local_pub, self.expected_server_pub.as_ref()))
        } else {
            None
        };
        let pre_shared_keys = if self.psk_seeds.is_empty() {
            None
        } else {
            Some(self.psk_seeds.iter().map(|seed| test_derive_psk(seed)).collect())
        };
        ClientAuthOffers { public_key_identities, pre_shared_keys }
    }
}

#[derive(Debug, Clone)]
struct ConfigurableServerDelegate {
    local_pub: SubjectPublicKeyInfo,
    local_priv_der: Vec<u8>,
    trusted_clients: Vec<SubjectPublicKeyInfo>,
    known_psk_seeds: Vec<Vec<u8>>,
    allow_pin_fallback: bool,
    corrupt_server_key: bool,
    force_early_error: bool,
}

impl ConfigurableServerDelegate {
    fn match_psk(&self, offered_psk_identities: &[PskIdentity]) -> Option<Vec<u8>> {
        for seed in &self.known_psk_seeds {
            let mut label = [0u8; 8];
            HkdfSha256::derive_into(seed, Salt::None, b"UP_TLSPSK_Label", &mut label).ok()?;
            if offered_psk_identities.iter().any(|&offered| offered.0 == label) {
                return Some(seed.clone());
            }
        }
        None
    }
}

impl ServerAuthDelegate for ConfigurableServerDelegate {
    fn resolve_handshake_auth(
        &self,
        public_key_identities: Option<&PublicKeyIdentities>,
        offered_psk_identities: &[PskIdentity],
    ) -> Result<ServerAuthDecision, AuthError> {
        if self.force_early_error {
            return Err(AuthError::PeerKeyMismatch);
        }

        let mut matched_client = None;
        let mut targeted_us = false;
        let mut client_salt = None;

        if let Some(pki) = public_key_identities {
            let expected_chosen_hash = derive_up_hash(&self.local_pub.0, &pki.salt)
                .ok_or(AuthError::FinishedMacMismatch)?;
            if Some(expected_chosen_hash) == pki.chosen_peer_identity_hash {
                targeted_us = true;
                client_salt = Some(pki.salt);
                for trusted_key in &self.trusted_clients {
                    let client_hash = sshf32_hash(&pki.salt, &trusted_key.0);
                    if pki.offered_identities.hashes.contains(&client_hash) {
                        matched_client = Some(trusted_key.clone());
                        break;
                    }
                }
            }
        }

        if targeted_us {
            if let Some(client_key) = matched_client {
                let c_salt = client_salt.ok_or(AuthError::FinishedMacMismatch)?;
                let chosen_peer_identity_hash =
                    Some(derive_up_hash(&client_key.0, &c_salt).unwrap());
                let filter_hash = sshf32_hash(&c_salt, &self.local_pub.0);
                let return_public_key_identities = PublicKeyIdentities {
                    salt: c_salt,
                    chosen_peer_identity_hash,
                    offered_identities: Sshf32FilterWrapper { hashes: vec![filter_hash] },
                };

                let local_priv = if self.corrupt_server_key {
                    b"corrupt_key".to_vec()
                } else {
                    self.local_priv_der.clone()
                };
                let local_pub = if self.corrupt_server_key {
                    SubjectPublicKeyInfo(vec![0xDE, 0xAD, 0xBE, 0xEF])
                } else {
                    self.local_pub.clone()
                };

                let session = Arc::new(MockServerConnectionAuthSession {
                    local_priv_der: local_priv,
                    expected_client_public_key: client_key,
                });

                return Ok(ServerAuthDecision::MutualRpk {
                    local_public_key: local_pub,
                    return_public_key_identities,
                    session,
                });
            } else {
                if let Some(matched_seed) = self.match_psk(offered_psk_identities) {
                    let psk = test_derive_psk(&matched_seed);
                    return Ok(ServerAuthDecision::PreSharedKey { psk });
                }
                return Ok(ServerAuthDecision::Abort);
            }
        } else {
            if public_key_identities.is_some() {
                return Ok(ServerAuthDecision::Abort);
            }

            if let Some(matched_seed) = self.match_psk(offered_psk_identities) {
                let psk = test_derive_psk(&matched_seed);
                return Ok(ServerAuthDecision::PreSharedKey { psk });
            }

            let mut well_known_label = [0u8; 8];
            HkdfSha256::derive_into(
                unified_protocol_common::WELL_KNOWN_PSK_SEED,
                Salt::None,
                b"UP_TLSPSK_Label",
                &mut well_known_label,
            )
            .map_err(|_| AuthError::FinishedMacMismatch)?;

            if self.allow_pin_fallback
                && offered_psk_identities.iter().any(|&offered| offered.0 == well_known_label)
            {
                let psk = test_derive_psk(unified_protocol_common::WELL_KNOWN_PSK_SEED);
                return Ok(ServerAuthDecision::PreSharedKey { psk });
            }

            Ok(ServerAuthDecision::Abort)
        }
    }
}

/// Verifies: Server prefers RPK when client offers both RPK and Custom PSK.
/// - Client offer: [Client_RPK, PSK]
/// - Server choose: Mutual_RPK
#[tokio::test]
async fn test_verify_rpk_preferred_with_psk_offered() {
    let key_pair = get_test_key();
    let custom_seed = b"custom_psk_seed_1234567890123456";

    let mut client_delegate = ConfigurableClientDelegate::new_single(
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        key_pair.private_der.clone(),
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
    );
    client_delegate.psk_seeds = vec![custom_seed.to_vec()];

    let server_delegate = ConfigurableServerDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        local_priv_der: key_pair.private_der.clone(),
        trusted_clients: vec![SubjectPublicKeyInfo(key_pair.public_spki.clone())],
        known_psk_seeds: vec![custom_seed.to_vec()],
        allow_pin_fallback: false,
        corrupt_server_key: false,
        force_early_error: false,
    };

    run_auth_test_v2(
        AuthMode::Server(Arc::new(server_delegate)),
        AuthMode::Client(Arc::new(client_delegate)),
        true,
        Some(AuthStatus::MutualRpkAuthenticated),
    )
    .await;
}

/// Verifies: Handshake aborts when both RPK and PSK mismatch.
/// - Client offer: [Client_RPK, PSK]
/// - Server rejects
#[tokio::test]
async fn test_verify_rpk_psk_total_mismatch_aborts() {
    let key_pair = get_test_key();
    let client_custom_seed = b"client_custom_seed_1234567890123";
    let server_custom_seed = b"server_custom_seed_1234567890123";

    let mut client_delegate = ConfigurableClientDelegate::new_single(
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        key_pair.private_der.clone(),
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
    );
    client_delegate.psk_seeds = vec![client_custom_seed.to_vec()];

    // Server doesn't trust client RPK (trusted_clients is empty) and has different PSK seed
    let server_delegate = ConfigurableServerDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        local_priv_der: key_pair.private_der.clone(),
        trusted_clients: Vec::new(),
        known_psk_seeds: vec![server_custom_seed.to_vec()],
        allow_pin_fallback: false,
        corrupt_server_key: false,
        force_early_error: false,
    };

    run_auth_test_v2(
        AuthMode::Server(Arc::new(server_delegate)),
        AuthMode::Client(Arc::new(client_delegate)),
        false,
        None,
    )
    .await;
}

/// Verifies: Server chooses RPK when client offers RPK and Well-Known PSK and server trusts RPK.
/// - Client offer: [Client_RPK, Well-Known_PSK]
/// - Server choose: Mutual_RPK
#[tokio::test]
async fn test_verify_rpk_well_known_psk_server_trusts_rpk() {
    let key_pair = get_test_key();

    let mut client_delegate = ConfigurableClientDelegate::new_single(
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        key_pair.private_der.clone(),
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
    );
    client_delegate.psk_seeds = vec![unified_protocol_common::WELL_KNOWN_PSK_SEED.to_vec()];

    let server_delegate = ConfigurableServerDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        local_priv_der: key_pair.private_der.clone(),
        trusted_clients: vec![SubjectPublicKeyInfo(key_pair.public_spki.clone())],
        known_psk_seeds: Vec::new(),
        allow_pin_fallback: true,
        corrupt_server_key: false,
        force_early_error: false,
    };

    run_auth_test_v2(
        AuthMode::Server(Arc::new(server_delegate)),
        AuthMode::Client(Arc::new(client_delegate)),
        true,
        Some(AuthStatus::MutualRpkAuthenticated),
    )
    .await;
}

/// Verifies: Handshake aborts when server rejects RPK even if Well-Known PSK is offered.
/// - Client offer: [Client_RPK, Well-Known_PSK]
/// - Server rejects
#[tokio::test]
async fn test_verify_rpk_well_known_psk_server_rejects_rpk_aborts() {
    let key_pair = get_test_key();

    let mut client_delegate = ConfigurableClientDelegate::new_single(
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        key_pair.private_der.clone(),
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
    );
    client_delegate.psk_seeds = vec![unified_protocol_common::WELL_KNOWN_PSK_SEED.to_vec()];

    // Server doesn't trust client RPK. Server must abort instead of falling back to PIN.
    let server_delegate = ConfigurableServerDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        local_priv_der: key_pair.private_der.clone(),
        trusted_clients: Vec::new(),
        known_psk_seeds: Vec::new(),
        allow_pin_fallback: true,
        corrupt_server_key: false,
        force_early_error: false,
    };

    run_auth_test_v2(
        AuthMode::Server(Arc::new(server_delegate)),
        AuthMode::Client(Arc::new(client_delegate)),
        false,
        None,
    )
    .await;
}

/// Verifies: Handshake aborts when server doesn't trust client RPK.
/// - Client offer: [Client_RPK]
/// - Server rejects
#[tokio::test]
async fn test_verify_untrusted_client_rpk_correct_server_aborts() {
    let key_pair = get_test_key();

    let client_delegate = ConfigurableClientDelegate::new_single(
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        key_pair.private_der.clone(),
        SubjectPublicKeyInfo(key_pair.public_spki.clone()),
    );

    // Server doesn't trust client RPK (trusted_clients is empty). No PSK offered.
    let server_delegate = ConfigurableServerDelegate {
        local_pub: SubjectPublicKeyInfo(key_pair.public_spki.clone()),
        local_priv_der: key_pair.private_der.clone(),
        trusted_clients: Vec::new(),
        known_psk_seeds: Vec::new(),
        allow_pin_fallback: false,
        corrupt_server_key: false,
        force_early_error: false,
    };

    run_auth_test_v2(
        AuthMode::Server(Arc::new(server_delegate)),
        AuthMode::Client(Arc::new(client_delegate)),
        false,
        None,
    )
    .await;
}

/// Verifies: Server selects the first offered PSK in multi-PSK scenario.
/// - Client offer: [PSK_A, PSK_B]
/// - Server choose: PSK_A
#[tokio::test]
async fn test_verify_multi_psk_first_selected() {
    let seed_a = b"key_seed_a_123456789012345678901";
    let seed_b = b"key_seed_b_123456789012345678901";

    let client_delegate = Arc::new(new_psk_client(vec![seed_a.to_vec(), seed_b.to_vec()]));
    let server_delegate = Arc::new(new_psk_server(vec![seed_a.to_vec()]));

    let label_a = crate::implementation::auth::DerivedPsk::derive(seed_a).unwrap().identity;

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        true,
        Some(AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label_a) }),
    )
    .await;
}

/// Verifies: Server selects the second offered PSK in multi-PSK scenario.
/// - Client offer: [PSK_A, PSK_B]
/// - Server choose: PSK_B
#[tokio::test]
async fn test_verify_multi_psk_second_selected() {
    let seed_a = b"key_seed_a_123456789012345678901";
    let seed_b = b"key_seed_b_123456789012345678901";

    let client_delegate = Arc::new(new_psk_client(vec![seed_a.to_vec(), seed_b.to_vec()]));
    let server_delegate = Arc::new(new_psk_server(vec![seed_b.to_vec()]));

    let label_b = crate::implementation::auth::DerivedPsk::derive(seed_b).unwrap().identity;

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        true,
        Some(AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label_b) }),
    )
    .await;
}

/// Verifies: Server selects PSK based on its own preference order and client identifies it.
/// - Client offer: [PSK_A, PSK_B]
/// - Server choose: PSK_B
#[tokio::test]
async fn test_verify_multi_psk_server_preference() {
    let seed_a = b"key_seed_a_123456789012345678901";
    let seed_b = b"key_seed_b_123456789012345678901";

    let client_delegate = Arc::new(new_psk_client(vec![seed_a.to_vec(), seed_b.to_vec()]));
    // Server prefers B over A
    let server_delegate = Arc::new(new_psk_server(vec![seed_b.to_vec(), seed_a.to_vec()]));

    let label_b = crate::implementation::auth::DerivedPsk::derive(seed_b).unwrap().identity;

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        true,
        Some(AuthStatus::PskAuthenticated { selected_identity: PskIdentity(label_b) }),
    )
    .await;
}

/// Verifies: Handshake aborts if there is no matching PSK in multi-PSK scenario.
/// - Client offer: [PSK_A, PSK_B]
/// - Server rejects
#[tokio::test]
async fn test_verify_multi_psk_no_match_aborts() {
    let seed_a = b"key_seed_a_123456789012345678901";
    let seed_b = b"key_seed_b_123456789012345678901";
    let seed_c = b"key_seed_c_123456789012345678901";

    let client_delegate = Arc::new(new_psk_client(vec![seed_a.to_vec(), seed_b.to_vec()]));
    let server_delegate = Arc::new(new_psk_server(vec![seed_c.to_vec()]));

    run_auth_test_v2(
        AuthMode::Server(server_delegate),
        AuthMode::Client(client_delegate),
        false,
        None,
    )
    .await;
}
