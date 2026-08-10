// Copyright 2026 Google LLC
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

use async_trait::async_trait;
use std::sync::Arc;

/// A platform-independent trait for Near Field Communication (NFC) operations,
/// implemented by host platforms and consumed by Oxide/Beto Core.
pub trait NfcApi: Send + Sync + std::fmt::Debug {
    /// Starts an NFC Host Card Emulation (HCE) session.
    ///
    /// Returns an `NfcHceHandle` to manage the HCE service lifecycle.
    fn start_hce_session(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcHceHandle>, NfcError>;

    /// Starts an NFC Reader/Writer mode session.
    ///
    /// Returns an `NfcReaderHandle` to manage the active reader lifecycle.
    fn start_reader_session(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcReaderHandle>, NfcError>;
}

/// Handles the passive HCE session (Responder).
#[async_trait]
pub trait NfcHceHandle: Send + Sync + std::fmt::Debug {
    /// Asynchronously waits for the next incoming APDU command from the Reader.
    async fn incoming_apdu(&self) -> Option<NfcApduRequest>;

    /// Stops the card emulation session.
    fn stop_hce(&self);
}

/// Represents a received APDU command request.
#[derive(Clone, Debug)]
pub struct NfcApduRequest {
    /// The unique session identifier.
    pub session_id: u64,
    /// The raw bytes of the incoming APDU command.
    pub data: Vec<u8>,
    /// Callback interface allowing Rust to return response bytes synchronously to the HCE service.
    pub response_callback: Arc<dyn NfcApduResponseCallback>,
}

/// Callback interface allowing Rust to return response bytes synchronously to the HCE service.
pub trait NfcApduResponseCallback: Send + Sync + std::fmt::Debug {
    /// Sends the response APDU bytes back to the remote reader.
    fn send_response(&self, data: Vec<u8>);
}

/// Handles the active Reader session (Initiator).
#[async_trait]
pub trait NfcReaderHandle: Send + Sync + std::fmt::Debug {
    /// Transceives a command APDU to the HCE card synchronously.
    async fn transceive(&self, command_apdu: Vec<u8>) -> Result<Vec<u8>, NfcError>;

    /// Stops the active reader session.
    fn stop_reader(&self);
}

/// Errors that can occur during NFC operations.
#[derive(thiserror::Error, Debug)]
pub enum NfcError {
    /// NFC transceiver communication failed.
    #[error("NFC transceiver communication failed.")]
    TransceiverError,
    /// Failed to start HCE service.
    #[error("Failed to start HCE service.")]
    HceStartFailed,
    /// Failed to start Reader session.
    #[error("Failed to start Reader session.")]
    ReaderStartFailed,
}

/// A platform-independent trait for GestureExchange (GE) Tap-To-Transfer operations.
pub trait GestureExchangeApi: Send + Sync + std::fmt::Debug {
    /// Registers this device as an initiator via GE.
    fn register_initiator(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn GeSessionHandle>, NfcError>;

    /// Registers this device as a responder via GE.
    fn register_responder(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn GeSessionHandle>, NfcError>;

    /// Confirms the gesture state for UI synchronization.
    fn confirm_gesture(&self, transfer_id: u64, is_success: bool);
}

/// Represents an active Tap-To-Transfer session handle.
#[async_trait]
pub trait GeSessionHandle: Send + Sync + std::fmt::Debug {
    /// Asynchronously waits to receive the full payload.
    async fn read(&self) -> Result<Vec<u8>, NfcError>;

    /// Asynchronously writes the full payload.
    async fn write(&self, data: Vec<u8>) -> Result<(), NfcError>;

    /// Gets the unique identifier for this transfer tap event.
    fn get_transfer_id(&self) -> u64;
}
