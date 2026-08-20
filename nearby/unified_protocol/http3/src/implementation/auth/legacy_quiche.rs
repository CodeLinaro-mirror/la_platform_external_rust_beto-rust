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

use crate::implementation::test_certs::{TEST_SERVER_CERT, TEST_SERVER_KEY};
use crate::{AuthMode, Http3Error};
use std::io::Write;

fn create_quiche_config(
    _auth_mode: &AuthMode,
    is_server: bool,
) -> Result<quiche::Config, Http3Error> {
    let mut quiche_config = quiche::Config::new(quiche::PROTOCOL_VERSION)?;

    if is_server {
        // Use tempfile to write the certificate and the private key to files for Quiche to read.
        let mut cert_file = tempfile::Builder::new()
            .suffix(".crt")
            .tempfile()
            .map_err(|e| Http3Error::InternalError(e.to_string()))?;
        cert_file
            .write_all(TEST_SERVER_CERT.as_bytes())
            .map_err(|e| Http3Error::InternalError(e.to_string()))?;
        let cert_path = cert_file
            .path()
            .to_str()
            .ok_or(Http3Error::InternalError("Failed to get certificate file path".to_string()))?;
        quiche_config.load_cert_chain_from_pem_file(cert_path)?;

        let mut key_file = tempfile::Builder::new()
            .suffix(".key")
            .tempfile()
            .map_err(|e| Http3Error::InternalError(e.to_string()))?;
        key_file
            .write_all(TEST_SERVER_KEY.as_bytes())
            .map_err(|e| Http3Error::InternalError(e.to_string()))?;
        let key_path = key_file
            .path()
            .to_str()
            .ok_or(Http3Error::InternalError("Failed to get private key file path".to_string()))?;
        quiche_config.load_priv_key_from_pem_file(key_path)?;
    }

    Ok(quiche_config)
}

pub(crate) fn create_server_quiche_config(
    auth_mode: &AuthMode,
) -> Result<quiche::Config, Http3Error> {
    create_quiche_config(auth_mode, true)
}

pub(crate) fn create_client_quiche_config(
    auth_mode: &AuthMode,
) -> Result<quiche::Config, Http3Error> {
    create_quiche_config(auth_mode, false)
}

pub(crate) fn export_tls_keying_material(
    _conn: &mut quiche::Connection,
    _is_server: bool,
    _out_len: usize,
    _label: &str,
) -> Result<Vec<u8>, Http3Error> {
    Err(Http3Error::InternalError(
        "Export TLS keying material is not implemented for Soong".to_string(),
    ))
}

pub(crate) fn configure_client_hello_identities(
    _conn: &mut quiche::Connection,
    _auth_mode: &AuthMode,
) -> Result<(), Http3Error> {
    Ok(())
}
