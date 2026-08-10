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

use crate::{errors::IdentityManagerError, identity_storage::DEVICE_ID_LENGTH};
pub use unified_protocol_common::{DeviceType, ProviderName, VisibilityScope};

/// Config for registering identity providers.
#[derive(Debug, Clone)]
pub struct IdentityProviderConfig {
    /// Provider name
    pub provider_name: ProviderName,
    /// Visibility scopes
    pub visibility_scopes: Vec<VisibilityScope>,
}

/// Local settings configurations.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Local device name.
    pub device_name: String,
    /// Local device profile image URI.
    pub device_profile_uri: Option<url::Url>,
    /// Maximum visibility level at which the device is allowed to advertise automatically in the background (e.g., Contacts).
    /// Temporary escalations above this level (like sharing with Everyone) must be triggered by explicit foreground user intent
    /// and will subsequently time out, returning the device to this background policy limit.
    pub max_background_visibility: VisibilityScope,
    /// Whether credential generation for saved devices is active.
    pub is_saved_devices_enabled: bool,
    /// Whether background visibility is enabled.
    pub is_background_visibility_enabled: bool,
}

#[allow(clippy::expect_used)]
impl Default for Settings {
    fn default() -> Self {
        Self {
            device_name: String::new(),
            device_profile_uri: None,
            max_background_visibility: VisibilityScope::SelfScope,
            is_saved_devices_enabled: false,
            is_background_visibility_enabled: true,
        }
    }
}

/// Peer metadata for saved devices.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedDeviceMetadata {
    /// Unique identifier of the saved device record in the storage database.
    pub record_id: u64,
    /// Peer device name.
    pub device_name: String,
    /// Peer device profile image URI.
    pub device_profile_uri: Option<url::Url>,
    /// Peer device physical type/form factor.
    pub device_type: unified_protocol_common::DeviceType,
}

#[allow(clippy::expect_used)]
impl Default for SavedDeviceMetadata {
    fn default() -> Self {
        Self {
            record_id: 0,
            device_name: String::new(),
            device_profile_uri: None,
            device_type: DeviceType::Unknown,
        }
    }
}

/// Represents a settings change event.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsChangedEvent {
    /// The saved devices list changed.
    SavedDevicesChanged(Vec<SavedDeviceMetadata>),
}

/// Receiver stream handle returned upon subscribing to settings changes.
/// When this receiver handle is dropped by the caller, the internal JNI channels close cleanly.
pub struct SettingsChangesReceiver {
    /// The internal stream receiver channel.
    receiver: tokio::sync::mpsc::Receiver<SettingsChangedEvent>,
}

impl SettingsChangesReceiver {
    /// Creates a new receiver wrapper.
    pub(crate) fn new(receiver: tokio::sync::mpsc::Receiver<SettingsChangedEvent>) -> Self {
        Self { receiver }
    }

    /// Creates a new receiver wrapper for testing purposes.
    #[cfg(any(test, feature = "test-utils"))]
    pub fn new_for_test(receiver: tokio::sync::mpsc::Receiver<SettingsChangedEvent>) -> Self {
        Self { receiver }
    }

    /// Asynchronously waits for the next settings change event.
    /// Returns None if the background channel is closed.
    pub async fn recv(&mut self) -> Option<SettingsChangedEvent> {
        self.receiver.recv().await
    }
}

/// The stable device ID is a property used to identify a device across different broadcast sessions.
/// It is distributed *only* to SELF scope peer devices (i.e. same-account devices), and is packaged
/// in the encrypted metadata of a SELF scope credential.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct StableDeviceId(pub [u8; DEVICE_ID_LENGTH]);

impl StableDeviceId {
    /// Creates the ID from a 16-byte array.
    pub fn new(id: [u8; DEVICE_ID_LENGTH]) -> Self {
        Self(id)
    }
}

impl TryFrom<&[u8]> for StableDeviceId {
    type Error = IdentityManagerError;

