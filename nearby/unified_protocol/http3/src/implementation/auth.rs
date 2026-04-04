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
//
//

use crate::{AuthMode, Http3Error};

#[cfg(not(feature = "blaze"))]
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

#[cfg(not(feature = "blaze"))]
pub(crate) fn configure_ssl_builder_for_auth(
    builder: &mut boring::ssl::SslContextBuilder,
    auth_mode: &AuthMode,
    is_server: bool,
) -> Result<(), Http3Error> {
    match auth_mode {
        AuthMode::RawPublicKey { .. } => {
            todo!();
        }
        AuthMode::PreSharedKey { .. } => {
            todo!()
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

#[cfg(not(feature = "blaze"))]
pub(crate) fn generate_tls_keying_material(
    ssl: &mut boring::ssl::SslRef,
    auth_mode: &AuthMode,
) -> Result<Vec<u8>, Http3Error> {
    match auth_mode {
        AuthMode::Unauthenticated => {
            let mut tls_keying_material = vec![0u8; 32];
            ssl.export_keying_material(&mut tls_keying_material, "DDP_PinBinder", None)
                .map_err(|e| Http3Error::InternalError(e.to_string()))?;
            Ok(tls_keying_material)
        }
        AuthMode::RawPublicKey { .. } => {
            todo!()
        }
        AuthMode::PreSharedKey { .. } => {
            todo!()
        }
    }
}
