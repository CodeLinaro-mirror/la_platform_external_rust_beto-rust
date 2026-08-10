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

//! # Unified Protocol HTTP/3 Authentication
//!
//! Orchestrates the delegated Unified Protocol authentication flow over QUIC/TLS 1.3.
//! Maps the connection's `AuthMode` (containing role-specific `ClientAuthDelegate` or
//! `ServerAuthDelegate`) into BoringSSL configurations.
//!
//! The implementation supports:
//! - **Authentication Type 1 (Public Keys)**: Mutual raw public key authentication.
//! - **Authentication Type 4 (Manual PIN Comparison) Fallback**: Unauthenticated connection
//!   using the well-known PSK when no client certificate authorities are offered.

use crate::implementation::auth::bssl_interim::UpTlsConnectionRef;
use crate::{
    implementation::auth::{
        bssl_auth_extension::{OfferedPsks, PublicKeyIdentitiesExt},
        bssl_interim,
    },
    AuthError, AuthStatus, ClientAuthDelegate, Http3Error, ServerAuthDecision, ServerAuthDelegate,
    ServerConnectionAuthSession,
};
use bssl_tls::connection::lifecycle::{HandshakeComplete, HandshakeInfo};
use bssl_tls::context::TlsMode;
use bssl_tls::credentials::{
    early_callback::{ClientHello, EarlyCallback, EarlyCallbackResult, ExtensionType},
    CertificateChainIterator, CertificateType, CertificateVerificationMode, PskHash,
    SignatureAlgorithm, TlsCredential, VerifyCertificate, VerifyCertificateAccepted,
    VerifyCertificateContext, VerifyCertificateRejected, VerifyCertificateTask,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use unified_protocol_common::{AuthMode, PublicKeyIdentities, SubjectPublicKeyInfo};

/// The list of supported TLS signature algorithms.
/// Reference: UP Spec Section 3.3.1
const SUPPORTED_SIGNATURE_ALGORITHMS: &[SignatureAlgorithm] = &[
    SignatureAlgorithm::Mldsa65,
    SignatureAlgorithm::Mldsa44,
    SignatureAlgorithm::Ed25519,
    SignatureAlgorithm::EcdsaSecp256r1Sha256,
    SignatureAlgorithm::RsaPssRsaeSha256,
    SignatureAlgorithm::RsaPkcs1Sha256,
];

const TLSEXT_TYPE_CERTIFICATE_AUTHORITIES: u16 =
    bssl_sys::TLSEXT_TYPE_certificate_authorities as u16;

/// Intercepts the early `ClientHello` wire extensions and routes the incoming QUIC handshake.
///
/// Parses incoming client CA extensions (extension 47) containing `PublicKeyIdentities` and
/// evaluates the core handshake routing forks (Mutual RPK, PSK Fallbacks, and Manual PIN).
struct UpServerCertSelector {
    delegate: Arc<dyn ServerAuthDelegate>,
}

impl EarlyCallback<TlsMode> for UpServerCertSelector {
    fn process(&self, client_hello: &mut ClientHello<'_, TlsMode>) -> EarlyCallbackResult {
        let mut configure = || -> Result<(), Http3Error> {
            let rpk_identities = parse_rpk_identities_from_client_hello(client_hello)?;
            let psk_labels = parse_psk_identities_from_client_hello(client_hello)?;

            let decision = self
                .delegate
                .resolve_handshake_auth(rpk_identities.as_ref(), &psk_labels)
                .map_err(|e| Http3Error::InternalError(format!("Delegate failed: {:?}", e)))?;

            let mut conn = client_hello.connection_mut();

            match decision {
                ServerAuthDecision::MutualRpk {
                    local_public_key,
                    return_public_key_identities,
                    session,
                } => {
                    // Register UpServerCertVerifier
                    let verifier = UpServerCertVerifier { session: session.clone() };
                    conn.set_certificate_verifier(
                        CertificateVerificationMode::PeerCertMandatory,
                        verifier,
                    );

                    let mut up_tls_conn = UpTlsConnectionRef::from_client_hello(client_hello);

                    // Configure server RPK public key
                    configure_rpk_on_connection(&mut up_tls_conn, &local_public_key.0)?;

                    up_tls_conn.set_private_key_method(
                        bssl_interim::ConnectionSigningState::Server(session),
                    );

                    // Request client RPK using the server's returned public key identities
                    set_rpk_identities_for_certificate_request(
                        &mut up_tls_conn,
                        &return_public_key_identities,
                    )?;
                }
                ServerAuthDecision::PreSharedKey { psk } => {
                    let cred = TlsCredential::new_pre_shared_key(
                        &psk.psk,
                        &psk.identity.0,
                        PskHash::Sha256,
                        b"",
                    )
                    .map_err(|e| {
                        Http3Error::InternalError(format!("Failed to create PSK: {:?}", e))
                    })?;
                    conn.add_credential(&cred)?;
                }
                ServerAuthDecision::Abort => {
                    return Err(Http3Error::InternalError(
                        "Handshake aborted by delegate".to_string(),
                    ));
                }
            };
            Ok(())
        };

        match configure() {
            Ok(()) => EarlyCallbackResult::Success,
            Err(e) => {
                log::warn!("Server certificate selection failed: {:?}", e);
                EarlyCallbackResult::ErrorResult
            }
        }
    }
}

/// Evaluates the client's returned `Certificate` record using the connection's auth session.
///
/// Extracts the client's raw public key from the certificate verification context and delegates
/// client key verification to `ServerConnectionAuthSession::verify_client_key`.
struct UpServerCertVerifier {
    session: Arc<dyn ServerConnectionAuthSession>,
}

impl VerifyCertificate for UpServerCertVerifier {
    fn verify<'a>(
        &self,
        ctx: &'a VerifyCertificateContext,
        _certs: CertificateChainIterator<'a>,
    ) -> Box<dyn VerifyCertificateTask> {
        log::info!("UpServerCertVerifier::verify called");
        let verify_delegated = || -> Result<(), AuthError> {
            let actual_pub_key = ctx
                .get_peer_raw_public_key()
                .ok_or(AuthError::TlsProtocolError("Missing peer public key".to_string()))?;
            self.session.verify_client_key(&SubjectPublicKeyInfo(actual_pub_key))?;
            Ok(())
        };

        match verify_delegated() {
            Ok(()) => Box::new(VerifyCertificateAccepted),
            Err(e) => {
                log::warn!("Server verification failed: {:?}", e);
                Box::new(VerifyCertificateRejected(None))
            }
        }
    }
}

