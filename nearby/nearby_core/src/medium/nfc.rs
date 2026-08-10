// Copyright 2025 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//

//! NFC-specific medium definitions and abstract traits for Dependency Injection.
//!
//! This module decouples the core NFC state machines from the underlying OS
//! implementations, allowing seamless support for both raw OS NFC (Native) and
//! GMS Core Tap-To-Transfer (Android GE) backends.

use crate::medium::MediumError;
use async_trait::async_trait;

/// Abstract provider for NFC lifecycle management.
///
/// This trait isolates the complex duty-cycling (Time-Slicing) and OS-specific
/// bindings from `nearby_core`. The core simply requests to start a role,
/// and this provider handles the rest until a connection is established.
#[async_trait]
pub trait NfcProvider: Send + Sync {
    /// Starts the initiator (Reader) session and awaits a successful connection.
    ///
    /// For Native providers, this will physically start polling as an NFC Reader.
    /// For GE providers, this delegates to the Tap-To-Transfer APIs.
    ///
    /// Returns the session abstraction for data transport.
    async fn start_initiator(&self, aid: &[u8]) -> Result<Box<dyn NfcSession>, MediumError>;

    /// Starts the responder (HCE/Tag) session and awaits a successful connection.
    ///
    /// For Native providers, this will physically start broadcasting as an HCE service.
    /// For GE providers, this delegates to the Tap-To-Transfer APIs.
    ///
    /// Returns the session abstraction for data transport.
    async fn start_responder(&self, aid: &[u8]) -> Result<Box<dyn NfcSession>, MediumError>;

    /// Confirms a gesture for the NFC session.
    async fn confirm_gesture(&self) -> Result<(), MediumError> {
        Ok(())
    }

    /// Gets the transfer ID for the NFC session.
    fn transfer_id(&self) -> Option<Vec<u8>> {
        None
    }

    /// Stops the NFC provider explicitly.
    async fn stop(&self) -> Result<(), MediumError> {
        Ok(())
    }
}

/// Abstract session for bidirectional NFC data transport.
///
/// This trait acts as a byte stream. The underlying implementation is responsible
/// for handling physical MTU constraints, APDU framing, and packet chunking (e.g.,
/// via `ApduFramingMode::SoftwareChunkingV1` or `Passthrough`).
#[async_trait]
pub trait NfcSession: Send + Sync {
    /// Writes data to the NFC session.
    async fn write(&mut self, data: &[u8]) -> Result<(), MediumError>;

    /// Reads data from the NFC session.
    async fn read(&mut self) -> Result<Vec<u8>, MediumError>;
}
