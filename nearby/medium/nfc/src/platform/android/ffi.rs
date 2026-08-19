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

/// A foreign FFI interface for Near Field Communication (NFC) operations,
/// implemented on the platform side (Kotlin/iOS) and injected into the FFI boundary.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait NfcFfi: Send + Sync + std::fmt::Debug {
    /// Starts an NFC Host Card Emulation (HCE) session.
    fn start_hce_session(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcHceHandleFfi>, NfcError>;

    /// Starts an NFC Reader/Writer mode session.
    fn start_reader_session(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcReaderHandleFfi>, NfcError>;
}

/// Handles the passive HCE session (Responder) at the FFI boundary.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait NfcHceHandleFfi: Send + Sync + std::fmt::Debug {
    /// Asynchronously waits for the next incoming APDU command from the Reader.
    async fn incoming_apdu(&self) -> Option<NfcApduRequestFfi>;

    /// Stops the card emulation session.
    fn stop_hce(&self);
}

/// Represents a received APDU command request at the FFI boundary.
#[derive(uniffi::Record, Clone, Debug)]
pub struct NfcApduRequestFfi {
    /// The unique session identifier.
    pub session_id: u64,
    /// The raw bytes of the incoming APDU command.
    pub data: Vec<u8>,
    /// Callback interface allowing Rust to return response bytes synchronously to the HCE service.
    pub response_callback: Arc<dyn NfcApduResponseCallbackFfi>,
}

/// Callback interface allowing Rust to return response bytes synchronously to the HCE service.
#[uniffi::export(with_foreign)]
pub trait NfcApduResponseCallbackFfi: Send + Sync + std::fmt::Debug {
    /// Sends the response APDU bytes back to the remote reader.
    fn send_response(&self, data: Vec<u8>);
}

/// Handles the active Reader session (Initiator) at the FFI boundary.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait NfcReaderHandleFfi: Send + Sync + std::fmt::Debug {
    /// Transceives a command APDU to the HCE card synchronously.
    async fn transceive(&self, command_apdu: Vec<u8>) -> Result<Vec<u8>, NfcError>;

    /// Stops the active reader session.
    fn stop_reader(&self);
}

/// Errors that can occur during NFC FFI operations.
#[derive(uniffi::Error, thiserror::Error, Debug)]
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

// =============================================================================
// FFI Adapter Bridges (Mapping FFI Traits to Pure Rust medium::nfc Traits)
// =============================================================================

use crate::{NfcApduRequest, NfcApduResponseCallback, NfcApi, NfcHceHandle, NfcReaderHandle};

/// FFI Adapter implementing the pure Rust `NfcApi` trait by wrapping `NfcFfi`.
#[derive(Debug)]
pub struct RustNfcApiAdapter {
    ffi_nfc: Arc<dyn NfcFfi>,
}

impl RustNfcApiAdapter {
    /// Creates a new FFI API adapter.
    pub fn new(ffi_nfc: Arc<dyn NfcFfi>) -> Self {
        Self { ffi_nfc }
    }
}

