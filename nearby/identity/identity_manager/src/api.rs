// Copyright 2023 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
use crate::credentials::lazy_book::LazyDiscoveryCredentialBook;
use crate::credentials::EncryptedMetadata;
use crate::errors::AuthenticationError;
use crate::errors::CredentialsError;
use crate::errors::IdentityManagerError;
pub use crate::types::BackgroundVisibilityChangedReceiver;
pub use crate::types::DiscoveryCredentialsChangesReceiver;
pub use crate::types::SettingsChangesReceiver;
pub use crate::types::TempDeviceId;
use crate::types::{BroadcastSessionId, Settings, StableDeviceId};
use crate::types::{CredentialScope, IdentityHandle, IdentityProviderConfig, SavedDeviceRecord};
use async_trait::async_trait;
use credential_proto::proto::DeviceIdentityMetaData;
use ldt_np_adv::V0Salt;
#[cfg(feature = "test-utils")]
use mockall::automock;
use unified_protocol_common::{DeviceType, VisibilityScope};
use up_adv::credential::{
    book::PrecalculatedOwnedCredentialBookWithId, fixed::FixedBroadcastCredential,
    standard::BroadcastCredential,
};

/// Identity management trait for registering external identity providers and syncing multidevice settings.
#[cfg_attr(feature = "test-utils", automock)]
#[async_trait]
pub trait IdentityManager: Send + Sync {
    /// Register an identity provider with an identity provider configuration.
    /// The identity provider will be automatically unregistered when the underlying implementation
    /// drops the IdentityProviderEvent sender channel received on registration.
    fn register_identity_provider(
        &self,
        provider: Box<dyn identity_provider::api::IdentityProvider>,
        config: IdentityProviderConfig,
    );

    /// Unregisters an identity provider explicitly, wiping its credentials and settings.
    async fn unregister_identity_provider(
        &self,
        provider_name: unified_protocol_common::ProviderName,
    );

    /// Sets the local settings.
    async fn set_settings(&self, settings: Settings) -> Result<(), IdentityManagerError>;

    /// Gets the local settings.
    fn get_settings(&self) -> Result<Settings, IdentityManagerError>;

    /// Subscribes to settings change updates.
    /// Returns an asynchronous changes receiver. When this receiver is dropped, the subscription is safely closed.
    fn subscribe_to_settings_changes(&self) -> SettingsChangesReceiver;

    /// Subscribes to background visibility status changes.
    fn subscribe_to_background_visibility_changes(&self) -> BackgroundVisibilityChangedReceiver;

    /// Forgets a saved peer device by its unique record ID.
    async fn forget_saved_device(&self, record_id: u64) -> Result<(), IdentityManagerError>;

    /// The name of the local device.
    ///
    /// This name is used to identify the device to other devices during connection.
    fn local_device_name(&self) -> String;

    /// The type of the local device.
    ///
    /// This helps the remote device to display the correct icon for this device.
    fn local_device_type(&self) -> DeviceType;

    /// The stable device ID of the local device.
    ///
    /// This enables the Codec to dedupe public and non-public devices.
    fn local_device_id(&self) -> StableDeviceId;

    /// Rotates the broadcast session ID used in public advertisements.
    fn rotate_broadcast_session_id(&self);

    /// The broadcast session ID of the local device.
    ///
    /// This is used to prevent connecting to the same device multiple times.
    fn local_broadcast_session_id(&self) -> BroadcastSessionId;

    /// Encrypted local identity, which can be decoded if the peer owns our discovery credential.
    ///
    /// This is used to prove our identity to the remote device.
    fn encrypted_local_identity(&self) -> Option<Vec<u8>>;

    /// Fetch a Fixed Broadcast Credential prepared for `up_adv` Fixed serialization.
    fn get_fixed_broadcast_credential_with_salt(
        &self,
        scope: &CredentialScope,
    ) -> Result<(FixedBroadcastCredential, V0Salt), CredentialsError>;

    /// Fetch broadcast credentials matching the scope prepared for `up_adv` serialization.
    fn get_broadcast_credentials(
        &self,
        scope: &CredentialScope,
    ) -> Result<Vec<BroadcastCredential>, CredentialsError>;

    /// Fetch key seeds for remote FIH derivation.
    fn get_remote_fih_key_seeds(
        &self,
    ) -> Result<Vec<[u8; crate::credentials::KEY_SEED_LEN]>, CredentialsError>;

