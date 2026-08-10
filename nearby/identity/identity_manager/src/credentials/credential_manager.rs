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

use super::providers::TlsAuthProvider;
use crate::credentials::{EncryptedMetadata, KEY_SEED_LEN};
use crate::errors::CredentialsError;
use crate::types::{CredentialDomain, CredentialScope, IdentityHandle};
use credential_proto::proto::DiscoveryCredential;
use crypto_provider::CryptoProvider;
use ldt_np_adv::V0Salt;
use std::marker::PhantomData;
use std::sync::{Arc, RwLock};
use tokio::sync::{broadcast, watch};
use unified_protocol_common::{ProviderName, VisibilityScope};
use up_adv::credential::{
    book::{CredentialBookBuilder, PrecalculatedOwnedCredentialBookWithId},
    fixed, standard, MatchableCredential,
};
use up_adv::v0::identity_hint::IdentityHint;

/// Manager orchestrating multiple credential and authentication providers.
pub trait CredentialManager: Send + Sync {
    /// Retrieves a Fixed broadcast credential prepared for Fixed serialization.
    ///
    /// Returns a tuple containing the `BroadcastCredential` and its associated `V0Salt`.
    fn get_fixed_broadcast_credential_with_salt(
        &self,
        scope: &CredentialScope,
    ) -> Result<(fixed::FixedBroadcastCredential, V0Salt), CredentialsError>;

    /// Retrieves all active broadcast credentials prepared for serialization.
    /// Only returns non-temporary credentials.
    fn get_broadcast_credentials(
        &self,
        scope: &CredentialScope,
    ) -> Result<Vec<standard::BroadcastCredential>, CredentialsError>;

    /// Retrieves the key seeds used for remote FIH derivation.
    fn get_remote_fih_key_seeds(&self) -> Result<Vec<[u8; KEY_SEED_LEN]>, CredentialsError>;

    /// Retrieves the primary discovery credential book.
    fn get_primary_discovery_credential_book(
        &self,
    ) -> Result<Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>>, CredentialsError>;

    /// Retrieves a frequently used contact discovery credential book (LRU cache).
    fn get_frequent_contact_discovery_credential_book(
        &self,
    ) -> Result<Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>>, CredentialsError>;

    /// Retrieves an on-demand contact discovery credential book.
    fn get_on_demand_contact_discovery_credential_book(
        &self,
    ) -> Result<crate::credentials::lazy_book::LazyDiscoveryCredentialBook, CredentialsError>;

    /// Looks up the identity handle associated with the decrypted discovery credential ID.
    fn get_identity_handle_from_id(&self, id: i64) -> Option<IdentityHandle>;

    /// Retrieves the public key associated with the given peer identity handle.
    fn get_remote_public_key(&self, handle: &IdentityHandle) -> Result<Vec<u8>, CredentialsError>;

    /// Retrieves all active local identities.
    ///
    /// Returns a list of tuples containing the `IdentityHandle` and the serialized public key.
    fn get_active_local_identities(
        &self,
    ) -> Result<Vec<(IdentityHandle, Vec<u8>)>, CredentialsError>;

    /// Retrieves all active remote identities associated with the given provider.
    ///
    /// Returns a list of tuples containing the `IdentityHandle`, the serialized public key, and the start time of the associated credential.
    fn get_active_remote_identities(
        &self,
        provider_name: &ProviderName,
    ) -> Result<Vec<(IdentityHandle, Vec<u8>, i64)>, CredentialsError>;

    /// Retrieves the active local public key associated with the given provider name and visibility scope.
    fn get_active_local_public_key(
        &self,
        provider_name: &ProviderName,
        visibility_scope: VisibilityScope,
    ) -> Result<Vec<u8>, CredentialsError>;

    /// Subscribe to changes in the broadcast credentials.
    fn subscribe_broadcast_credential_changes(&self) -> broadcast::Receiver<VisibilityScope>;

    /// Subscribe to changes in the remote discovery credentials.
    fn subscribe_remote_discovery_credential_changes(&self) -> watch::Receiver<()>;
}
