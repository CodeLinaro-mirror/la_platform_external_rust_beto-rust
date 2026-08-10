// Copyright 2026 Google LLC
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
// limitations under the License.
//
//
use super::TransportAdapterError;

#[derive(Debug, Clone)]
pub struct SecurityContext {
    // Keying material and state (e.g., sequence numbers, replay window)
}

#[allow(dead_code)]
impl SecurityContext {
    /// Creates a new SecurityContext
    pub fn new() -> Self {
        Self {}
    }

    /// Wraps a single CoAP packet (potentially a block fragment).
    /// This is where RFC 8613 Section 6.2 is implemented.
    pub fn encrypt(&self, in_data: &[u8]) -> Result<Vec<u8>, TransportAdapterError> {
        // TODO: Implement actual OSCORE encryption.
        Ok(in_data.to_vec())
    }

    /// Unwraps a single OSCORE-protected CoAP packet (potentially a block fragment).
    pub fn decrypt(
        &self,
        in_data: &[u8],
        out_data: &mut [u8],
    ) -> Result<usize, TransportAdapterError> {
        // TODO: Implement actual OSCORE decryption.
        let len = in_data.len();
        if let Some(target) = out_data.get_mut(..len) {
            target.copy_from_slice(in_data);
            Ok(len)
        } else {
            Err(TransportAdapterError::DecryptionFailure)
        }
    }
}
