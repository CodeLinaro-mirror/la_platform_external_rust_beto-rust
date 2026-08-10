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

pub use ssh_filter::Sshf32FilterWrapper;
use std::sync::Arc;

/// The well-known PSK seed used to establish an unauthenticated TLS session
/// for post-handshake Manual PIN Comparison.
///
/// Defined in the Unified Protocol Specification under "Authentication Type 4: Manual
/// PIN Comparison".
pub const WELL_KNOWN_PSK_SEED: &[u8] = b"UP_ManualPinComparisonPskSeed";

/// Represents a raw public key in SPKI DER format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubjectPublicKeyInfo(pub Vec<u8>);

/// The 8-byte identity label representing a Pre-Shared Key on the wire.
/// Reference: Section 4.3.3
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PskIdentity(pub [u8; 8]);

/// Represents a Pre-Shared Key with its TLS parameters pre-derived using HKDF-SHA256.
/// Reference: Section 4.3.3
#[derive(Clone, Debug, PartialEq)]
pub struct PreSharedKey {
    /// The derived PSK
    pub psk: [u8; 32],
    /// The derived identity label.
    pub identity: PskIdentity,
}

/// The set of public key identities advertised in a TLS handshake to execute Unified Protocol
/// authentication.
///
/// Aligns with the `PublicKeyIdentities` structure defined in Section 4.3.1.1 of the
/// specification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKeyIdentities {
    /// 4-byte random salt.
    pub salt: [u8; 4],
    /// 8-byte salted hash of chosen peer's public key in SPKI format (None if no peer chosen).
    pub chosen_peer_identity_hash: Option<[u8; 8]>,
    /// Filter containing 32-bit hashes of offered client identities in SPKI format.
    pub offered_identities: Sshf32FilterWrapper,
}

/// The authentication mode for the connection.
#[derive(Clone, Debug)]
pub enum AuthMode {
    /// Client role with dynamic authentication delegate.
    Client(Arc<dyn ClientAuthDelegate>),
    /// Server role with dynamic authentication delegate.
    Server(Arc<dyn ServerAuthDelegate>),
    // TODO: It's not used and needs to be removed.
    /// Pre-Shared Key authentication.
    PreSharedKey {
        /// The seed used to derive the PSK and its identity hint via HKDF.
        key_seed: Vec<u8>,
    },
    // TODO: It's not used and needs to be removed.
    /// Unauthenticated connection (still provides TLS keying material).
    Unauthenticated,
}

impl PartialEq for AuthMode {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Client(a), Self::Client(b)) => Arc::ptr_eq(a, b),
            (Self::Server(a), Self::Server(b)) => Arc::ptr_eq(a, b),
            (Self::PreSharedKey { key_seed: a }, Self::PreSharedKey { key_seed: b }) => a == b,
            (Self::Unauthenticated, Self::Unauthenticated) => true,
            _ => false,
        }
    }
}

impl Eq for AuthMode {}

/// Represents the immediate authentication status of a completed TLS session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthStatus {
    /// The session is authenticated via Mutual Raw Public Key.
    MutualRpkAuthenticated,
    /// The session is established via Pre-Shared Key (which may be authenticated or require
    /// post-handshake authentication depending on the selected identity).
    PskAuthenticated {
        /// The identity of the PSK selected by the server.
        selected_identity: PskIdentity,
    },
}

/// Represents failures that can occur during the TLS handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// The peer's public key did not match the expected identity.
    PeerKeyMismatch,
    /// The cryptographic signature verification failed (CertificateVerify).
    SignatureVerificationFailed,
    /// The Finished message MAC verification failed.
    FinishedMacMismatch,
    /// General TLS protocol failure.
    TlsProtocolError(String),
}

/// A per-connection session trait registered inside the SSL connection's `ex_data`
/// to handle verification and signing during the server handshake.
pub trait ServerConnectionAuthSession: Send + Sync + std::fmt::Debug {
    /// Verifies the presented client key against the session's encapsulated expected key.
    fn verify_client_key(
        &self,
        presented_client_key: &SubjectPublicKeyInfo,
    ) -> Result<(), AuthError>;

