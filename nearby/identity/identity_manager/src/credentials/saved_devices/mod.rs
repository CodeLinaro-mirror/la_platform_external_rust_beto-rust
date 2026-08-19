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

use crate::credentials::providers::TlsAuthProvider;
use crate::errors::CredentialsError;
use crate::types::IdentityHandle;
use unified_protocol_common::VisibilityScope;

pub(crate) mod provider;

use crate::types::SavedDeviceRecord;

/// Interface to manage lifecycle operations of secure element-paired Saved Device Records.
pub trait SavedDevices: TlsAuthProvider + Send + Sync {
    /// Generate a new Saved Device Record to be registered locally.
    fn generate_saved_device_record(
        &self,
        visibility_scope: VisibilityScope,
    ) -> Result<(IdentityHandle, Vec<u8>), CredentialsError>;

    /// Generate an SDR representational payload from a peer's RPK.
    fn generate_saved_device_record_with_peer_rpk(
        &self,
        peer_public_key: &[u8],
        visibility_scope: VisibilityScope,
    ) -> Result<Vec<u8>, CredentialsError>;

    /// Attach peer public key for verification.
    fn attach_public_key(
        &self,
        handle: &IdentityHandle,
        public_key: &[u8],
    ) -> Result<(), crate::errors::AuthenticationError>;

    /// Sign raw byte payload with private key associated with identity handle.
    fn sign(
        &self,
        handle: &IdentityHandle,
        data: &[u8],
    ) -> Result<Vec<u8>, crate::errors::AuthenticationError>;

    /// Returns the active Saved Device Records.
    fn get_active_saved_device_records(&self) -> Result<Vec<SavedDeviceRecord>, CredentialsError>;
}
