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

use crate::medium::nfc::{NfcProvider, NfcSession};
use crate::medium::MediumError;
use async_trait::async_trait;
use nearby_nfc::{GeSessionHandle, GestureExchangeApi};
use std::sync::Arc;

/// A specialized NFC Provider that uses GMS Core's GestureExchange service
/// instead of raw physical NFC interactions.
#[derive(Debug, Clone)]
pub struct GestureExchangeNfcProvider {
    ge_api: Arc<dyn GestureExchangeApi>,
}

impl GestureExchangeNfcProvider {
    /// Creates a new GestureExchangeNfcProvider.
    pub fn new(ge_api: Arc<dyn GestureExchangeApi>) -> Self {
        Self { ge_api }
    }
}

#[async_trait]
impl NfcProvider for GestureExchangeNfcProvider {
    async fn start_initiator(&self, aid: &[u8]) -> Result<Box<dyn NfcSession>, MediumError> {
        let handle = self
            .ge_api
            .register_initiator("UP_NFC".to_string(), aid.to_vec())
            .map_err(|e| MediumError::InternalError(format!("GE init failed: {:?}", e)))?;

        Ok(Box::new(GestureExchangeNfcSession { handle, ge_api: self.ge_api.clone() }))
    }

    async fn start_responder(&self, aid: &[u8]) -> Result<Box<dyn NfcSession>, MediumError> {
        let handle = self
            .ge_api
            .register_responder("UP_NFC".to_string(), aid.to_vec())
            .map_err(|e| MediumError::InternalError(format!("GE resp failed: {:?}", e)))?;

        Ok(Box::new(GestureExchangeNfcSession { handle, ge_api: self.ge_api.clone() }))
    }
}

/// A session adapter wrapping `GeSessionHandle`.
pub struct GestureExchangeNfcSession {
    handle: Arc<dyn GeSessionHandle>,
    ge_api: Arc<dyn GestureExchangeApi>,
}

#[async_trait]
impl NfcSession for GestureExchangeNfcSession {
    async fn write(&mut self, data: &[u8]) -> Result<(), MediumError> {
        self.handle
            .write(data.to_vec())
            .await
            .map_err(|_| MediumError::InternalError("GE write failed".to_string()))
    }

    async fn read(&mut self) -> Result<Vec<u8>, MediumError> {
        self.handle
            .read()
            .await
            .map_err(|_| MediumError::InternalError("GE read failed".to_string()))
    }
}

impl Drop for GestureExchangeNfcSession {
    fn drop(&mut self) {
        // Automatically confirm gesture as failure if dropped early.
        // The real state machine would call this on success.
        let transfer_id = self.handle.get_transfer_id();
        self.ge_api.confirm_gesture(transfer_id, false);
    }
}