/// Evaluates the server's returned `Certificate` record and CA list against expected credentials.
///
/// Extracts the server's raw public key and returned CA extension (`PublicKeyIdentities`), and
/// delegates server public key verification to `ClientAuthDelegate::verify_server_identity` and
/// client session resolution to `ClientAuthDelegate::resolve_client_identity`.
struct UpClientCertVerifier {
    delegate: Arc<dyn ClientAuthDelegate>,
}

impl VerifyCertificate for UpClientCertVerifier {
    fn verify<'a>(
        &self,
        ctx: &'a VerifyCertificateContext,
        _certs: CertificateChainIterator<'a>,
    ) -> Box<dyn VerifyCertificateTask> {
        let verify_delegated = || -> Result<(), AuthError> {
            let actual = ctx
                .get_peer_raw_public_key()
                .ok_or(AuthError::TlsProtocolError("Missing peer public key".to_string()))?;
            let mut up_tls_conn = UpTlsConnectionRef::from_verify_certificate_context(ctx);

            // Get the server-requested CAs to extract the return CA hashes
            let rpk_identities = parse_rpk_identities_from_certificate_request(&up_tls_conn)?;

            self.delegate.verify_server_identity(&SubjectPublicKeyInfo(actual), &rpk_identities)?;

            // Dynamically resolve and bind local private key handle upon receiving the
            // server's CertificateRequest / CA extension.
            let (session, public_key) = self.delegate.resolve_client_identity(&rpk_identities)?;

            // Dynamically configure the client RPK credential on the connection reference
            configure_rpk_on_connection(&mut up_tls_conn, &public_key.0).map_err(|e| {
                AuthError::TlsProtocolError(format!("Failed to configure RPK: {:?}", e))
            })?;

            up_tls_conn
                .set_private_key_method(bssl_interim::ConnectionSigningState::Client(session));

            Ok(())
        };

        match verify_delegated() {
            Ok(()) => Box::new(VerifyCertificateAccepted),
            Err(e) => {
                log::warn!("Client verification failed: {:?}", e);
                Box::new(VerifyCertificateRejected(None))
            }
        }
    }
}

