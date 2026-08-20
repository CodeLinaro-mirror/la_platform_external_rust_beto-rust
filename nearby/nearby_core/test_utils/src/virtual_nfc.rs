// Copyright 2026 Google LLC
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

//! In-memory virtual NFC hub and simulated API for test environments.

use async_trait::async_trait;
use nearby_nfc::{
    NfcApduRequest, NfcApduResponseCallback, NfcApi, NfcError, NfcHceHandle, NfcReaderHandle,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

/// Response callback for virtual NFC APDU exchange.
#[derive(Debug)]
pub struct VirtualApduResponseCallback {
    tx: Mutex<Option<oneshot::Sender<Vec<u8>>>>,
}

impl NfcApduResponseCallback for VirtualApduResponseCallback {
    fn send_response(&self, data: Vec<u8>) {
        if let Ok(mut tx_guard) = self.tx.lock() {
            if let Some(tx) = tx_guard.take() {
                let _ = tx.send(data);
            }
        }
    }
}

/// Active virtual Reader handle for an Initiator device.
#[derive(Debug)]
pub struct VirtualNfcReaderHandle {
    device_id: u64,
    hub: Arc<VirtualNfcHub>,
}

#[async_trait]
impl NfcReaderHandle for VirtualNfcReaderHandle {
    async fn transceive(&self, command_apdu: Vec<u8>) -> Result<Vec<u8>, NfcError> {
        self.hub.transceive_from_reader(self.device_id, command_apdu).await
    }

    fn stop_reader(&self) {
        self.hub.unregister_reader(self.device_id);
    }
}

/// Active virtual HCE handle for a Responder device.
#[derive(Debug)]
pub struct VirtualNfcHceHandle {
    device_id: u64,
    rx_apdu: tokio::sync::Mutex<mpsc::UnboundedReceiver<NfcApduRequest>>,
    hub: Arc<VirtualNfcHub>,
}

#[async_trait]
impl NfcHceHandle for VirtualNfcHceHandle {
    async fn incoming_apdu(&self) -> Option<NfcApduRequest> {
        let mut rx = self.rx_apdu.lock().await;
        rx.recv().await
    }

    fn stop_hce(&self) {
        self.hub.unregister_hce(self.device_id);
    }
}

/// Per-device Virtual NFC API implementation.
#[derive(Debug)]
pub struct VirtualNfcApi {
    device_id: u64,
    hub: Arc<VirtualNfcHub>,
}

impl VirtualNfcApi {
    pub fn new(device_id: u64, hub: Arc<VirtualNfcHub>) -> Self {
        Self { device_id, hub }
    }
}

impl NfcApi for VirtualNfcApi {
    fn start_hce_session(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcHceHandle>, NfcError> {
        self.hub.create_hce_session(self.device_id, service_id, aid)
    }

    fn start_reader_session(
        &self,
        service_id: String,
        aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcReaderHandle>, NfcError> {
        self.hub.create_reader_session(self.device_id, service_id, aid)
    }
}

/// The central virtual NFC Hub coordinating APDU exchanges between simulated devices.
#[derive(Debug)]
pub struct VirtualNfcHub {
    hce_senders: Mutex<HashMap<u64, mpsc::UnboundedSender<NfcApduRequest>>>,
    active_taps: Mutex<HashMap<u64, u64>>,
}

impl Default for VirtualNfcHub {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualNfcHub {
    pub fn new() -> Self {
        Self { hce_senders: Mutex::new(HashMap::new()), active_taps: Mutex::new(HashMap::new()) }
    }

    /// Connects two devices in a simulated physical NFC tap (initiator -> responder).
    pub fn trigger_tap(&self, initiator_id: u64, responder_id: u64) {
        let mut taps = self.active_taps.lock().unwrap();
        taps.insert(initiator_id, responder_id);
    }

    pub fn create_hce_session(
        self: &Arc<Self>,
        device_id: u64,
        _service_id: String,
        _aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcHceHandle>, NfcError> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.hce_senders.lock().unwrap().insert(device_id, tx);
        Ok(Arc::new(VirtualNfcHceHandle {
            device_id,
            rx_apdu: tokio::sync::Mutex::new(rx),
            hub: self.clone(),
        }))
    }

    pub fn create_reader_session(
        self: &Arc<Self>,
        device_id: u64,
        _service_id: String,
        _aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcReaderHandle>, NfcError> {
        Ok(Arc::new(VirtualNfcReaderHandle { device_id, hub: self.clone() }))
    }

    pub fn unregister_hce(&self, device_id: u64) {
        self.hce_senders.lock().unwrap().remove(&device_id);
    }

    pub fn unregister_reader(&self, device_id: u64) {
        self.active_taps.lock().unwrap().remove(&device_id);
    }

    async fn transceive_from_reader(
        &self,
        reader_id: u64,
        command_apdu: Vec<u8>,
    ) -> Result<Vec<u8>, NfcError> {
        let responder_id = {
            let taps = self.active_taps.lock().unwrap();
            *taps.get(&reader_id).ok_or(NfcError::TransceiverError)?
        };

        let hce_tx = {
            let senders = self.hce_senders.lock().unwrap();
            senders.get(&responder_id).cloned().ok_or(NfcError::TransceiverError)?
        };

        let (resp_tx, resp_rx) = oneshot::channel();
        let callback = Arc::new(VirtualApduResponseCallback { tx: Mutex::new(Some(resp_tx)) });

        let req = NfcApduRequest {
            session_id: reader_id,
            data: command_apdu,
            response_callback: callback,
        };

        hce_tx.send(req).map_err(|_| NfcError::TransceiverError)?;

        resp_rx.await.map_err(|_| NfcError::TransceiverError)
    }
}
