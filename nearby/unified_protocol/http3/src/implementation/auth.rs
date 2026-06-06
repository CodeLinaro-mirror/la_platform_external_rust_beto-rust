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

#[cfg(not(any(feature = "blaze", feature = "soong")))]
use crate::{AuthMode, Http3Error};

#[cfg(not(any(feature = "blaze", feature = "soong")))]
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

#[cfg(not(any(feature = "blaze", feature = "soong")))]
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

#[cfg(not(any(feature = "blaze", feature = "soong")))]
pub(crate) fn export_tls_keying_material(
    ssl: &mut boring::ssl::SslRef,
    out_len: usize,
    label: &str,
) -> Result<Vec<u8>, Http3Error> {
    let mut tls_keying_material = vec![0u8; out_len];
    ssl.export_keying_material(&mut tls_keying_material, label, None)
        .map_err(|e| Http3Error::InternalError(e.to_string()))?;
    Ok(tls_keying_material)
}

#[cfg(feature = "blaze")]
pub(crate) fn export_tls_keying_material(
    ssl: *mut bssl_sys::SSL,
    out_len: usize,
    label: &str,
) -> Result<Vec<u8>, crate::Http3Error> {
    let mut out = vec![0u8; out_len];
    let label_cstr = std::ffi::CString::new(label)
        .map_err(|e| crate::Http3Error::InternalError(format!("Invalid label: {}", e)))?;
    // Safety:
    // - `ssl` is a valid pointer to an `SSL` structure managed by `quiche`.
    // - `out` is a valid mutable slice of length `out_len`.
    // - `label_cstr` is a valid null-terminated string.
    let rc = unsafe {
        bssl_sys::SSL_export_keying_material(
            ssl,
            out.as_mut_ptr(),
            out_len,
            label_cstr.as_ptr(),
            label_cstr.to_bytes().len(),
            std::ptr::null(),
            0,
            0,
        )
    };
    if rc == 1 {
        Ok(out)
    } else {
        Err(crate::Http3Error::InternalError("Failed to export keying material".to_string()))
    }
}

#[cfg(feature = "blaze")]
pub(crate) fn configure_ssl_builder_for_auth(
    quiche_config: &mut quiche::Config,
    auth_mode: &crate::AuthMode,
    _is_server: bool,
) -> Result<(), crate::Http3Error> {
    match auth_mode {
        crate::AuthMode::RawPublicKey { .. } => {
            todo!();
        }
        crate::AuthMode::PreSharedKey { .. } => {
            todo!()
        }
        crate::AuthMode::Unauthenticated => {
            let ctx_ptr = quiche_config.bssl_ctx_ptr();
            let key = b"dummy_psk_key_bytes_32_bytes_at_least";
            let identity = b"dummy_identity";

            // SAFETY: We are calling BoringSSL FFI functions. We ensure pointers are valid.
            unsafe {
                let hash = bssl_sys::EVP_sha256();
                let cred = bssl_sys::SSL_CREDENTIAL_new_pre_shared_key(
                    key.as_ptr(),
                    key.len(),
                    identity.as_ptr(),
                    identity.len(),
                    hash,
                    std::ptr::null(),
                    0,
                );
                if cred.is_null() {
                    return Err(crate::Http3Error::InternalError(
                        "Failed to create SSL_CREDENTIAL for PSK".to_string(),
                    ));
                }

                let rc = bssl_sys::SSL_CTX_add1_credential(ctx_ptr, cred);
                if rc != 1 {
                    bssl_sys::SSL_CREDENTIAL_free(cred);
                    return Err(crate::Http3Error::InternalError(
                        "Failed to add credential to SSL_CTX".to_string(),
                    ));
                }

                // SSL_CTX_add1_credential increments the reference count, so we must free our reference.
                bssl_sys::SSL_CREDENTIAL_free(cred);
            }
        }
    }
    Ok(())
}