    /// Fetch the private group discovery credential book (includes self + family scope credentials).
    fn get_private_group_discovery_credential_book(
        &self,
    ) -> Result<
        std::sync::Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>>,
        CredentialsError,
    >;

    /// Fetch a frequently used contact discovery credential book (LRU cache).
    fn get_frequent_contact_discovery_credential_book(
        &self,
    ) -> Result<
        std::sync::Arc<PrecalculatedOwnedCredentialBookWithId<EncryptedMetadata>>,
        CredentialsError,
    >;

    /// Fetch an on-demand contact discovery credential book prepared for `up_adv` deserialization.
    fn get_on_demand_contact_discovery_credential_book(
        &self,
    ) -> Result<LazyDiscoveryCredentialBook, CredentialsError>;

    /// Notify that a contact credential with the given ID successfully decrypted an advertisement.
    fn notify_contact_credential_used(&self, id: i64);

    /// Derive visibility scope of a decrypted advertisement from the decrypted discovery credential ID.
    fn get_identity_handle_from_id(&self, id: i64) -> Option<IdentityHandle>;

    /// Broadcast credential change listener.
    async fn broadcast_credentials_changed(&self) -> Result<VisibilityScope, IdentityManagerError>;

    /// Peer discovery credential change listener.
    fn subscribe_to_discovery_credentials_changes(&self) -> DiscoveryCredentialsChangesReceiver;

    /// Generate temporary credentials out of a seed.
    fn generate_temp_credentials(
        &self,
        parent_handle: Option<IdentityHandle>,
        seed: &[u8],
    ) -> Result<IdentityHandle, CredentialsError>;

    /// Generate a unique one-time temporary connection signing key pair.
    fn generate_temp_signing_key_pair(&self)
        -> Result<(IdentityHandle, Vec<u8>), CredentialsError>;

    /// Attach peer public key and optional metadata for verification.
    fn attach_public_key_with_metadata(
        &self,
        handle: &IdentityHandle,
        public_key: &[u8],
        metadata: Option<DeviceIdentityMetaData>,
    ) -> Result<(), crate::errors::AuthenticationError>;

    /// Returns the local public keys of active Saved Devices
    /// matching the given visibility scope.
    fn get_local_saved_device_public_keys(
        &self,
        visibility_scope: &VisibilityScope,
    ) -> Result<Vec<Vec<u8>>, IdentityManagerError>;

    /// Returns the active SavedDeviceRecords matching the given visibility scope.
    fn get_saved_device_records(
        &self,
        visibility_scope: &VisibilityScope,
    ) -> Result<Vec<SavedDeviceRecord>, IdentityManagerError>;
}

/// Trait providing authentication services, such as signing data with identity-linked keys.
#[cfg_attr(feature = "test-utils", automock)]
#[async_trait]
pub trait Authentication: Send + Sync {
    /// Provides sign functions for D2DI authentication use cases.
    ///
    /// # Arguments
    ///
    /// * `handle`: The [`IdentityHandle`] used to find the `BroadcastCredential` with the private key material
    ///   needed for signing.
    /// * `data`: The data to be signed.
    ///
    /// # Returns
    ///
    /// The signature of the `data` bytes.
    fn sign(&self, handle: &IdentityHandle, data: &[u8]) -> Result<Vec<u8>, AuthenticationError>;

    /// Generates identity data for the TLS handshake initiation, where the passed identity handle represents the discovered peer identity.
    fn get_identity_proof(
        &self,
        peer_identity_handle: &IdentityHandle,
    ) -> Result<crate::types::IdentityProof, AuthenticationError>;

    /// Resolves the chosen peer identity from the local active identities.
    fn resolve_chosen_peer_identity(
        &self,
        salt: [u8; 4],
        chosen_peer_hash: u64,
    ) -> Result<Option<crate::types::MatchedLocalIdentity>, AuthenticationError>;

    /// Reconstructs the filter and performs key hashing to match identities (Stub version).
    fn match_identities_against_filter(
        &self,
        salt: [u8; 4],
        matched_local_identity: Option<IdentityHandle>,
        filter_bytes: &[u8],
    ) -> Result<crate::types::MatchedRemoteIdentity, AuthenticationError>;

    /// Gets the SPKI DER-encoded public key of the peer associated with the given handle.
    fn get_peer_public_key(
        &self,
        handle: &IdentityHandle,
    ) -> Result<Option<Vec<u8>>, AuthenticationError>;
}