// TODO: Delete this function along with `AuthMode::PreSharedKey`.
/// Represents a derived PSK and its identity label. Note that when used with BoringSSL,
/// these are used as input to RFC 9258 PSK importation, meaning the actual wire identity
/// and handshake key will be further derived.
///
/// Specifically, the 8-byte `identity` (derived via HKDF-SHA256 from the seed) is used
/// as the `external_identity` in RFC 9258. BoringSSL will serialize this on the wire
/// enveloped inside an `ImportedIdentity` struct, which prepends a 2-byte length prefix
/// to the 8-byte label, followed by context, protocol, and KDF identifiers.
pub(crate) struct DerivedPsk {
    pub(crate) psk: [u8; 32],
    pub(crate) identity: [u8; 8],
}

impl DerivedPsk {
    const PSK_INFO: &'static [u8] = b"UP_TLSPSK_Key";
    const IDENTITY_INFO: &'static [u8] = b"UP_TLSPSK_Label";

    /// Derives the PSK and identity (label) deterministically from the master key seed.
    pub(crate) fn derive(key_seed: &[u8]) -> Result<Self, Http3Error> {
        use bssl_crypto::hkdf::{HkdfSha256, Salt};

        let mut psk = [0u8; 32];
        HkdfSha256::derive_into(key_seed, Salt::None, Self::PSK_INFO, &mut psk)
            .map_err(|_| Http3Error::InternalError("HKDF failed for key".to_string()))?;

        let mut identity = [0u8; 8];
        HkdfSha256::derive_into(key_seed, Salt::None, Self::IDENTITY_INFO, &mut identity)
            .map_err(|_| Http3Error::InternalError("HKDF failed for label".to_string()))?;

        Ok(Self { psk, identity })
    }

    /// Checks if the given identity matches the well-known PSK label.
    /// The well-known label is cached after the first derivation.
    pub(crate) fn is_well_known_psk_label(identity: &[u8]) -> bool {
        static WELL_KNOWN_LABEL: OnceLock<[u8; 8]> = OnceLock::new();
        let well_known = WELL_KNOWN_LABEL.get_or_init(|| {
            Self::derive(unified_protocol_common::WELL_KNOWN_PSK_SEED)
                .map(|d| d.identity)
                .expect("Failed to derive well-known PSK label")
        });
        identity == well_known
    }
}

// TODO: Delete this function along with `AuthMode::PreSharedKey`.
/// Derives standard BoringSSL `TlsCredential` PSK representations from a 32-byte master seed.
///
/// Bridges the Unified Protocol symmetric security posture (generating wire HKDF binders for
/// `UP_TLSPSK_Key` and `UP_TLSPSK_Label` per UP specification) into BoringSSL's internal credential
/// store, configuring it for RFC 9258 PSK importation.
///
/// Under the hood, `TlsCredential::new_pre_shared_key` uses BoringSSL's RFC 9258 PSK
/// importation API. This causes BoringSSL to serialize the 8-byte `identity` (derived PSK label)
/// on the wire enveloped inside an `ImportedIdentity` struct (prefixed with its own length,
/// followed by context, protocol, and KDF identifiers). The resulting wire format for the
/// identity field in `ClientHello` is:
/// `[outer_len (2 bytes)] [inner_ext_id_len (2 bytes)] [8-byte label] [context_len (2 bytes)] [protocol (2 bytes)] [kdf (2 bytes)]`
/// For empty context, this results in a 16-byte payload.
fn create_psk_credential(key_seed: &[u8]) -> Result<TlsCredential, Http3Error> {
    let derived = DerivedPsk::derive(key_seed)?;
    TlsCredential::new_pre_shared_key(&derived.psk, &derived.identity, PskHash::Sha256, b"")
        .map_err(|e| Http3Error::InternalError(format!("Failed to create PSK: {:?}", e)))
}

