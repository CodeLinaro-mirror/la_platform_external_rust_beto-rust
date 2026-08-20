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

//! FFI types for Identity.

use crate::types::VisibilityScopeFfi;
use credential_proto::proto::DiscoveryCredential;
use nearby_core::api::VisibilityScope;

/// Identity provider events that are sent to the manager.
#[derive(uniffi::Enum, Debug)]
pub enum IdentityProviderEventFfi {
    /// Remote credentials synced.
    RemoteCredentialsSynced {
        /// Synced remote discovery credentials.
        remote_credentials: Vec<DiscoveryCredentialFfi>,
    },
    /// Rotate credentials request received for the given visibility scope.
    RotateCredentials {
        /// The visibility scope to rotate credentials for.
        visibility_scope: VisibilityScopeFfi,
    },
}

/// The discovery credential is derived from broadcast credential, and distributed to
/// remote devices based on the trust token for identity decryption and
/// authentication.
#[derive(uniffi::Record, Debug, Clone)]
pub struct DiscoveryCredentialFfi {
    /// The randomly generated positive unique id of the discovery credential.
    pub id: i64,

    /// 32 bytes of secure random bytes used to derive any symmetric keys needed.
    pub key_seed: Vec<u8>,

    /// The time in millis from epoch when this credential becomes effective.
    pub start_time_millis: i64,

    /// The time in millis from epoch when this credential expires.
    pub end_time_millis: i64,

    /// The encrypted Metadata in bytes. Encrypted by the v0 identity token.
    pub encrypted_metadata_bytes_v0: Vec<u8>,

    /// The encrypted Metadata in bytes. Encrypted by the v1 identity token.
    pub encrypted_metadata_bytes_v1: Vec<u8>,

    /// The HMAC of the plaintext identity token included (in encrypted form) in a
    /// V0 advertisement.
    pub identity_token_hmac_key_v0: Vec<u8>,

    /// The HMAC of the plaintext identity token included (in encrypted form) in an
    /// unsigned, short salt, V1 advertisement.
    pub identity_token_short_salt_adv_hmac_key_v1: Vec<u8>,

    /// The HMAC of the plaintext identity token included (in encrypted form) in an
    /// unsigned, extended salt, V1 advertisement.
    pub identity_token_extended_salt_adv_hmac_key_v1: Vec<u8>,

    /// The public key is used to create a secure connection with the device.
    pub connection_signature_verification_key: Vec<u8>,

    /// The visibility scope assigned to the credential.
    pub visibility_scope: VisibilityScopeFfi,
    /// The identity provider associated with this credential.
    pub provider_name: String,
    /// Credential version used to infer the expected credential material.
    pub credential_version: i64,
}

/// Config for registering identity providers.
#[derive(uniffi::Record, Debug, Clone)]
pub struct IdentityProviderConfigFfi {
    /// Provider name
    pub provider_name: String,
    /// Visibility scopes
    pub visibility_scopes: Vec<VisibilityScopeFfi>,
}

/// A set of discovery credentials for a specific visibility scope.
#[derive(uniffi::Record, Debug, Clone)]
pub struct LocalDiscoveryCredentialSetFfi {
    /// The visibility scope.
    pub scope: VisibilityScopeFfi,
    /// The credentials.
    pub credentials: Vec<DiscoveryCredentialFfi>,
}

/// Identity provider trait.
/// This trait is implemented by the foreign language (e.g. Kotlin/iOS) and passed to Rust.
#[uniffi::export(callback_interface)]
pub trait IdentityProviderFfi: Send + Sync {
    /// Provider registration succeeded.
    /// The manager passes back a provider id and an identity provider event sender channel.
    fn on_provider_registered(&self, event_sender: std::sync::Arc<IdentityProviderEventSenderFfi>);

    /// Signs the given data using the broadcast credential with the given id.
    fn sign(&self, credential_id: i64, data: Vec<u8>) -> Result<Vec<u8>, DeviceToDeviceErrorFfi>;

