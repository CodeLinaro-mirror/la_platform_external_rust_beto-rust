// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::credentials::utils::credentials::{
    HMAC_KEY_BYTE_SIZE, IDENTITY_TOKEN_V0_BYTE_SIZE, IDENTITY_TOKEN_V1_BYTE_SIZE,
    KEY_SEED_BYTE_SIZE,
};
use crate::credentials::utils::encryption;
use crate::errors::CredentialsError;
use crate::identity_storage::DEVICE_ID_LENGTH;
use crypto_provider::{hkdf::Hkdf, sha2::Sha256, CryptoProvider};
use np_hkdf::DerivedSectionKeys as _;

const INFO_KEY_SEED: &[u8] = b"UP_DeriveTemporaryCredentials_KeySeed";
const INFO_IDENTITY_HINT: &[u8] = b"UP_DeriveTemporaryCredentials_IdentityHint";
const INFO_IDENTITY_TOKEN: &[u8] = b"UP_DeriveTemporaryCredentials_IdentityToken";
const INFO_SHORT_IDENTITY_TOKEN: &[u8] = b"UP_DeriveShortIdentityToken";
const INFO_INITIATOR_DEVICE_ID: &[u8] = b"UP_DeriveTemporaryCredentials_Initiator_DeviceId";
const INFO_RESPONDER_DEVICE_ID: &[u8] = b"UP_DeriveTemporaryCredentials_Responder_DeviceId";

/// Derived temporary credential materials.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DerivedTempCredentials {
    pub key_seed: [u8; KEY_SEED_BYTE_SIZE],
    pub identity_hint: u8,
    pub identity_token: [u8; IDENTITY_TOKEN_V1_BYTE_SIZE],
    pub identity_token_v0: [u8; IDENTITY_TOKEN_V0_BYTE_SIZE],
    pub v0_hmac: [u8; HMAC_KEY_BYTE_SIZE],
    pub short_hmac: [u8; HMAC_KEY_BYTE_SIZE],
    pub extended_hmac: [u8; HMAC_KEY_BYTE_SIZE],
}

/// Derives temporary credentials from a shared seed.
pub fn derive_temporary_credentials<C: CryptoProvider>(
    seed: &[u8],
) -> Result<DerivedTempCredentials, CredentialsError> {
    // 1. Derive key seed
    let hkdf_key_seed = C::HkdfSha256::new(None, seed);
    let mut key_seed = [0u8; KEY_SEED_BYTE_SIZE];
    hkdf_key_seed
        .expand(INFO_KEY_SEED, &mut key_seed)
        .map_err(|_| CredentialsError::InvalidCredentialMaterial)?;

    // 2. Derive identity hint (1 byte)
    let hkdf_hint = C::HkdfSha256::new(None, seed);
    let mut hint_bytes = [0u8; 1];
    hkdf_hint
        .expand(INFO_IDENTITY_HINT, &mut hint_bytes)
        .map_err(|_| CredentialsError::InvalidCredentialMaterial)?;
    let hint_type = 0x03;
    let hint_entropy_mask = 0xF0;
    let identity_hint = hint_type + (hint_entropy_mask & hint_bytes[0]);

    // 3. Derive identity token (V1)
    let hkdf_token = C::HkdfSha256::new(None, seed);
    let mut identity_token = [0u8; IDENTITY_TOKEN_V1_BYTE_SIZE];
    hkdf_token
        .expand(INFO_IDENTITY_TOKEN, &mut identity_token)
        .map_err(|_| CredentialsError::InvalidCredentialMaterial)?;

    // 3.5 Derive V0 identity token (short identity token) from V1 token
    let hkdf_short_token = C::HkdfSha256::new(None, &identity_token);
    let mut identity_token_v0 = [0u8; IDENTITY_TOKEN_V0_BYTE_SIZE];
    hkdf_short_token
        .expand(INFO_SHORT_IDENTITY_TOKEN, &mut identity_token_v0)
        .map_err(|_| CredentialsError::InvalidCredentialMaterial)?;

    // 4. Derive HMACs using NpKeySeedHkdf to match codec expectations
    let hkdf = np_hkdf::NpKeySeedHkdf::<C>::new(&key_seed);

    let v0_hmac = encryption::create_identity_token_hmac_key::<C>(&hkdf, &identity_token_v0)
        .try_into()
        .map_err(|_| CredentialsError::InvalidCredentialMaterial)?;

    let short_hmac =
        encryption::create_identity_token_short_salt_adv_hmac_key::<C>(&hkdf, &identity_token)
            .try_into()
            .map_err(|_| CredentialsError::InvalidCredentialMaterial)?;

    let extended_hmac =
        encryption::create_identity_token_extended_salt_adv_hmac_key::<C>(&hkdf, &identity_token)
            .try_into()
            .map_err(|_| CredentialsError::InvalidCredentialMaterial)?;

    Ok(DerivedTempCredentials {
        key_seed,
        identity_hint,
        identity_token,
        identity_token_v0,
        v0_hmac,
        short_hmac,
        extended_hmac,
    })
}

/// Derives a 16-byte device ID from the key seed based on the credential role.
///
/// Note: Initiator and Responder share the same key seed derived from the shared secret.
/// Distinct HKDF info strings (`INFO_INITIATOR_DEVICE_ID` vs `INFO_RESPONDER_DEVICE_ID`)
/// MUST be used for the two roles to generate distinct device IDs and prevent device ID conflicts.
pub fn derive_temporary_device_id<C: CryptoProvider>(
    key_seed: &[u8; KEY_SEED_BYTE_SIZE],
    is_initiator: bool,
) -> Result<Vec<u8>, CredentialsError> {
    let info = if is_initiator { INFO_INITIATOR_DEVICE_ID } else { INFO_RESPONDER_DEVICE_ID };
    let hkdf = C::HkdfSha256::new(None, key_seed);
    let mut device_id = [0u8; DEVICE_ID_LENGTH];
    hkdf.expand(info, &mut device_id).map_err(|_| CredentialsError::InvalidCredentialMaterial)?;
    Ok(device_id.to_vec())
}