// TODO: Delete this function along with `AuthMode::PreSharedKey`.
/// Configures a context builder to use a PSK credential derived from the given seed.
fn configure_psk_on_context(
    builder: &mut bssl_tls::context::TlsContextBuilder,
    key_seed: &[u8],
) -> Result<(), Http3Error> {
    let cred = create_psk_credential(key_seed)?;
    builder.with_credential(cred)?;
    Ok(())
}

/// Derives a `UpTlsCredential` RPK representation from public key SPKI DER bytes.
fn create_rpk_up_credential(
    public_key_spki: &[u8],
) -> Result<bssl_interim::UpTlsCredential, Http3Error> {
    bssl_interim::create_custom_rpk_up_credential(public_key_spki)
}

/// Configures a connection reference to use an RPK credential derived from public key SPKI bytes.
fn configure_rpk_on_connection(
    up_tls_conn: &mut UpTlsConnectionRef<'_>,
    public_key_spki: &[u8],
) -> Result<(), Http3Error> {
    let cred = create_rpk_up_credential(public_key_spki)?;
    up_tls_conn.add_credential(&cred)?;
    Ok(())
}

/// Encodes and sets the provided `PublicKeyIdentities` as the Certificate Authority (CA) list
/// in the outgoing server `CertificateRequest` flight.
///
/// This instructs the client to authenticate using one of the offered public key identities.
fn set_rpk_identities_for_certificate_request(
    up_tls_conn: &mut UpTlsConnectionRef<'_>,
    rpk_identities: &unified_protocol_common::PublicKeyIdentities,
) -> Result<(), Http3Error> {
    let ca_names = rpk_identities.encode_as_ca_names();
    let slices: Vec<&[u8]> = ca_names.iter().map(|v| v.as_slice()).collect();
    up_tls_conn.set_certificate_request_ca_names(&slices)?;
    Ok(())
}

/// Encodes and sets the provided `PublicKeyIdentities` as the Certificate Authority (CA) list
/// in the outgoing client `ClientHello` message.
///
/// This advertises the client's supported public key identities to the server.
fn set_rpk_identities_for_client_hello(
    up_tls_conn: &mut UpTlsConnectionRef<'_>,
    rpk_identities: &unified_protocol_common::PublicKeyIdentities,
) -> Result<(), Http3Error> {
    let ca_names = rpk_identities.encode_as_ca_names();
    let slices: Vec<&[u8]> = ca_names.iter().map(|v| v.as_slice()).collect();
    up_tls_conn.set_client_hello_ca_names(&slices)?;
    Ok(())
}

/// Parses `PublicKeyIdentities` from the `certificate_authorities` extension in `ClientHello`.
///
/// Returns `Ok(None)` if the extension is missing, or an error if it is malformed.
fn parse_rpk_identities_from_client_hello(
    client_hello: &ClientHello<'_, TlsMode>,
) -> Result<Option<PublicKeyIdentities>, Http3Error> {
    let ext_payload =
        client_hello.get_extension(ExtensionType(TLSEXT_TYPE_CERTIFICATE_AUTHORITIES));
    match ext_payload {
        Some(bytes) => PublicKeyIdentities::parse_from_wire(bytes).map(Some).ok_or_else(|| {
            Http3Error::AuthenticationFailed(AuthError::TlsProtocolError(
                "Malformed certificate_authorities extension".to_string(),
            ))
        }),
        None => Ok(None),
    }
}

/// Parses PSK identities from the `pre_shared_key` extension in `ClientHello`.
///
/// Note that this expects the identities to be wrapped in RFC 9258 ImportedIdentity envelopes.
fn parse_psk_identities_from_client_hello(
    client_hello: &ClientHello<'_, TlsMode>,
) -> Result<Vec<unified_protocol_common::PskIdentity>, Http3Error> {
    let ext_payload = client_hello.get_extension(ExtensionType::PRE_SHARED_KEY);
    match ext_payload {
        Some(bytes) => {
            let offered = OfferedPsks::parse(bytes).ok_or_else(|| {
                Http3Error::AuthenticationFailed(AuthError::TlsProtocolError(
                    "Malformed pre_shared_key extension".to_string(),
                ))
            })?;
            Ok(offered.extract_external_psk_labels())
        }
        None => Ok(Vec::new()),
    }
}