    /// Request the identity provider update its local discovery credentials.
    /// The handle must be used to signal completion back to Rust.
    fn update_local_discovery_credentials(
        &self,
        local_discovery_credentials: Vec<LocalDiscoveryCredentialSetFfi>,
        handle: std::sync::Arc<IdentityUpdateHandleFfi>,
    );
}

type IdentityUpdateSender = tokio::sync::oneshot::Sender<
    Result<
        Vec<credential_proto::proto::DiscoveryCredential>,
        identity_provider::api::IdentityProviderError,
    >,
>;

/// Handle for signaling completion of a credential update.
#[derive(uniffi::Object)]
pub struct IdentityUpdateHandleFfi {
    pub(crate) tx: std::sync::Mutex<Option<IdentityUpdateSender>>,
}

#[uniffi::export]
impl IdentityUpdateHandleFfi {
    /// Signal that the update is complete.
    pub fn on_complete(&self, primed_credentials: Vec<DiscoveryCredentialFfi>) {
        if let Ok(mut guard) = self.tx.lock() {
            if let Some(tx) = guard.take() {
                let converted_credentials: Result<Vec<_>, _> =
                    primed_credentials.into_iter().map(|c| c.try_into()).collect();
                match converted_credentials {
                    Ok(creds) => {
                        let _ = tx.send(Ok(creds));
                    }
                    Err(err) => {
                        log::error!("Failed to convert primed credentials: {err:?}");
                        let _ = tx.send(Err(
                            identity_provider::api::IdentityProviderError::UpdateFailure,
                        ));
                    }
                }
            }
        }
    }

    /// Signal that the update failed.
    pub fn on_error(&self, _error: DeviceToDeviceErrorFfi) {
        if let Ok(mut guard) = self.tx.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.send(Err(identity_provider::api::IdentityProviderError::UpdateFailure));
            }
        }
    }
}

/// Key-value entry for DatabaseStorageFfi
#[derive(uniffi::Record, Debug, Clone)]
pub struct DatabaseEntryFfi {
    /// The key of the entry
    pub key: String,
    /// The value of the entry
    pub value: Vec<u8>,
}

/// FFI trait to define Database storage operations mapping to `DatabaseStorage` in `common/storage`.
#[uniffi::export(callback_interface)]
pub trait DatabaseStorageFfi: Send + Sync {
    /// Retrieves the value associated with key, if present and accessible.
    fn get(&self, key: String) -> Result<Option<Vec<u8>>, DeviceToDeviceErrorFfi>;

    /// Retrieves all key-value pairs where the key starts with the given prefix.
    fn get_by_prefix(
        &self,
        key_prefix: String,
    ) -> Result<Vec<DatabaseEntryFfi>, DeviceToDeviceErrorFfi>;

    /// Sets `key` to `value`.
    fn insert(&self, key: String, value: Vec<u8>) -> Result<(), DeviceToDeviceErrorFfi>;

    /// Removes the value associated with the key and returns it.
    fn remove(&self, key: String) -> Result<Option<Vec<u8>>, DeviceToDeviceErrorFfi>;
}

/// Sender for identity provider events.
#[derive(uniffi::Object)]
pub struct IdentityProviderEventSenderFfi {
    pub(crate) sender: tokio::sync::mpsc::Sender<identity_provider::api::IdentityProviderEvent>,
}

#[uniffi::export]
impl IdentityProviderEventSenderFfi {
    /// Sends an event to the identity manager.
    pub async fn send(
        &self,
        event: IdentityProviderEventFfi,
    ) -> Result<(), DeviceToDeviceErrorFfi> {
        let core_event = event.try_into()?;
        self.sender.send(core_event).await.map_err(|_| {
            DeviceToDeviceErrorFfi::IdentityFailure("Event receiver dropped".to_string())
        })
    }
}

use crate::types::DeviceToDeviceErrorFfi;