    fn try_from(value: &[u8]) -> Result<Self, Self::Error> {
        let len = value.len();
        let bytes: [u8; DEVICE_ID_LENGTH] =
            value.try_into().map_err(|_| IdentityManagerError::InvalidDeviceIdLength(len))?;
        Ok(StableDeviceId::new(bytes))
    }
}

/// Device identifier for temporary credentials derived from key seed and role.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct TempDeviceId(pub [u8; DEVICE_ID_LENGTH]);

impl TempDeviceId {
    /// Creates the ID from a 16-byte array.
    pub fn new(id: [u8; DEVICE_ID_LENGTH]) -> Self {
        Self(id)
    }
}

impl TryFrom<&[u8]> for TempDeviceId {
    type Error = IdentityManagerError;

    fn try_from(value: &[u8]) -> Result<Self, Self::Error> {
        let len = value.len();
        let bytes: [u8; DEVICE_ID_LENGTH] =
            value.try_into().map_err(|_| IdentityManagerError::InvalidDeviceIdLength(len))?;
        Ok(TempDeviceId::new(bytes))
    }
}

/// Size of broadcast session ID for public beto core advertisements.
pub const BROADCAST_SESSION_ID_SIZE: usize = 5;
/// Length of broadcast session ID for short unencrypted fixed format advertisements (4 bytes).
// TODO: BroadcastSessionId type does not support 4-byte format yet.
pub const SHORT_BROADCAST_SESSION_ID_LEN: usize = 4;

/// Default device name used for temporary credentials when no metadata is provided.
pub const TEMP_CREDENTIAL_DEFAULT_DEVICE_NAME: &str = "Temporary Device";
/// Size of the broadcast session salt
pub const BROADCAST_SESSION_SALT_SIZE: usize = 2;
/// Size of the broadcast session hash
pub const BROADCAST_SESSION_HASH_SIZE: usize = 3;

/// Byte array used for device deduplication / broadcast session identification.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct BroadcastSessionId([u8; BROADCAST_SESSION_ID_SIZE]);

impl BroadcastSessionId {
    /// Creates the ID from a byte array.
    pub fn new(bytes: [u8; BROADCAST_SESSION_ID_SIZE]) -> Self {
        Self(bytes)
    }

    /// Salt part of the session ID.
    #[allow(unused)]
    pub fn salt(&self) -> [u8; BROADCAST_SESSION_SALT_SIZE] {
        let mut salt = [0u8; BROADCAST_SESSION_SALT_SIZE];
        salt.copy_from_slice(&self.0[0..BROADCAST_SESSION_SALT_SIZE]);
        salt
    }

    /// Hash part of the session ID.
    #[allow(unused)]
    pub fn hash(&self) -> [u8; BROADCAST_SESSION_HASH_SIZE] {
        let mut hash = [0u8; BROADCAST_SESSION_HASH_SIZE];
        hash.copy_from_slice(&self.0[BROADCAST_SESSION_SALT_SIZE..BROADCAST_SESSION_ID_SIZE]);
        hash
    }

    /// Broadcast session ID bytes.
    pub fn as_bytes(&self) -> &[u8; BROADCAST_SESSION_ID_SIZE] {
        &self.0
    }
}

/// Credential domain representing different credential ecosystems.
#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub enum CredentialDomain {
    /// permanent identity credentials bound to an identity provider
    Identity(ProviderName),
    /// in-memory temporary out-of-band credentials
    Temporary,
    /// secure-element paired device record credentials
    SavedDevice,
}

/// A lightweight representation of `CredentialDomain` that omits nested values.
#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub enum CredentialDomainKind {
    /// represents the `CredentialDomain::Identity` variant
    Identity,
    /// represents the `CredentialDomain::Temporary` variant
    Temporary,
    /// represents the `CredentialDomain::SavedDevice` variant
    SavedDevice,
}

