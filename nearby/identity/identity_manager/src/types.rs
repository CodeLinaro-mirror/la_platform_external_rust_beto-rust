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
use unified_protocol_common::{ProviderName, VisibilityScope};

/// Config for registering identity providers.
#[derive(Debug, Clone)]
pub struct IdentityProviderConfig {
    /// Provider name
    pub provider_name: ProviderName,
    /// Visibility scopes
    pub visibility_scopes: Vec<VisibilityScope>,
}

/// Local device information.
#[derive(Debug, Clone, Default)]
pub struct DeviceInfo {
    /// Local device name.
    pub device_name: String,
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

/// Size of broadcast session ID for public beto core advertisements.
pub const BROADCAST_SESSION_ID_SIZE: usize = 5;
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

/// A handle representing the device's identity within a certain visibility scope.
///
/// Used to sign and verify signatures during a connection authentication handshake.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct IdentityHandle {
    /// Credential id
    pub credential_id: i64,
    /// Name of the provider
    pub provider_name: ProviderName,
    /// Visibility scope
    pub visibility_scope: VisibilityScope,
}

impl IdentityHandle {
    /// Creates an identity handle.
    pub fn new(
        credential_id: i64,
        provider_name: ProviderName,
        visibility_scope: VisibilityScope,
    ) -> Self {
        Self { credential_id, provider_name, visibility_scope }
    }
}

/// Identity proof used during TLS handshake.
#[derive(Clone, Debug, PartialEq)]
pub struct IdentityProof {
    /// Ed25519 SPKI for 'Certificate' message.
    pub raw_public_key: Vec<u8>,
    /// 4-byte random salt.
    pub salt: [u8; 4],
    /// 64-bit hash of peer's public key.
    pub chosen_peer_identity: u64,
    /// Serialized Binary Fuse Filter.
    pub filter: Vec<u8>,
}

/// Result of matching a wire blob filter against local identities.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchResult {
    /// The handle used to refer to the matched hardware key.
    pub handle: IdentityHandle,
    /// The SPKI bytes to be sent in the TLS 'Certificate' message.
    pub raw_public_key: Vec<u8>,
}