// Conversions

impl TryFrom<IdentityProviderEventFfi> for identity_provider::api::IdentityProviderEvent {
    type Error = DeviceToDeviceErrorFfi;

    fn try_from(value: IdentityProviderEventFfi) -> Result<Self, Self::Error> {
        match value {
            IdentityProviderEventFfi::RemoteCredentialsSynced { remote_credentials } => {
                let creds = remote_credentials
                    .into_iter()
                    .map(|c| c.try_into())
                    .collect::<Result<_, _>>()?;
                Ok(identity_provider::api::IdentityProviderEvent::RemoteCredentialsSynced {
                    remote_credentials: creds,
                })
            }
            IdentityProviderEventFfi::RotateCredentials { visibility_scope } => {
                let scope = visibility_scope.into();
                Ok(identity_provider::api::IdentityProviderEvent::RotateCredentials(scope))
            }
        }
    }
}

impl TryFrom<DiscoveryCredentialFfi> for DiscoveryCredential {
    type Error = DeviceToDeviceErrorFfi;

    fn try_from(value: DiscoveryCredentialFfi) -> Result<Self, Self::Error> {
        let mut cred = DiscoveryCredential::new();
        cred.set_id(value.id);
        cred.set_key_seed(value.key_seed);
        cred.set_start_time_millis(value.start_time_millis);
        cred.set_end_time_millis(value.end_time_millis);
        cred.set_encrypted_metadata_bytes_v0(value.encrypted_metadata_bytes_v0);
        cred.set_encrypted_metadata_bytes_v1(value.encrypted_metadata_bytes_v1);
        cred.set_identity_token_hmac_key_v0(value.identity_token_hmac_key_v0);
        cred.set_identity_token_short_salt_adv_hmac_key_v1(
            value.identity_token_short_salt_adv_hmac_key_v1,
        );
        cred.set_identity_token_extended_salt_adv_hmac_key_v1(
            value.identity_token_extended_salt_adv_hmac_key_v1,
        );
        cred.set_connection_signature_verification_key(value.connection_signature_verification_key);

        let scope: VisibilityScope = value.visibility_scope.into();
        cred.set_visibility_scope(credential_proto::visibility_scope_to_proto(scope));

        cred.set_provider_name(value.provider_name);
        cred.set_credential_version(value.credential_version);

        Ok(cred)
    }
}

impl TryFrom<DiscoveryCredential> for DiscoveryCredentialFfi {
    type Error = DeviceToDeviceErrorFfi;

    fn try_from(value: DiscoveryCredential) -> Result<Self, Self::Error> {
        let scope = credential_proto::proto_to_visibility_scope(value.visibility_scope()).map_err(
            |_| {
                DeviceToDeviceErrorFfi::IdentityFailure(
                    "Missing or invalid visibility scope".to_string(),
                )
            },
        )?;

        Ok(DiscoveryCredentialFfi {
            id: value.id(),
            key_seed: value.key_seed().to_vec(),
            start_time_millis: value.start_time_millis(),
            end_time_millis: value.end_time_millis(),
            encrypted_metadata_bytes_v0: value.encrypted_metadata_bytes_v0().to_vec(),
            encrypted_metadata_bytes_v1: value.encrypted_metadata_bytes_v1().to_vec(),
            identity_token_hmac_key_v0: value.identity_token_hmac_key_v0().to_vec(),
            identity_token_short_salt_adv_hmac_key_v1: value
                .identity_token_short_salt_adv_hmac_key_v1()
                .to_vec(),
            identity_token_extended_salt_adv_hmac_key_v1: value
                .identity_token_extended_salt_adv_hmac_key_v1()
                .to_vec(),
            connection_signature_verification_key: value
                .connection_signature_verification_key()
                .to_vec(),
            visibility_scope: scope.into(),
            provider_name: value.provider_name().to_string(),
            credential_version: value.credential_version(),
        })
    }
}
