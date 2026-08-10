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

use crate::{AuthError, AuthMode, Http3Error};

fn generate_dummy_cert(
    key: &boring::pkey::PKey<boring::pkey::Private>,
) -> Result<boring::x509::X509, Http3Error> {
    let mut x509_name_builder = boring::x509::X509NameBuilder::new()
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    x509_name_builder
        .append_entry_by_text("CN", "DummyAuthCert")
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    let x509_name = x509_name_builder.build();

    let mut x509_builder =
        boring::x509::X509Builder::new().map_err(|e| Http3Error::InternalError(e.to_string()))?;
    x509_builder
        .set_subject_name(&x509_name)
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    x509_builder
        .set_issuer_name(&x509_name)
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    x509_builder.set_pubkey(key).map_err(|e| Http3Error::InternalError(e.to_string()))?;

    let not_before = boring::asn1::Asn1Time::days_from_now(0)
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    let not_after = boring::asn1::Asn1Time::days_from_now(1)
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    x509_builder
        .set_not_before(&not_before)
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    x509_builder.set_not_after(&not_after).map_err(|e| Http3Error::InternalError(e.to_string()))?;
    x509_builder
        .sign(key, boring::hash::MessageDigest::sha256())
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    Ok(x509_builder.build())
}

fn configure_ssl_builder_for_auth(
    builder: &mut boring::ssl::SslContextBuilder,
    auth_mode: &AuthMode,
    is_server: bool,
) -> Result<(), Http3Error> {
    match auth_mode {
        AuthMode::PreSharedKey { .. } => {
            todo!()
        }
        AuthMode::Client(_) | AuthMode::Server(_) => {
            return Err(Http3Error::AuthenticationFailed(AuthError::TlsProtocolError(
                "Client/Server auth modes are not supported in boring stub".to_string(),
            )));
        }
        AuthMode::Unauthenticated => {
            if is_server {
                let group =
                    boring::ec::EcGroup::from_curve_name(boring::nid::Nid::X9_62_PRIME256V1)
                        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
                let ec_key = boring::ec::EcKey::generate(&group)
                    .map_err(|e| Http3Error::InternalError(e.to_string()))?;
                let pkey = boring::pkey::PKey::from_ec_key(ec_key)
                    .map_err(|e| Http3Error::InternalError(e.to_string()))?;
                let cert = generate_dummy_cert(&pkey)?;
                builder
                    .set_certificate(&cert)
                    .map_err(|e| Http3Error::InternalError(e.to_string()))?;
                builder
                    .set_private_key(&pkey)
                    .map_err(|e| Http3Error::InternalError(e.to_string()))?;
            }
        }
    }
    Ok(())
}

pub(crate) fn configure_client_hello_identities(
    _conn: &mut quiche::Connection,
    _auth_mode: &AuthMode,
) -> Result<(), Http3Error> {
    Ok(())
}

pub(crate) fn create_server_quiche_config(
    auth_mode: &AuthMode,
) -> Result<quiche::Config, Http3Error> {
    let mut builder = boring::ssl::SslContextBuilder::new(boring::ssl::SslMethod::tls())
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    configure_ssl_builder_for_auth(&mut builder, auth_mode, true)?;
    let config = quiche::Config::with_boring_ssl_ctx_builder(quiche::PROTOCOL_VERSION, builder)?;
    Ok(config)
}

pub(crate) fn create_client_quiche_config(
    auth_mode: &AuthMode,
) -> Result<quiche::Config, Http3Error> {
    let mut builder = boring::ssl::SslContextBuilder::new(boring::ssl::SslMethod::tls())
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    configure_ssl_builder_for_auth(&mut builder, auth_mode, false)?;
    let config = quiche::Config::with_boring_ssl_ctx_builder(quiche::PROTOCOL_VERSION, builder)?;
    Ok(config)
}

pub(crate) fn export_tls_keying_material(
    conn: &mut quiche::Connection,
    _is_server: bool,
    out_len: usize,
    label: &str,
) -> Result<Vec<u8>, Http3Error> {
    let ssl: &mut boring::ssl::SslRef = conn.as_mut();
    let mut tls_keying_material = vec![0u8; out_len];
    ssl.export_keying_material(&mut tls_keying_material, label, None)
        .map_err(|e| crate::Http3Error::InternalError(e.to_string()))?;
    Ok(tls_keying_material)
}
