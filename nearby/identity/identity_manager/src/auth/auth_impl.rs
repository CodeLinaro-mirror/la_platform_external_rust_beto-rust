// Copyright 2025 Google LLC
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
use crate::{
    api::Authentication,
    errors::AuthenticationError,
    manager_impl::IdentityManagerImpl,
    types::{IdentityHandle, IdentityProof, MatchResult},
};
use async_trait::async_trait;
use crypto_provider::{hkdf::Hkdf, CryptoProvider, CryptoRng};

#[async_trait]
impl<C: CryptoProvider + Send + Sync + 'static> Authentication for IdentityManagerImpl<C> {
    fn sign(&self, handle: &IdentityHandle, data: &[u8]) -> Result<Vec<u8>, AuthenticationError> {
        let providers_lock = self
            .providers
            .read()
            .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;

        let provider = providers_lock
            .get(&handle.provider_name)
            .ok_or(AuthenticationError::ProviderNotFound)?;

        // TODO: migrate IdentityProvider::sign to take i64 credential_id
        provider
            .sign(handle.credential_id as i32, data)
            .map_err(|_| AuthenticationError::SignatureFailure)
    }

    fn get_identity_proof(
        &self,
        peer_identity_handle: &IdentityHandle,
    ) -> Result<IdentityProof, AuthenticationError> {
        let mut rng = C::CryptoRng::new();
        let mut salt = [0u8; 4];
        rng.fill(&mut salt);

        let peer_public_key =
            self.credential_manager.get_remote_public_key(peer_identity_handle)?;

        let hkdf = C::HkdfSha256::new(Some(&salt), &peer_public_key);
        let mut chosen_peer_identity_bytes = [0u8; 8];
        hkdf.expand(super::PUBLIC_KEY_HASH_INFO, &mut chosen_peer_identity_bytes)
            .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;
        let chosen_peer_identity = u64::from_le_bytes(chosen_peer_identity_bytes);

        // Stub: use credential_id as the filter elements
        // TODO: b/498325662 - implement after binary fuse filter is available.
        let filter_hashes = vec![peer_identity_handle.credential_id as u64];
        let filter_bytes = serde_json::to_vec(&filter_hashes)
            .map_err(|_| AuthenticationError::AuthenticationSystemInternalError)?;

        let raw_public_key = self
            .credential_manager
            .get_active_local_public_key(
                &peer_identity_handle.provider_name,
                peer_identity_handle.visibility_scope,
            )
            .map_err(|_| AuthenticationError::ProviderNotFound)?;

        Ok(IdentityProof { raw_public_key, salt, chosen_peer_identity, filter: filter_bytes })
    }

    fn match_identities_against_filter(
        &self,
        _salt: [u8; 4],
        _chosen_peer_identity: u64,
        _filter_bytes: &[u8],
    ) -> Result<MatchResult, AuthenticationError> {
        unimplemented!("TODO: b/498325662 - implement after binary fuse filter is available.")
    }
}