    /// Signs the handshake transcript using the session's bound private key.
    fn sign_certificate_verify(
        &self,
        sig_alg: u16,
        transcript: &[u8],
    ) -> Result<Vec<u8>, AuthError>;
}

/// A per-connection session trait registered inside the SSL connection's `ex_data`
/// to handle signing during the client handshake.
pub trait ClientConnectionAuthSession: Send + Sync + std::fmt::Debug {
    /// Signs the handshake transcript using the session's bound private key.
    fn sign_certificate_verify(
        &self,
        sig_alg: u16,
        transcript: &[u8],
    ) -> Result<Vec<u8>, AuthError>;
}

/// The authentication decision returned to the transport security layer to configure BoringSSL.
#[derive(Clone, Debug)]
pub enum ServerAuthDecision {
    /// Mutual RPK.
    MutualRpk {
        /// The server's leaf public key.
        local_public_key: SubjectPublicKeyInfo,
        /// The pre-computed return CA extension proof containing salt, chosen hash, and offered
        /// hashes.
        return_public_key_identities: PublicKeyIdentities,
        /// Stateful per-connection handler owning all internal verification and signing state.
        session: Arc<dyn ServerConnectionAuthSession>,
    },
    /// Pre-Shared Key.
    PreSharedKey {
        /// The pre-derived pre-shared key.
        psk: PreSharedKey,
    },
    /// No matching credentials. Abort handshake.
    Abort,
}

impl PartialEq for ServerAuthDecision {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::MutualRpk {
                    local_public_key: l_pk,
                    return_public_key_identities: l_pki,
                    session: l_sess,
                },
                Self::MutualRpk {
                    local_public_key: r_pk,
                    return_public_key_identities: r_pki,
                    session: r_sess,
                },
            ) => l_pk == r_pk && l_pki == r_pki && Arc::ptr_eq(l_sess, r_sess),
            (Self::PreSharedKey { psk: l_psk }, Self::PreSharedKey { psk: r_psk }) => {
                l_psk == r_psk
            }
            (Self::Abort, Self::Abort) => true,
            _ => false,
        }
    }
}

impl Eq for ServerAuthDecision {}

/// A trait to allow the server-side TLS layer to delegate authentication decisions and key
/// verification.
pub trait ServerAuthDelegate: Send + Sync + std::fmt::Debug {
    /// Invoked during BoringSSL's early `select_certificate_cb`. Delegates handshake authentication
    /// to the identity management layer using the client's parsed identities (if present) and the
    /// client's offered PSK identity labels.
    fn resolve_handshake_auth(
        &self,
        public_key_identities: Option<&PublicKeyIdentities>,
        offered_psk_identities: &[PskIdentity],
    ) -> Result<ServerAuthDecision, AuthError>;
}

/// Handshake credentials and identities offered by the client in the ClientHello.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientAuthOffers {
    /// Public key identities to advertise in the `certificate_authorities` extension.
    /// If `None`, the extension is omitted.
    pub public_key_identities: Option<PublicKeyIdentities>,

    /// Pre-shared keys to offer in the `pre_shared_key` extension.
    /// If `None` or empty, the extension is omitted.
    pub pre_shared_keys: Option<Vec<PreSharedKey>>,
}

/// A trait to allow the client-side TLS layer to delegate server identity verification.
pub trait ClientAuthDelegate: Send + Sync + std::fmt::Debug {
    /// Invoked during BoringSSL's `custom_verify` callback. Verifies that the server's raw
    /// public key and returned CAs match the expected identities.
    fn verify_server_identity(
        &self,
        server_public_key: &SubjectPublicKeyInfo,
        public_key_identities: &PublicKeyIdentities,
    ) -> Result<(), AuthError>;

    /// Invoked when processing the server's `CertificateRequest`. Resolves the client's stateful
    /// auth session and public key matching the server's chosen peer identity.
    fn resolve_client_identity(
        &self,
        public_key_identities: &PublicKeyIdentities,
    ) -> Result<(Arc<dyn ClientConnectionAuthSession>, SubjectPublicKeyInfo), AuthError>;

    /// Retrieves the initial public key identities and pre-shared keys to be advertised in the
    /// ClientHello.
    fn get_auth_offers(&self) -> ClientAuthOffers;
}