/// Parses `PublicKeyIdentities` from the server-requested CA list received in the
/// `CertificateRequest`.
fn parse_rpk_identities_from_certificate_request(
    up_tls_conn: &UpTlsConnectionRef<'_>,
) -> Result<PublicKeyIdentities, AuthError> {
    let cas = up_tls_conn
        .get_server_requested_ca_list()
        .ok_or(AuthError::TlsProtocolError("Missing server requested CAs".to_string()))?;
    let slices: Vec<&[u8]> = cas.iter().map(|v| v.as_slice()).collect();
    PublicKeyIdentities::parse_from_dn_list(&slices)
        .ok_or(AuthError::TlsProtocolError("Failed to parse CAs".to_string()))
}

/// Configures the server-side context engine.
fn configure_server_auth_context(
    builder: &mut bssl_tls::context::TlsContextBuilder,
) -> Result<(), Http3Error> {
    // Enable bidirectional raw public key acceptance
    builder.with_accepted_peer_cert_types(&[CertificateType::Rpk, CertificateType::X509])?;
    builder.with_available_client_cert_types(&[CertificateType::Rpk, CertificateType::X509])?;
    builder.with_signature_verification_algorithm_preferences(SUPPORTED_SIGNATURE_ALGORITHMS)?;
    builder.with_signing_algorithm_preferences(SUPPORTED_SIGNATURE_ALGORITHMS)?;
    Ok(())
}

/// Configures the client-side context engine.
fn configure_client_auth_context(
    builder: &mut bssl_tls::context::TlsContextBuilder,
) -> Result<(), Http3Error> {
    // Enable raw public key evaluation engine. X509 must be kept in accepted types to allow PSK
    // fallback handshakes, as BoringSSL defaults the peer cert type to X509 when the
    // server_certificate_type extension is absent.
    builder.with_accepted_peer_cert_types(&[CertificateType::Rpk, CertificateType::X509])?;
    builder.with_available_client_cert_types(&[CertificateType::Rpk])?;
    builder.with_signature_verification_algorithm_preferences(SUPPORTED_SIGNATURE_ALGORITHMS)?;
    builder.with_signing_algorithm_preferences(SUPPORTED_SIGNATURE_ALGORITHMS)?;
    Ok(())
}

/// Initializes the BoringSSL `TlsContextBuilder` with appropriate credentials, selectors, and
/// verifiers.
///
/// Orchestrates the top-level Unified Protocol cryptographic posture, mapping multi-dimensional
/// `AuthMode` (Mutual RPK, PSK, or Unauthenticated) into concrete BoringSSL state engines.
fn configure_ssl_builder_for_server_auth(
    builder: &mut bssl_tls::context::TlsContextBuilder,
    auth_mode: &AuthMode,
) -> Result<(), Http3Error> {
    match auth_mode {
        AuthMode::Server(_) => {
            configure_server_auth_context(builder)?;
        }
        AuthMode::PreSharedKey { key_seed } => {
            configure_psk_on_context(builder, key_seed)?;
        }
        AuthMode::Unauthenticated => {
            configure_psk_on_context(builder, unified_protocol_common::WELL_KNOWN_PSK_SEED)?;
        }
        AuthMode::Client(_) => {
            return Err(Http3Error::AuthenticationFailed(AuthError::TlsProtocolError(
                "Role mismatch: expected server config".to_string(),
            )));
        }
    }
    Ok(())
}