impl From<&CredentialDomain> for CredentialDomainKind {
    fn from(domain: &CredentialDomain) -> Self {
        match domain {
            CredentialDomain::Identity(_) => CredentialDomainKind::Identity,
            CredentialDomain::Temporary => CredentialDomainKind::Temporary,
            CredentialDomain::SavedDevice => CredentialDomainKind::SavedDevice,
        }
    }
}

/// Scope of credentials, supporting stable visibilities and temporary credentials.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CredentialScope {
    /// Section targeted at a specific visibility scope (stable credentials).
    Identity(VisibilityScope),
    /// Section targeted at a specific temporary credential (identity handle).
    Temporary(IdentityHandle),
}

/// A handle representing the device's identity within a certain visibility scope.
///
/// Used to sign and verify signatures during a connection authentication handshake.
#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub struct IdentityHandle {
    /// Credential id
    pub credential_id: i64,
    /// Visibility scope
    pub visibility_scope: VisibilityScope,
    /// Credential domain
    pub domain: CredentialDomain,
    /// Eligibility for Saved Device Record upgrade
    pub is_eligible_for_sdr_upgrade: bool,
}

impl IdentityHandle {
    /// Creates an identity handle.
    pub fn new(
        credential_id: i64,
        provider_name: ProviderName,
        visibility_scope: VisibilityScope,
    ) -> Self {
        Self {
            credential_id,
            visibility_scope,
            domain: CredentialDomain::Identity(provider_name),
            is_eligible_for_sdr_upgrade: false,
        }
    }

    /// Creates a custom domain identity handle.
    pub fn new_with_domain(
        credential_id: i64,
        visibility_scope: VisibilityScope,
        domain: CredentialDomain,
        is_eligible_for_sdr_upgrade: bool,
    ) -> Self {
        Self { credential_id, visibility_scope, domain, is_eligible_for_sdr_upgrade }
    }

    /// Retrieves the provider name if this handle belongs to the Identity domain.
    pub fn provider_name(&self) -> Option<&ProviderName> {
        match &self.domain {
            CredentialDomain::Identity(name) => Some(name),
            _ => None,
        }
    }
}

/// Identity proof used during TLS handshake.
#[derive(Clone, Debug, PartialEq)]
pub struct IdentityProof {
    /// 4-byte random salt.
    pub salt: [u8; 4],
    /// 64-bit hash of peer's public key.
    pub chosen_peer_identity: u64,
    /// Serialized Binary Fuse Filter.
    pub filter: Vec<u8>,
}

/// The 12-byte DER header for an Ed25519 SubjectPublicKeyInfo (SPKI) structure.
///
/// Ref: RFC 8410 Section 4 (Algorithm Identifiers and Public Keys).
///
/// ASN.1 structure:
/// ```text
/// SubjectPublicKeyInfo ::= SEQUENCE {
///     algorithm        AlgorithmIdentifier,
///     subjectPublicKey BIT STRING
/// }
/// AlgorithmIdentifier ::= SEQUENCE {
///     algorithm        OBJECT IDENTIFIER -- 1.3.101.112 (Ed25519)
/// }
/// ```
///
/// Breakdown:
/// - `0x30, 0x2a`: SEQUENCE (42 bytes)
/// - `0x30, 0x05`: SEQUENCE (5 bytes)
/// - `0x06, 0x03, 0x2b, 0x65, 0x70`: OID 1.3.101.112 (Ed25519)
/// - `0x03, 0x21`: BIT STRING (33 bytes)
/// - `0x00`: 0 unused bits in the bit string
pub const ED25519_SPKI_DER_HEADER: [u8; 12] =
    [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];

/// Result of matching a wire blob filter against local identities.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchedRemoteIdentity {
    /// The handle used to refer to the matched hardware key.
    pub handle: IdentityHandle,
    /// The raw 32-byte public key.
    pub raw_public_key: [u8; 32],
}

