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

use crate::{
    api::Authentication,
    errors::AuthenticationError,
    manager_impl::IdentityManagerImpl,
    types::{
        CredentialDomain, IdentityHandle, IdentityProof, MatchedLocalIdentity,
        MatchedRemoteIdentity, ED25519_SPKI_DER_HEADER,
    },
    IDENTITY_TAG,
};
use async_trait::async_trait;
use crypto_provider::{hkdf::Hkdf, CryptoProvider, CryptoRng};
use ssh_filter::Sshf32FilterWrapper;

const SALT_LEN: usize = 4;
const IDENTITY_HASH_LEN: usize = 8;

#[async_trait]
impl<C: CryptoProvider + Send + Sync + 'static> Authentication for IdentityManagerImpl<C> {
    fn sign(&self, handle: &IdentityHandle, data: &[u8]) -> Result<Vec<u8>, AuthenticationError> {
        match &handle.domain {
            CredentialDomain::Identity(provider_name) => {
                let idps = self
                    .registered_idps
                    .providers
                    .read()
                    .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;
                if let Some(provider) = idps.get(provider_name) {
                    Ok(provider.sign(handle.credential_id, data)?)
                } else {
                    log::warn!(
                        "IdentityManagerImpl::sign: provider not found for {provider_name:?}"
                    );
                    Err(AuthenticationError::ProviderNotFound)
                }
            }
            CredentialDomain::Temporary => {
                Ok(self.temporary_credential_provider.sign(handle, data)?)
            }
            CredentialDomain::SavedDevice => {
                log::warn!("IdentityManagerImpl::sign: SavedDevice domain not supported");
                Err(AuthenticationError::AuthenticationSystemInternalError)
            }
        }
    }

    fn get_identity_proof(
        &self,
        peer_identity_handle: &IdentityHandle,
    ) -> Result<IdentityProof, AuthenticationError> {
        // TODO: anthonyrueda - Add support for SavedDevices/Temporary credentials.
        if !matches!(peer_identity_handle.domain, CredentialDomain::Identity(_)) {
            return Err(AuthenticationError::UnsupportedCredentialDomain);
        }

        let mut rng = C::CryptoRng::new();
        let mut salt = [0u8; SALT_LEN];
        rng.fill(&mut salt);

        let peer_public_key =
            self.credential_manager.get_remote_public_key(peer_identity_handle)?;

        let hkdf = C::HkdfSha256::new(Some(&salt), &peer_public_key);
        let mut chosen_peer_identity_bytes = [0u8; IDENTITY_HASH_LEN];
        hkdf.expand(super::PUBLIC_KEY_HASH_INFO, &mut chosen_peer_identity_bytes)
            .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;
        let chosen_peer_identity = u64::from_le_bytes(chosen_peer_identity_bytes);

        let filter_bytes = {
            let active_identities = self
                .credential_manager
                .get_active_local_identities()
                .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;

            let mut public_keys = Vec::with_capacity(active_identities.len());
            for (_handle, pub_key) in &active_identities {
                public_keys.push(pub_key.clone());
            }

            let filter = Sshf32FilterWrapper::build_from_public_keys(&public_keys, &salt)
                .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;
            filter.to_bytes()
        };

        Ok(IdentityProof { chosen_peer_identity, salt, filter: filter_bytes })
    }

    fn resolve_chosen_peer_identity(
        &self,
        salt: [u8; 4],
        chosen_peer_hash: u64,
    ) -> Result<Option<MatchedLocalIdentity>, AuthenticationError> {
        let active_local_identities = match self.credential_manager.get_active_local_identities() {
            Ok(identities) => identities,
            Err(err) => {
                log::error!(target: IDENTITY_TAG, "Failed to get active local identities needed to resolve chosen peer identity: {err:?}");
                return Err(AuthenticationError::AuthenticationSystemInternalError);
            }
        };

        for (handle, pub_key) in &active_local_identities {
            match public_key_hash::<C>(pub_key, &salt) {
                Ok(hash) => {
                    if hash == chosen_peer_hash {
                        return Ok(Some(MatchedLocalIdentity {
                            handle: handle.clone(),
                            raw_public_key: pub_key.as_slice().try_into().map_err(|_| {
                                AuthenticationError::AuthenticationSystemInternalError
                            })?,
                        }));
                    }
                }
                Err(err) => {
                    log::warn!(target: IDENTITY_TAG, "Failed to hash public key of resolved chosen peer identity: {err:?}");
                }
            }
        }
        Ok(None)
    }

    fn match_identities_against_filter(
        &self,
        salt: [u8; 4],
        matched_local_identity: Option<IdentityHandle>,
        filter: &[u8],
    ) -> Result<MatchedRemoteIdentity, AuthenticationError> {
        let filter = Sshf32FilterWrapper::from_bytes(filter)
            .map_err(|_| AuthenticationError::FilterMatchFailed)?;

        // Load candidate remote identities
        let remote_identities = if let Some(local_handle) = matched_local_identity {
            // Fetch remote active identities for that provider
            let provider_name = local_handle
                .provider_name()
                .ok_or(AuthenticationError::AuthenticationSystemInternalError)?;

            let identities = self
                .credential_manager
                .get_active_remote_identities(provider_name)
                .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;
            log::debug!(
                target: IDENTITY_TAG,
                "Loaded {} remote identities for provider {provider_name:?}",
                identities.len(),
            );
            identities
        } else {
            // If matched_local_identity is None, load all remote identities for all registered providers
            let idps_lock = self
                .registered_idps
                .providers
                .read()
                .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;

            let mut all_remote_identities = Vec::new();
            for provider_name in idps_lock.keys() {
                let mut remote_identities = self
                    .credential_manager
                    .get_active_remote_identities(provider_name)
                    .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;
                all_remote_identities.append(&mut remote_identities);
            }
            all_remote_identities
        };

        // Match remote identities against the filter
        let mut matched_identities = Vec::new();
        for (handle, remote_pub_key, start_time) in &remote_identities {
            if filter.contains_key(remote_pub_key, &salt) {
                matched_identities.push((handle.clone(), remote_pub_key.clone(), *start_time));
            }
        }

        // If no remote identity matched, fail the matching process
        if matched_identities.is_empty() {
            log::debug!(
                target: IDENTITY_TAG,
                "Failed to match any of the {} remote offered identities.",
                remote_identities.len()
            );
            return Err(AuthenticationError::FilterMatchFailed);
        }

        // Sort matched identities: lowest visibility scope first, then newest validity period (start time)
        matched_identities.sort_by(|a, b| match a.0.visibility_scope.cmp(&b.0.visibility_scope) {
            std::cmp::Ordering::Equal => b.2.cmp(&a.2),
            other => other,
        });

        // Select the preferred identity (first after sorting) and return the match result
        let (chosen_handle, chosen_pub_key, _) = matched_identities.remove(0);
        Ok(MatchedRemoteIdentity {
            handle: chosen_handle,
            raw_public_key: chosen_pub_key
                .try_into()
                .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?,
        })
    }

    fn get_peer_public_key(
        &self,
        handle: &IdentityHandle,
    ) -> Result<Option<Vec<u8>>, AuthenticationError> {
        match &handle.domain {
            CredentialDomain::SavedDevice | CredentialDomain::Identity(_) => {
                match self.credential_manager.get_remote_public_key(handle) {
                    Ok(key) => {
                        let spki_key = raw_to_spki_der(&key)?;
                        Ok(Some(spki_key))
                    }
                    Err(crate::errors::CredentialsError::CredentialNotFound) => Ok(None),
                    Err(_) => Err(AuthenticationError::AuthenticationSystemInternalError),
                }
            }
            CredentialDomain::Temporary => Ok(None),
        }
    }
}

fn public_key_hash<C: CryptoProvider>(
    public_key: &[u8],
    salt: &[u8; 4],
) -> Result<u64, AuthenticationError> {
    let hkdf = C::HkdfSha256::new(Some(salt), public_key);
    let mut okm = [0u8; IDENTITY_HASH_LEN];
    hkdf.expand(b"UP_CertificateAuthoritiesHash", &mut okm)
        .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;
    Ok(u64::from_le_bytes(okm))
}

/// Encodes a 32-byte raw Ed25519 public key into SubjectPublicKeyInfo (SPKI) DER format.
fn raw_to_spki_der(raw_key: &[u8]) -> Result<Vec<u8>, AuthenticationError> {
    if raw_key.len() != 32 {
        return Err(AuthenticationError::AuthenticationSystemInternalError);
    }
    let mut spki = Vec::with_capacity(ED25519_SPKI_DER_HEADER.len() + raw_key.len());
    spki.extend_from_slice(&ED25519_SPKI_DER_HEADER);
    spki.extend_from_slice(raw_key);
    Ok(spki)
}
