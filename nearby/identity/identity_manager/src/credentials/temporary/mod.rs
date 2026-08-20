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

pub mod derivation;
pub mod provider;

use crate::errors::CredentialsError;
use crate::types::IdentityHandle;
use credential_proto::proto::DeviceIdentityMetaData;
use up_adv::credential::standard::BroadcastCredential;

/// Interface to manage lifecycle operations of short-lived temporary credentials.
pub trait TemporaryCredential: Send + Sync {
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

    /// Sign raw byte payload with private key associated with identity handle.
    fn sign(
        &self,
        handle: &IdentityHandle,
        data: &[u8],
    ) -> Result<Vec<u8>, crate::errors::AuthenticationError>;

    /// Fetch the broadcast credential associated with the temporary handle.
    fn get_broadcast_credential(
        &self,
        handle: &IdentityHandle,
    ) -> Result<BroadcastCredential, CredentialsError>;
}