fn configure_ssl_builder_for_client_auth(
    builder: &mut bssl_tls::context::TlsContextBuilder,
    auth_mode: &AuthMode,
) -> Result<(), Http3Error> {
    match auth_mode {
        AuthMode::Client(_) => {
            configure_client_auth_context(builder)?;
        }
        AuthMode::PreSharedKey { key_seed } => {
            configure_psk_on_context(builder, key_seed)?;
        }
        AuthMode::Unauthenticated => {
            configure_psk_on_context(builder, unified_protocol_common::WELL_KNOWN_PSK_SEED)?;
        }
        AuthMode::Server(_) => {
            return Err(Http3Error::AuthenticationFailed(AuthError::TlsProtocolError(
                "Role mismatch: expected client config".to_string(),
            )));
        }
    }
    Ok(())
}

/// Constructs a server-side `quiche::Config` configured with the custom BoringSSL TLS context
/// engine.
///
/// Provides the primary entrypoint for upper HTTP/3 connection layers to instantiate fully
/// configured,
/// policy-enforcing QUIC configuration structures for server execution roles.
pub(crate) fn create_server_quiche_config(
    auth_mode: &AuthMode,
) -> Result<quiche::Config, Http3Error> {
    let mut builder = bssl_tls::context::TlsContextBuilder::new_tls();
    if let AuthMode::Server(delegate) = auth_mode {
        let selector = UpServerCertSelector { delegate: delegate.clone() };
        builder.with_early_callback(selector);
    }
    configure_ssl_builder_for_server_auth(&mut builder, auth_mode)?;
    let config = quiche::Config::with_bssl_tls_ctx_builder(quiche::PROTOCOL_VERSION, builder)?;
    Ok(config)
}

/// Constructs a client-side `quiche::Config` configured with the custom BoringSSL TLS context
/// engine.
///
/// Provides the primary entrypoint for upper HTTP/3 connection layers to instantiate fully
/// configured, policy-enforcing QUIC configuration structures for client execution roles.
pub(crate) fn create_client_quiche_config(
    auth_mode: &AuthMode,
) -> Result<quiche::Config, Http3Error> {
    let mut builder = bssl_tls::context::TlsContextBuilder::new_tls();
    configure_ssl_builder_for_client_auth(&mut builder, auth_mode)?;
    let config = quiche::Config::with_bssl_tls_ctx_builder(quiche::PROTOCOL_VERSION, builder)?;
    Ok(config)
}

/// Configures the client's offered identities in the `ClientHello` wire extensions (specifically
/// the `PublicKeyIdentities` formatted as CA names) prior to initiating the handshake.
///
/// # Why this cannot be done at the `SSL_CTX` level
/// The `PublicKeyIdentities` structure contains a random 4-byte `salt` that must be freshly
/// generated for each distinct connection attempt to guarantee cryptographic freshness and prevent
/// replay attacks. Because this salt (and the resulting HKDF/SSHF hashes derived from it) is
/// unique to every single connection attempt, it cannot be shared across multiple connections via
/// a global `SSL_CTX`. Therefore, it must be injected directly into the underlying `SSL`
/// connection reference (`quiche::Connection`) prior to initiating the handshake.
pub(crate) fn configure_client_hello_identities(
    conn: &mut quiche::Connection,
    auth_mode: &AuthMode,
) -> Result<(), Http3Error> {
    assert!(!conn.is_server(), "Role mismatch: expected client connection");

    match auth_mode {
        AuthMode::Client(delegate) => {
            let conn_ref = conn
                .bssl_tls_conn_ref::<bssl_tls::connection::Client, bssl_tls::context::TlsMode>();

            let offers = delegate.get_auth_offers();

            if let Some(rpk_identities) = offers.public_key_identities {
                let mut up_tls_conn = UpTlsConnectionRef::from_tls_connection(conn_ref);
                set_rpk_identities_for_client_hello(&mut up_tls_conn, &rpk_identities)?;
            }

            let mut handshake_conn = conn_ref.in_handshake().ok_or_else(|| {
                Http3Error::InternalError("Connection not in handshake state".to_string())
            })?;
            let verifier = UpClientCertVerifier { delegate: delegate.clone() };
            handshake_conn
                .set_certificate_verifier(CertificateVerificationMode::PeerCertMandatory, verifier);

            if let Some(pre_shared_keys) = offers.pre_shared_keys {
                for psk in pre_shared_keys {
                    let cred = TlsCredential::new_pre_shared_key(
                        &psk.psk,
                        &psk.identity.0,
                        PskHash::Sha256,
                        b"",
                    )
                    .map_err(|e| {
                        Http3Error::InternalError(format!("Failed to create PSK: {:?}", e))
                    })?;
                    handshake_conn.add_credential(&cred)?;
                }
            }
        }
        AuthMode::PreSharedKey { .. } | AuthMode::Unauthenticated => {
            // Configured on context level.
        }
        AuthMode::Server(_) => {
            return Err(Http3Error::AuthenticationFailed(AuthError::TlsProtocolError(
                "Role mismatch: expected client config".to_string(),
            )));
        }
    }
    Ok(())
}