impl MatchedRemoteIdentity {
    /// Returns the public key encoded as SPKI DER.
    pub fn to_spki_der(&self) -> Vec<u8> {
        let mut spki =
            Vec::with_capacity(ED25519_SPKI_DER_HEADER.len() + self.raw_public_key.len());
        spki.extend_from_slice(&ED25519_SPKI_DER_HEADER);
        spki.extend_from_slice(&self.raw_public_key);
        spki
    }
}

/// Represents a matched local identity, containing the handle and the SPKI DER public key.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchedLocalIdentity {
    /// The handle of the matched local identity.
    pub handle: IdentityHandle,
    /// The raw 32-byte public key.
    pub raw_public_key: [u8; 32],
}

impl MatchedLocalIdentity {
    /// Returns the public key encoded as SPKI DER.
    pub fn to_spki_der(&self) -> Vec<u8> {
        let mut spki =
            Vec::with_capacity(ED25519_SPKI_DER_HEADER.len() + self.raw_public_key.len());
        spki.extend_from_slice(&ED25519_SPKI_DER_HEADER);
        spki.extend_from_slice(&self.raw_public_key);
        spki
    }
}

/// Receiver stream handle returned upon subscribing to discovery credentials changes.
pub struct DiscoveryCredentialsChangesReceiver {
    receiver: tokio::sync::watch::Receiver<()>,
}

impl DiscoveryCredentialsChangesReceiver {
    /// Creates a new receiver wrapper.
    pub(crate) fn new(receiver: tokio::sync::watch::Receiver<()>) -> Self {
        Self { receiver }
    }

    /// Creates a new receiver wrapper for testing purposes.
    #[cfg(any(test, feature = "test-utils"))]
    pub fn new_for_test(receiver: tokio::sync::watch::Receiver<()>) -> Self {
        Self { receiver }
    }

    /// Asynchronously waits for the next discovery credentials change event.
    pub async fn changed(&mut self) -> Result<(), IdentityManagerError> {
        self.receiver.changed().await.map_err(|_| IdentityManagerError::ChannelDropped)?;
        let _ = self.receiver.borrow_and_update();
        Ok(())
    }
}
/// A record representing a saved device.
#[derive(Debug, Clone)]
pub struct SavedDeviceRecord {
    /// The unique database record ID.
    pub record_id: i64,
    /// The peer's public key (typically RPK).
    pub peer_public_key: Vec<u8>,
    /// The peer's device identity metadata.
    pub peer_metadata: Option<credential_proto::proto::DeviceIdentityMetaData>,
}

impl PartialEq for SavedDeviceRecord {
    fn eq(&self, other: &Self) -> bool {
        self.record_id == other.record_id
            && self.peer_public_key == other.peer_public_key
            && match (&self.peer_metadata, &other.peer_metadata) {
                (Some(a), Some(b)) => {
                    use protobuf::Serialize as _;
                    a.serialize().ok() == b.serialize().ok()
                }
                (None, None) => true,
                _ => false,
            }
    }
}
/// Receiver stream handle returned upon subscribing to background visibility changes.
pub struct BackgroundVisibilityChangedReceiver {
    receiver: tokio::sync::watch::Receiver<bool>,
}

impl BackgroundVisibilityChangedReceiver {
    /// Creates a new receiver wrapper.
    pub(crate) fn new(receiver: tokio::sync::watch::Receiver<bool>) -> Self {
        Self { receiver }
    }

    /// Creates a new receiver wrapper for testing purposes.
    /// This method is public so it can be called from tests and mocks in other crates
    /// (such as `nearby_core`).
    #[cfg(any(test, feature = "test-utils"))]
    pub fn new_for_test(receiver: tokio::sync::watch::Receiver<bool>) -> Self {
        Self { receiver }
    }

    /// Asynchronously waits for the next background visibility change.
    /// Returns the new visibility status, or an error if the channel is dropped.
    pub async fn changed(&mut self) -> Result<bool, IdentityManagerError> {
        self.receiver.changed().await.map_err(|_| IdentityManagerError::ChannelDropped)?;
        let val = *self.receiver.borrow_and_update();
        Ok(val)
    }
}
