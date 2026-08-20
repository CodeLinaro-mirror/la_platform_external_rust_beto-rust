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

use crate::medium::native_nfc_provider::NativeNfcProvider;
use crate::medium::nfc::{NfcProvider, NfcSession};
use async_trait::async_trait;
use nearby_nfc::{
    NfcApduRequest, NfcApduResponseCallback, NfcApi, NfcError, NfcHceHandle, NfcReaderHandle,
};
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Debug)]
struct FakeNfcApduResponseCallback {
    tx: mpsc::UnboundedSender<Vec<u8>>,
}

impl NfcApduResponseCallback for FakeNfcApduResponseCallback {
    fn send_response(&self, data: Vec<u8>) {
        let _ = self.tx.send(data);
    }
}

#[derive(Debug, Clone)]
struct FakeNfcReaderHandle {
    // Channel to receive the transceive command from NativeReaderSession
    tx_req: mpsc::UnboundedSender<Vec<u8>>,
    // We could add rx_resp if we want to send data back to the Reader
}

#[async_trait]
impl NfcReaderHandle for FakeNfcReaderHandle {
    async fn transceive(&self, command_apdu: Vec<u8>) -> Result<Vec<u8>, NfcError> {
        let _ = self.tx_req.send(command_apdu);
        Ok(vec![]) // Always return empty for now, unless we want to simulate incoming data
    }

    fn stop_reader(&self) {}
}

#[derive(Debug)]
struct FakeNfcHceHandle {
    // Channel from test to inject incoming APDUs
    mut_rx_req: tokio::sync::Mutex<mpsc::UnboundedReceiver<Vec<u8>>>,
    // Channel to capture the responses sent back by NativeHceSession
    tx_resp: mpsc::UnboundedSender<Vec<u8>>,
}

#[async_trait]
impl NfcHceHandle for FakeNfcHceHandle {
    async fn incoming_apdu(&self) -> Option<NfcApduRequest> {
        let mut rx = self.mut_rx_req.lock().await;
        // The first read might be an error from timeout or empty, returning None would end session
        let data = rx.recv().await?;
        Some(NfcApduRequest {
            session_id: 1,
            data,
            response_callback: Arc::new(FakeNfcApduResponseCallback { tx: self.tx_resp.clone() }),
        })
    }

    fn stop_hce(&self) {}
}

#[derive(Debug)]
struct FakeNfcApi {
    reader_handle: Option<FakeNfcReaderHandle>,
    hce_handle: Option<Arc<FakeNfcHceHandle>>,
}

impl FakeNfcApi {
    fn new(reader_tx: mpsc::UnboundedSender<Vec<u8>>) -> Self {
        Self { reader_handle: Some(FakeNfcReaderHandle { tx_req: reader_tx }), hce_handle: None }
    }

    fn new_hce(
        hce_rx: mpsc::UnboundedReceiver<Vec<u8>>,
        resp_tx: mpsc::UnboundedSender<Vec<u8>>,
    ) -> Self {
        Self {
            reader_handle: None,
            hce_handle: Some(Arc::new(FakeNfcHceHandle {
                mut_rx_req: tokio::sync::Mutex::new(hce_rx),
                tx_resp: resp_tx,
            })),
        }
    }
}

#[async_trait]
impl NfcApi for FakeNfcApi {
    fn start_hce_session(
        &self,
        _service_id: String,
        _aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcHceHandle>, NfcError> {
        Ok(self.hce_handle.as_ref().unwrap().clone())
    }

    fn start_reader_session(
        &self,
        _service_id: String,
        _aid: Vec<u8>,
    ) -> Result<Arc<dyn NfcReaderHandle>, NfcError> {
        Ok(Arc::new(self.reader_handle.as_ref().unwrap().clone()))
    }
}

#[tokio::test]
async fn test_basic_reader_write() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let api = Arc::new(FakeNfcApi::new(tx));
    let provider = NativeNfcProvider::new(api);

    let mut session = provider.start_initiator(&[0x01]).await.unwrap();

    // Call write repeatedly
    session.write(b"hello").await.unwrap();
    session.write(b"world").await.unwrap();

    // ChunkingV1 will prepend the frame length or just slice it. [0x03, 0x00] meaning end-chunk
    let mut expected1 = vec![0x03, 0x00];
    expected1.extend_from_slice(b"hello");
    let payload1 = rx.recv().await.unwrap();
    assert_eq!(payload1, expected1);

    let mut expected2 = vec![0x03, 0x00];
    expected2.extend_from_slice(b"world");
    let payload2 = rx.recv().await.unwrap();
    assert_eq!(payload2, expected2);
}

#[tokio::test]
async fn test_reader_timeout_polling() {
    // Test that the NativeReaderSession sends [0x03, 0x00] every 50ms if no data is written.
    let (tx, mut rx) = mpsc::unbounded_channel();
    let api = Arc::new(FakeNfcApi::new(tx));
    let provider = NativeNfcProvider::new(api);

    let _session = provider.start_initiator(&[0x01]).await.unwrap();

    // Since we don't write anything, wait for the timeout mechanism to transmit an empty poll.
    let payload = rx.recv().await.unwrap();
    assert_eq!(payload, vec![0x03, 0x00]);

    // Should receive another one shortly
    let payload2 = rx.recv().await.unwrap();
    assert_eq!(payload2, vec![0x03, 0x00]);
}

#[tokio::test]
async fn test_basic_hce_flow() {
    let (tx_in, rx_in) = mpsc::unbounded_channel();
    let (tx_out, mut rx_out) = mpsc::unbounded_channel();
    let api = Arc::new(FakeNfcApi::new_hce(rx_in, tx_out));
    let provider = NativeNfcProvider::new(api);

    let mut session = provider.start_responder(&[0x01]).await.unwrap();

    // Send a mock incoming APDU to the HCE handle
    // Must be formatted by SoftwareChunkingV1 so it can be decoded by ApduFramedSession
    let mut req = vec![0x03, 0x00];
    req.extend_from_slice(b"incoming");
    tx_in.send(req).unwrap();

    // Session should read it
    let received = session.read().await.unwrap();
    assert_eq!(received, b"incoming");

    // When the session writes a response
    session.write(b"response").await.unwrap();

    // The HCE handle should send it back through the response callback with chunking header
    let response = rx_out.recv().await.unwrap();
    let mut expected_resp = vec![0x03, 0x00];
    expected_resp.extend_from_slice(b"response");
    assert_eq!(response, expected_resp);
}

#[tokio::test]
async fn test_hce_timeout_empty_ack() {
    let (tx_in, rx_in) = mpsc::unbounded_channel();
    let (tx_out, mut rx_out) = mpsc::unbounded_channel();
    let api = Arc::new(FakeNfcApi::new_hce(rx_in, tx_out));
    let provider = NativeNfcProvider::new(api);

    let _session = provider.start_responder(&[0x01]).await.unwrap();

    // Send an incoming APDU (does not matter what)
    tx_in.send(vec![0x03, 0x00]).unwrap();

    // If we don't call session.write() within 100ms, the NativeHceSession should automatically
    // respond with the empty ack [0x03, 0x00] via the response_callback to keep connection alive.
    // Let's just wait for the response to arrive in rx_out.
    let response = rx_out.recv().await.unwrap();
    assert_eq!(response, vec![0x03, 0x00]);
}