fn export_from_conn_ref<Role>(
    conn_ref: &mut bssl_tls::connection::TlsConnection<Role, bssl_tls::context::TlsMode>,
    c_label: &std::ffi::CStr,
    tls_keying_material: &mut [u8],
) -> Result<(), Http3Error> {
    let established = conn_ref
        .established()
        .ok_or_else(|| Http3Error::InternalError("TLS connection not established".to_string()))?;
    established.export_keying_material(c_label, None, tls_keying_material).map_err(|e| {
        Http3Error::InternalError(format!("Failed to export keying material: {:?}", e))
    })?;
    Ok(())
}

pub(crate) fn export_tls_keying_material(
    conn: &mut quiche::Connection,
    is_server: bool,
    out_len: usize,
    label: &str,
) -> Result<Vec<u8>, Http3Error> {
    let mut tls_keying_material = vec![0u8; out_len];
    let c_label =
        std::ffi::CString::new(label).map_err(|e| Http3Error::InternalError(e.to_string()))?;

    if is_server {
        assert!(conn.is_server(), "Role mismatch: expected server connection");
        let mut conn_ref =
            conn.bssl_tls_conn_ref::<bssl_tls::connection::Server, bssl_tls::context::TlsMode>();
        export_from_conn_ref(&mut conn_ref, c_label.as_c_str(), &mut tls_keying_material)?;
    } else {
        assert!(!conn.is_server(), "Role mismatch: expected client connection");
        let mut conn_ref =
            conn.bssl_tls_conn_ref::<bssl_tls::connection::Client, bssl_tls::context::TlsMode>();
        export_from_conn_ref(&mut conn_ref, c_label.as_c_str(), &mut tls_keying_material)?;
    }

    Ok(tls_keying_material)
}

impl From<bssl_tls::errors::Error> for Http3Error {
    fn from(e: bssl_tls::errors::Error) -> Self {
        Http3Error::InternalError(format!("bssl_tls error: {:?}", e))
    }
}

/// Extracts the selected PSK credential from the handshake info and determines the auth status.
fn extract_psk_auth_status(hs: &HandshakeInfo) -> Option<AuthStatus> {
    let cred = hs.get_selected_credential()?;
    let id = cred.get_pre_shared_key_id()?;

    let mut label = [0u8; 8];
    if id.len() == 8 {
        label.copy_from_slice(id);
        Some(AuthStatus::PskAuthenticated {
            selected_identity: unified_protocol_common::PskIdentity(label),
        })
    } else {
        log::error!("Invalid PSK ID length: {}", id.len());
        None
    }
}

pub(crate) struct ClientHandshakeComplete {
    pub(crate) status_share: Arc<Mutex<Option<AuthStatus>>>,
}

impl HandshakeComplete for ClientHandshakeComplete {
    fn handshake_complete(&mut self, hs: &HandshakeInfo) {
        if let Some(status) = extract_psk_auth_status(hs) {
            *self.status_share.lock().unwrap() = Some(status);
        }
    }
}

pub(crate) struct ServerHandshakeComplete {
    pub(crate) status_share: Arc<Mutex<Option<AuthStatus>>>,
}

impl HandshakeComplete for ServerHandshakeComplete {
    fn handshake_complete(&mut self, hs: &HandshakeInfo) {
        if let Some(status) = extract_psk_auth_status(hs) {
            *self.status_share.lock().unwrap() = Some(status);
        }
    }
}
