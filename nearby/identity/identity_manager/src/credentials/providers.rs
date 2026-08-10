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

use crate::credentials::lazy_book::LazyDiscoveryCredentialBook;
use crate::credentials::KEY_SEED_LEN;
use crate::errors::{AuthenticationError, CredentialsError};
use crate::types::{CredentialDomainKind, IdentityHandle};
use credential_proto::proto::DiscoveryCredential;
use ldt_np_adv::V0Salt;
use tokio::sync::{broadcast, watch};
use unified_protocol_common::{ProviderName, VisibilityScope};
use up_adv::credential::{fixed, standard};

/// Representation of auth materials.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AuthMaterials {
    /// Key material seed.
    pub key_seed: [u8; KEY_SEED_LEN],
}

/// Interface for deriving identity handles from credential IDs.
pub(crate) trait IdentityHandleProvider: Send + Sync {
    /// Derive the identity handle associated with a credential ID.
    fn get_identity_handle_from_id(&self, id: i64) -> Option<IdentityHandle>;
}

/// Interface for providing discovery credentials.
pub(crate) trait CredentialProvider: IdentityHandleProvider {
    /// Fetch all active broadcast credentials prepared for serialization.
    fn get_broadcast_credentials(
        &self,
        visibility: &VisibilityScope,
    ) -> Result<Vec<standard::BroadcastCredential>, CredentialsError>;

    /// Fetch a specific broadcast credential by its handle.
    fn get_broadcast_credential_by_handle(
        &self,
        handle: &IdentityHandle,
    ) -> Result<standard::BroadcastCredential, CredentialsError>;

    /// Fetch a specific Fixed broadcast credential with its salt by its handle.
    fn get_fixed_broadcast_credential_with_salt_by_handle(
        &self,
        handle: &IdentityHandle,
    ) -> Result<(fixed::FixedBroadcastCredential, V0Salt), CredentialsError>;

    /// Fetch primary discovery credentials that should be prioritized for matching.
    ///
    /// Implementations should return credentials that are intended for default, high-priority,
    /// or background matching. This typically includes credentials with restricted visibility
    /// scopes (e.g., self or family) or active temporary session credentials.
    fn get_primary_discovery_credentials(
        &self,
    ) -> Result<Vec<DiscoveryCredential>, CredentialsError>;

    /// Subscribe to changes in the broadcast credentials.
    fn subscribe_broadcast_credential_changes(&self) -> broadcast::Receiver<VisibilityScope>;

    /// Subscribe to changes in the remote discovery credentials.
    fn subscribe_remote_discovery_credential_changes(&self) -> watch::Receiver<()>;
}

/// Interface specifically for providing identity/contact discovery books and V0 credentials.
///
/// This trait is only implemented by the `IdentityCredentialProviderImpl` which provisions
/// credentials for registered identity providers. This trait hosts behaviors that are only
/// supported for identity based device credentials, e.g. Fixed format (V0) credentials and
/// contacts scope discovery credentials.
pub trait IdentityCredentialProvider: Send + Sync {
    /// Fetch a Fixed Broadcast Credential prepared for Fixed serialization.
    fn get_fixed_broadcast_credential_with_salt(
        &self,
        visibility: VisibilityScope,
    ) -> Result<(fixed::FixedBroadcastCredential, V0Salt), CredentialsError>;

    /// Fetch frequent contact discovery credentials (LRU).
    fn get_frequent_contacts(&self) -> Result<Vec<DiscoveryCredential>, CredentialsError>;

    /// Fetch on-demand contact discovery credentials.
    fn get_lazy_on_demand_contacts(&self) -> Result<LazyDiscoveryCredentialBook, CredentialsError>;
    /// Subscribe to changes in frequent contacts.
    fn subscribe_frequent_contacts_changes(&self) -> watch::Receiver<()>;

    /// Fetch key seeds for remote FIH derivation.
    fn get_remote_fih_key_seeds(&self) -> Result<Vec<[u8; KEY_SEED_LEN]>, CredentialsError>;
}

/// Interface for TLS 1.3 RPK authentication operations.
///
/// See the spec for details:
/// <https://g3doc.corp.google.com/third_party/beto_core/nearby/unified_protocol/spec/protocol.md#authentication-type-1-public-keys->
pub trait TlsAuthProvider: Send + Sync {
    /// Fetches the public key associated with this handle.
    fn get_identity_public_key(
        &self,
        handle: &IdentityHandle,
    ) -> Result<Vec<u8>, AuthenticationError>;

    /// Fetch all active local identities.
    fn get_active_local_identities(
        &self,
    ) -> Result<Vec<(IdentityHandle, Vec<u8>)>, CredentialsError>;

    /// Fetch all active remote identities for a specific provider.
    fn get_active_remote_identities(
        &self,
        _provider_name: &ProviderName,
    ) -> Result<Vec<(IdentityHandle, Vec<u8>, i64)>, CredentialsError>;

    /// Fetch the active local public key matching the provider name and visibility scope.
    fn get_active_local_public_key(
        &self,
        _provider_name: &ProviderName,
        _visibility_scope: VisibilityScope,
    ) -> Result<Vec<u8>, CredentialsError>;
}