impl NfcApi for RustNfcApiAdapter {
    fn start_hce_session(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcHceHandle>, crate::NfcError> {
        let handle_ffi = self.ffi_nfc.start_hce_session(service_id, aid).map_err(|e| match e {
            NfcError::HceStartFailed => crate::NfcError::HceStartFailed,
            _ => crate::NfcError::TransceiverError,
        })?;
        Ok(Arc::new(RustNfcHceHandleAdapter { handle_ffi }))
    }

    fn start_reader_session(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcReaderHandle>, crate::NfcError> {
        let handle_ffi =
            self.ffi_nfc.start_reader_session(service_id, aid).map_err(|e| match e {
                NfcError::ReaderStartFailed => crate::NfcError::ReaderStartFailed,
                _ => crate::NfcError::TransceiverError,
            })?;
        Ok(Arc::new(RustNfcReaderHandleAdapter { handle_ffi }))
    }
}

#[derive(Debug)]
struct RustNfcHceHandleAdapter {
    handle_ffi: Arc<dyn NfcHceHandleFfi>,
}

#[async_trait]
impl NfcHceHandle for RustNfcHceHandleAdapter {
    async fn incoming_apdu(&self) -> Option<NfcApduRequest> {
        let req_ffi = self.handle_ffi.incoming_apdu().await?;
        Some(NfcApduRequest {
            session_id: req_ffi.session_id,
            data: req_ffi.data,
            response_callback: Arc::new(RustNfcApduResponseCallbackAdapter {
                cb_ffi: req_ffi.response_callback,
            }),
        })
    }

    fn stop_hce(&self) {
        self.handle_ffi.stop_hce();
    }
}

#[derive(Debug)]
struct RustNfcApduResponseCallbackAdapter {
    cb_ffi: Arc<dyn NfcApduResponseCallbackFfi>,
}

impl NfcApduResponseCallback for RustNfcApduResponseCallbackAdapter {
    fn send_response(&self, data: Vec<u8>) {
        self.cb_ffi.send_response(data);
    }
}

#[derive(Debug)]
struct RustNfcReaderHandleAdapter {
    handle_ffi: Arc<dyn NfcReaderHandleFfi>,
}

#[async_trait]
impl NfcReaderHandle for RustNfcReaderHandleAdapter {
    async fn transceive(&self, command_apdu: Vec<u8>) -> Result<Vec<u8>, crate::NfcError> {
        self.handle_ffi
            .transceive(command_apdu)
            .await
            .map_err(|_| crate::NfcError::TransceiverError)
    }

    fn stop_reader(&self) {
        self.handle_ffi.stop_reader();
    }
}

// =============================================================================
// GestureExchange FFI Traits
// =============================================================================

use crate::{GeSessionHandle, GestureExchangeApi};

/// A foreign FFI interface for GMS Core GestureExchange Client operations.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait GestureExchangeFfi: Send + Sync + std::fmt::Debug {
    /// Registers this device as an initiator.
    fn register_initiator(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn GeSessionFfi>, NfcError>;

    /// Registers this device as a responder.
    fn register_responder(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn GeSessionFfi>, NfcError>;

    /// Confirms the gesture state for UI synchronization.
    fn confirm_gesture(&self, transfer_id: u64, is_success: bool);
}

/// Represents an active Tap-To-Transfer session via GestureExchange.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait GeSessionFfi: Send + Sync + std::fmt::Debug {
    /// Asynchronously waits to receive the full payload.
    async fn read(&self) -> Result<Vec<u8>, NfcError>;

    /// Asynchronously writes the full payload.
    async fn write(&self, data: Vec<u8>) -> Result<(), NfcError>;

    /// Gets the unique identifier for this transfer tap event.
    fn get_transfer_id(&self) -> u64;
}

/// FFI Adapter implementing the pure Rust `GestureExchangeApi` trait by wrapping `GestureExchangeFfi`.
#[derive(Debug)]
pub struct RustGestureExchangeApiAdapter {
    ffi_api: Arc<dyn GestureExchangeFfi>,
}

impl RustGestureExchangeApiAdapter {
    /// Creates a new FFI API adapter.
    pub fn new(ffi_api: Arc<dyn GestureExchangeFfi>) -> Self {
        Self { ffi_api }
    }
}

impl GestureExchangeApi for RustGestureExchangeApiAdapter {
    fn register_initiator(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn GeSessionHandle>, crate::NfcError> {
        let handle_ffi = self.ffi_api.register_initiator(service_id, aid).map_err(|e| match e {
            _ => crate::NfcError::TransceiverError,
        })?;
        Ok(Arc::new(RustGeSessionHandleAdapter { handle_ffi }))
    }

    fn register_responder(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn GeSessionHandle>, crate::NfcError> {
        let handle_ffi = self.ffi_api.register_responder(service_id, aid).map_err(|e| match e {
            _ => crate::NfcError::TransceiverError,
        })?;
        Ok(Arc::new(RustGeSessionHandleAdapter { handle_ffi }))
    }

    fn confirm_gesture(&self, transfer_id: u64, is_success: bool) {
        self.ffi_api.confirm_gesture(transfer_id, is_success);
    }
}

#[derive(Debug)]
struct RustGeSessionHandleAdapter {
    handle_ffi: Arc<dyn GeSessionFfi>,
}

#[async_trait]
impl GeSessionHandle for RustGeSessionHandleAdapter {
    async fn read(&self) -> Result<Vec<u8>, crate::NfcError> {
        self.handle_ffi.read().await.map_err(|_| crate::NfcError::TransceiverError)
    }

    async fn write(&self, data: Vec<u8>) -> Result<(), crate::NfcError> {
        self.handle_ffi.write(data).await.map_err(|_| crate::NfcError::TransceiverError)
    }

    fn get_transfer_id(&self) -> u64 {
        self.handle_ffi.get_transfer_id()
    }
}
