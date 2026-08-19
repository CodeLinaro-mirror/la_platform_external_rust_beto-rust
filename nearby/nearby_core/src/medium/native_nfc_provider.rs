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

#![allow(unused)]
use crate::medium::manager::sockets::nfc_socket::{ApduFramedSession, ApduFramingMode};
use crate::medium::nfc::{NfcProvider, NfcSession};
use crate::medium::MediumError;
use async_trait::async_trait;
use nearby_nfc::{NfcApduRequest, NfcApi, NfcHceHandle, NfcReaderHandle};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout, Duration};

const KEEPALIVE_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Native NFC provider for platform NFC operations.
pub struct NativeNfcProvider {
    nfc_api: Arc<dyn NfcApi>,
}

impl NativeNfcProvider {
    /// Creates a new `NativeNfcProvider` with the provided `NfcApi`.
    pub fn new(nfc_api: Arc<dyn NfcApi>) -> Self {
        Self { nfc_api }
    }
}

#[async_trait]
impl NfcProvider for NativeNfcProvider {
    async fn start_initiator(&self, aid: &[u8]) -> Result<Box<dyn NfcSession>, MediumError> {
        let reader = self
            .nfc_api
            .start_reader_session("UP_NFC".into(), aid.to_vec())
            .map_err(|e| MediumError::InternalError(format!("Failed to start reader: {e:?}")))?;

        let session = NativeReaderSession::new(reader);
        Ok(Box::new(ApduFramedSession::new(Box::new(session), ApduFramingMode::SoftwareChunkingV1)))
    }

    async fn start_responder(&self, aid: &[u8]) -> Result<Box<dyn NfcSession>, MediumError> {
        let hce = self
            .nfc_api
            .start_hce_session("UP_NFC".into(), aid.to_vec())
            .map_err(|e| MediumError::InternalError(format!("Failed to start HCE: {e:?}")))?;

        let session = NativeHceSession::new(hce);
        Ok(Box::new(ApduFramedSession::new(Box::new(session), ApduFramingMode::SoftwareChunkingV1)))
    }
}

struct NativeReaderSession {
    rx: mpsc::UnboundedReceiver<Vec<u8>>,
    tx: mpsc::UnboundedSender<Vec<u8>>,
    _task: tokio::task::JoinHandle<()>,
}

impl NativeReaderSession {
    fn new(reader: Arc<dyn NfcReaderHandle>) -> Self {
        let (tx_in, mut rx_in) = mpsc::unbounded_channel::<Vec<u8>>();
        let (tx_out, rx_out) = mpsc::unbounded_channel::<Vec<u8>>();

        let reader_clone = reader.clone();
        let _task = tokio::spawn(async move {
            loop {
                // Wait for outgoing data, or timeout to send an empty poll
                let payload = match timeout(KEEPALIVE_POLL_INTERVAL, rx_in.recv()).await {
                    Ok(Some(data)) => data,
                    Ok(None) => break, // Channel closed
                    Err(_elapsed) => {
                        // Timeout: send an empty poll (0x03, 0x00) payload over the air.
                        // This background polling allows the Responder to multiplex roles
                        // and send data if it has any queued up.
                        vec![0x03, 0x00]
                    }
                };

                match reader_clone.transceive(payload).await {
                    Ok(response) => {
                        if !response.is_empty() && tx_out.send(response).is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        // Transceive failed (e.g. TagLostException). Break immediately so stop_reader()
                        // runs and tx_out drops, notifying session.read() that the session closed.
                        break;
                    }
                }
            }
            reader_clone.stop_reader();
        });

        Self { rx: rx_out, tx: tx_in, _task }
    }
}

#[async_trait]
impl NfcSession for NativeReaderSession {
    async fn read(&mut self) -> Result<Vec<u8>, MediumError> {
        self.rx.recv().await.ok_or_else(|| MediumError::InternalError("Session closed".into()))
    }

    async fn write(&mut self, data: &[u8]) -> Result<(), MediumError> {
        self.tx.send(data.to_vec()).map_err(|_| MediumError::InternalError("Session closed".into()))
    }
}

struct NativeHceSession {
    rx: mpsc::UnboundedReceiver<Vec<u8>>,
    tx: mpsc::UnboundedSender<Vec<u8>>,
    _task: tokio::task::JoinHandle<()>,
}

impl NativeHceSession {
    fn new(hce: Arc<dyn NfcHceHandle>) -> Self {
        let (tx_in, mut rx_in) = mpsc::unbounded_channel::<Vec<u8>>();
        let (tx_out, rx_out) = mpsc::unbounded_channel::<Vec<u8>>();

        let hce_clone = hce.clone();
        let _task = tokio::spawn(async move {
            while let Some(req) = hce_clone.incoming_apdu().await {
                if !req.data.is_empty() && tx_out.send(req.data.clone()).is_err() {
                    break;
                }
                // For HCE, we must reply synchronously. Wait for the upper layer to provide a response,
                // or timeout and send empty response.
                let response = if req.data == [0x03, 0x00] {
                    rx_in.try_recv().unwrap_or_else(|_| vec![0x03, 0x00])
                } else {
                    match timeout(Duration::from_millis(100), rx_in.recv()).await {
                        Ok(Some(data)) => data,
                        Ok(None) => break,          // closed
                        Err(_) => vec![0x03, 0x00], // empty ack
                    }
                };
                req.response_callback.send_response(response);
            }
            hce_clone.stop_hce();
        });

        Self { rx: rx_out, tx: tx_in, _task }
    }
}

#[async_trait]
impl NfcSession for NativeHceSession {
    async fn read(&mut self) -> Result<Vec<u8>, MediumError> {
        self.rx.recv().await.ok_or_else(|| MediumError::InternalError("Session closed".into()))
    }

    async fn write(&mut self, data: &[u8]) -> Result<(), MediumError> {
        self.tx.send(data.to_vec()).map_err(|_| MediumError::InternalError("Session closed".into()))
    }
}
