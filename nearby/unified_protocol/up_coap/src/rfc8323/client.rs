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

use super::*;
use crate::api::UpCoapError;
use crate::api::{
    CoapClient, CoapClientEvent, CoapCode, CoapRequest, CoapResponse, CoapResponseCode,
};
use crate::common::{COAP_CONTROL_MESSAGE_PATH, COAP_CONTROL_OBSERVE_PATH};
use crate::transport::Transport;
use async_trait::async_trait;
use bytes::Bytes;
use log::info;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

const MAX_MESSAGE_SIZE: u32 = 48 * 1024;
const MAX_PENDING_EVENT: usize = 100;

struct Rfc8323ClientInner {
    transport: Arc<dyn Transport>,
    pending_requests: Mutex<HashMap<Bytes, oneshot::Sender<Packet>>>,
    next_token: AtomicU32,
    task_tracker: TaskTracker,
    cancellation_token: CancellationToken,
    event_sender: mpsc::Sender<CoapClientEvent>,
    event_receiver: Arc<AsyncMutex<mpsc::Receiver<CoapClientEvent>>>,
    observation_token: Mutex<Option<Bytes>>,
    remote_max_message_size: AtomicU32,
}

/// A CoAP client implementation for reliable transports (RFC 8323).
#[derive(Clone)]
pub struct Rfc8323Client {
    inner: Arc<Rfc8323ClientInner>,
}

impl Rfc8323Client {
    /// Creates a new Rfc8323Client.
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        let task_tracker = TaskTracker::new();
        let cancellation_token = CancellationToken::new();
        let (event_sender, event_receiver) = mpsc::channel(MAX_PENDING_EVENT);

        let inner = Arc::new(Rfc8323ClientInner {
            transport: transport.clone(),
            pending_requests: Mutex::new(HashMap::new()),
            next_token: AtomicU32::new(rand::random::<u32>()),
            task_tracker,
            cancellation_token,
            event_sender,
            event_receiver: Arc::new(AsyncMutex::new(event_receiver)),
            observation_token: Mutex::new(None),
            remote_max_message_size: AtomicU32::new(128 * 1024), // Initial small limit to trigger BERT
        });

        let inner_weak = Arc::downgrade(&inner);
        let token = inner.cancellation_token.clone();
        let tracker = inner.task_tracker.clone();
        let transport = inner.transport.clone();

        let _handle = tracker.spawn(async move {
            let receiver = transport.clone();
            loop {
                tokio::select! {
                    _ = token.cancelled() => {
                        info!("RFC8323 client loop cancelled");
                        break;
                    }
                    res = receiver.recv() => {
                        match res {
                            Ok(packet_bytes) => {
                                let inner_weak_clone = inner_weak.clone();
                                std::mem::drop(tokio::spawn(async move {
                                    let packet = match Packet::from_bytes(Bytes::from(packet_bytes)) {
                                        Ok(p) => p,
                                        Err(e) => {
                                            info!("Failed to parse RFC8323 packet in client: {e:?}");
                                            return;
                                        }
                                    };

                                    if let Some(inner_ref) = inner_weak_clone.upgrade() {
                                        let token_bytes = packet.token.clone();

                                        match packet.header.code {
                                            MessageClass::Request(_method) => {
                                                // Future support for server-to-client requests
                                            }
                                            MessageClass::Signal(SignalType::Csm) => {
                                                if let Some(Ok(size)) = packet.get_first_option_as::<OptionValueU32>(CoapOption::MaxMessageSize) {
                                                    inner_ref.remote_max_message_size.store(size.0, Ordering::SeqCst);
                                                    info!("Remote CSM: MaxMessageSize = {}", size.0);
                                                }
                                            }
                                            MessageClass::Signal(SignalType::Ping) => {
                                                let mut pong = Packet::new();
                                                pong.header.code = MessageClass::Signal(SignalType::Pong);
                                                pong.set_token(token_bytes.clone());
                                                if let Ok(bytes) = pong.to_bytes() {
                                                    let _ = inner_ref.transport.send(&bytes).await;
                                                }
                                            }
                                            MessageClass::Signal(SignalType::Abort) => {
                                                inner_ref.cancellation_token.cancel();
                                            }
                                            _ => {}
                                        }

                                        // Match against pending requests
                                        let mut pending_action = None;
                                        {
                                            if let Ok(mut pending) = inner_ref.pending_requests.lock() {
                                                if let Some(tx) = pending.remove(&packet.token) {
                                                    pending_action = Some(PendingAction::Trigger(tx));
                                                } else if let Ok(obs_token) = inner_ref.observation_token.lock() {
                                                    if obs_token.as_ref() == Some(&packet.token) {
                                                        pending_action = Some(PendingAction::Notify);
                                                    }
                                                }
                                            }
                                        }

                                        match pending_action {
                                            Some(PendingAction::Trigger(tx)) => {
                                                let _ = tx.send(packet);
                                            }
                                            Some(PendingAction::Notify) => {
                                                let event = CoapClientEvent::OnControlMessage(packet.payload.to_vec());
                                                let _ = inner_ref.event_sender.send(event).await;
                                            }
                                            None => {}
                                        }
                                    }
                                }));
                            }
                            Err(e) => {
                                info!("Transport error in RFC8323 client: {e:?}");
                                break;
                            }
                        }
                    }
                }
            }
        });

        Self { inner }
    }

    fn packet_to_response(packet: &Packet) -> CoapResponse {
        let code = match packet.header.code {
            MessageClass::Response(ResponseType::Created) => CoapResponseCode::Created,
            MessageClass::Response(ResponseType::Deleted) => CoapResponseCode::Deleted,
            MessageClass::Response(ResponseType::Valid) => CoapResponseCode::Valid,
            MessageClass::Response(ResponseType::Changed) => CoapResponseCode::Changed,
            MessageClass::Response(ResponseType::Content) => CoapResponseCode::Success,
            MessageClass::Response(ResponseType::Continue) => CoapResponseCode::Continue,
            MessageClass::Response(ResponseType::BadRequest) => CoapResponseCode::BadRequest,
            MessageClass::Response(ResponseType::Unauthorized) => CoapResponseCode::Unauthorized,
            MessageClass::Response(ResponseType::Forbidden) => CoapResponseCode::Forbidden,
            MessageClass::Response(ResponseType::NotFound) => CoapResponseCode::NotFound,
            MessageClass::Response(ResponseType::MethodNotAllowed) => {
                CoapResponseCode::MethodNotAllowed
            }
            MessageClass::Response(ResponseType::InternalServerError) => {
                CoapResponseCode::InternalServerError
            }
            MessageClass::Response(ResponseType::NotImplemented) => {
                CoapResponseCode::NotImplemented
            }
            MessageClass::Response(ResponseType::ServiceUnavailable) => {
                CoapResponseCode::ServiceUnavailable
            }
            MessageClass::Signal(SignalType::Pong) => CoapResponseCode::Success,
            _ => CoapResponseCode::Success,
        };
        let payload = if packet.payload.is_empty() { None } else { Some(packet.payload.to_vec()) };
        CoapResponse::new(code, payload)
    }

    fn get_next_token(&self) -> Bytes {
        let token = self.inner.next_token.fetch_add(1, Ordering::SeqCst);
        Bytes::from(token.to_be_bytes().to_vec())
    }

    /// Sends a CSM message.
    pub async fn send_csm(&self) -> Result<(), UpCoapError> {
        let mut packet = Packet::new();
        packet.header.code = MessageClass::Signal(SignalType::Csm);

        packet.add_option_as(CoapOption::MaxMessageSize, OptionValueU32(MAX_MESSAGE_SIZE));
        packet.add_option(CoapOption::BlockWiseTransfer, vec![]);

        let bytes = packet.to_bytes()?;
        let _ = self.inner.transport.send(&bytes).await?;
        Ok(())
    }

    /// Sends a Ping signal and waits for a Pong.
    pub async fn ping(&self) -> Result<(), UpCoapError> {
        if self.inner.cancellation_token.is_cancelled() {
            return Err(UpCoapError::Internal("Client is released".to_string()));
        }
        let mut packet = Packet::new();
        packet.header.code = MessageClass::Signal(SignalType::Ping);
        let token = self.get_next_token();
        packet.set_token(token.clone());

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self
                .inner
                .pending_requests
                .lock()
                .map_err(|e| UpCoapError::Internal(e.to_string()))?;
            let _ = pending.insert(token.clone(), tx);
        }

        let _guard =
            TokenGuard { token: token.clone(), pending_requests: Arc::downgrade(&self.inner) };

        let bytes = packet.to_bytes()?;
        let _ = self.inner.transport.send(&bytes).await?;

        match timeout(Duration::from_secs(5), rx).await {
            Ok(res) => {
                let p =
                    res.map_err(|_| UpCoapError::Internal("Pong channel closed".to_string()))?;
                if matches!(p.header.code, MessageClass::Signal(SignalType::Pong)) {
                    Ok(())
                } else {
                    Err(UpCoapError::MessageError("Expected Pong, got something else".to_string()))
                }
            }
            Err(_) => Err(UpCoapError::Timeout),
        }
    }

    /// Sends an Abort signal.
    pub async fn abort(&self, reason: &str) -> Result<(), UpCoapError> {
        if self.inner.cancellation_token.is_cancelled() {
            return Err(UpCoapError::Internal("Client is released".to_string()));
        }
        let mut packet = Packet::new();
        packet.header.code = MessageClass::Signal(SignalType::Abort);
        packet.payload = Bytes::copy_from_slice(reason.as_bytes());

        let bytes = packet.to_bytes()?;
        let _ = self.inner.transport.send(&bytes).await?;
        self.inner.cancellation_token.cancel();
        Ok(())
    }

    /// Sends a Release signal.
    pub async fn release(&self) -> Result<(), UpCoapError> {
        if self.inner.cancellation_token.is_cancelled() {
            return Ok(());
        }
        let mut packet = Packet::new();
        packet.header.code = MessageClass::Signal(SignalType::Release);

        let bytes = packet.to_bytes()?;
        let _ = self.inner.transport.send(&bytes).await?;
        self.inner.cancellation_token.cancel();
        Ok(())
    }

    /// Registers the control message observer.
    pub async fn register_control_message_observer(&self) -> Result<(), UpCoapError> {
        let mut packet = Packet::new();
        packet.header.code = MessageClass::Request(RequestType::Get);

        for segment in COAP_CONTROL_OBSERVE_PATH.split('/') {
            if !segment.is_empty() {
                packet.add_option(CoapOption::UriPath, segment.as_bytes().to_vec());
            }
        }

        packet.add_option(CoapOption::Observe, vec![0]);

        let token = self.get_next_token();
        packet.set_token(token.clone());

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self
                .inner
                .pending_requests
                .lock()
                .map_err(|e| UpCoapError::Internal(e.to_string()))?;
            let _ = pending.insert(token.clone(), tx);
        }

        {
            let mut obs_token = self
                .inner
                .observation_token
                .lock()
                .map_err(|e| UpCoapError::Internal(e.to_string()))?;
            *obs_token = Some(token.clone());
        }

        let bytes = packet.to_bytes()?;
        let _ = self.inner.transport.send(&bytes).await?;

        match timeout(Duration::from_secs(5), rx).await {
            Ok(res) => {
                let _ = res.map_err(|_| {
                    UpCoapError::Internal("Registration channel closed".to_string())
                })?;
                Ok(())
            }
            Err(_) => Err(UpCoapError::Timeout),
        }
    }
}

#[async_trait]
impl CoapClient for Rfc8323Client {
    async fn send_request(&self, request: CoapRequest) -> Result<CoapResponse, UpCoapError> {
        if self.inner.cancellation_token.is_cancelled() {
            return Err(UpCoapError::Internal("Client is released".to_string()));
        }
        let mut packet = Packet::new();
        packet.header.code = match request.code {
            CoapCode::Get => MessageClass::Request(RequestType::Get),
            CoapCode::Post => MessageClass::Request(RequestType::Post),
            CoapCode::Put => MessageClass::Request(RequestType::Put),
            CoapCode::Delete => MessageClass::Request(RequestType::Delete),
            CoapCode::Fetch => MessageClass::Request(RequestType::Fetch),
            CoapCode::Patch => MessageClass::Request(RequestType::Patch),
            CoapCode::IPatch => MessageClass::Request(RequestType::IPatch),
        };

        for segment in request.path.split('/') {
            if !segment.is_empty() {
                packet.add_option(CoapOption::UriPath, segment.as_bytes().to_vec());
            }
        }

        let token = self.get_next_token();
        packet.set_token(token.clone());

        let payload = request.payload.map(Bytes::from);
        let mut response_packet = if let Some(payload) = payload {
            let remote_max = self.inner.remote_max_message_size.load(Ordering::SeqCst) as usize;

            if payload.len() > remote_max {
                let mut current_offset = 0;
                let total_len = payload.len();
                let mut last_response = None;

                while current_offset < total_len {
                    let chunk_size = std::cmp::min(remote_max, total_len - current_offset);
                    let more = (current_offset + chunk_size) < total_len;

                    let mut bert_packet = packet.clone();
                    let num = (current_offset / 1024) as u32;
                    bert_packet.add_option_as(CoapOption::Block1, Block::new(num, more, 7));
                    bert_packet.payload =
                        payload.slice(current_offset..current_offset + chunk_size);

                    let bytes = bert_packet.to_bytes()?;
                    let (tx, rx) = oneshot::channel();
                    {
                        let mut pending = self
                            .inner
                            .pending_requests
                            .lock()
                            .map_err(|e| UpCoapError::Internal(e.to_string()))?;
                        let _ = pending.insert(token.clone(), tx);
                    }
                    let _guard = TokenGuard {
                        token: token.clone(),
                        pending_requests: Arc::downgrade(&self.inner),
                    };
                    let _ = self.inner.transport.send(&bytes).await?;

                    let resp = match timeout(Duration::from_secs(60), rx).await {
                        Ok(res) => res.map_err(|_| {
                            UpCoapError::Internal("Response channel closed".to_string())
                        })?,
                        Err(_) => return Err(UpCoapError::Timeout),
                    };

                    let response = Self::packet_to_response(&resp);

                    if response.code == CoapResponseCode::Continue {
                        if !more {
                            return Err(UpCoapError::MessageError(
                                "Received 2.31 Continue for final BERT block".to_string(),
                            ));
                        }
                        current_offset += chunk_size;
                    } else {
                        if more {
                            return Err(UpCoapError::MessageError(format!(
                                "Expected 2.31 Continue, got {:?}",
                                response.code
                            )));
                        }
                        last_response = Some(resp);
                        break;
                    }
                }
                last_response.ok_or_else(|| {
                    UpCoapError::MessageError("Unexpected end of BERT transfer".to_string())
                })?
            } else {
                packet.payload = payload;
                let bytes = packet.to_bytes()?;
                let (tx, rx) = oneshot::channel();
                {
                    let mut pending = self
                        .inner
                        .pending_requests
                        .lock()
                        .map_err(|e| UpCoapError::Internal(e.to_string()))?;
                    let _ = pending.insert(token.clone(), tx);
                }
                let _guard = TokenGuard {
                    token: token.clone(),
                    pending_requests: Arc::downgrade(&self.inner),
                };
                let _ = self.inner.transport.send(&bytes).await?;
                match timeout(Duration::from_secs(60), rx).await {
                    Ok(res) => res.map_err(|_| {
                        UpCoapError::Internal("Response channel closed".to_string())
                    })?,
                    Err(_) => return Err(UpCoapError::Timeout),
                }
            }
        } else {
            let bytes = packet.to_bytes()?;
            let (tx, rx) = oneshot::channel();
            {
                let mut pending = self
                    .inner
                    .pending_requests
                    .lock()
                    .map_err(|e| UpCoapError::Internal(e.to_string()))?;
                let _ = pending.insert(token.clone(), tx);
            }
            let _guard =
                TokenGuard { token: token.clone(), pending_requests: Arc::downgrade(&self.inner) };
            let _ = self.inner.transport.send(&bytes).await?;
            match timeout(Duration::from_secs(60), rx).await {
                Ok(res) => {
                    res.map_err(|_| UpCoapError::Internal("Response channel closed".to_string()))?
                }
                Err(_) => return Err(UpCoapError::Timeout),
            }
        };

        // --- BLOCK2 REASSEMBLY ---
        let mut full_payload: Vec<u8> = Vec::new();
        full_payload.extend_from_slice(&response_packet.payload[..]);

        loop {
            // Check for Block2 BERT reassembly
            if let Some(Ok(block2)) =
                response_packet.get_first_option_as::<Block>(CoapOption::Block2)
            {
                if block2.szx == 7 && block2.m {
                    // Fetch next block
                    let next_num = (full_payload.len() / 1024) as u32;
                    packet.remove_option(CoapOption::Block2);
                    packet.add_option_as(CoapOption::Block2, Block::new(next_num, false, 7));
                    // Method must be GET for subsequent blocks of a Block2 transfer (RFC 7959)
                    packet.header.code = MessageClass::Request(RequestType::Get);
                    packet.payload.clear();

                    let bytes = packet.to_bytes()?;
                    let (tx, rx) = oneshot::channel();
                    {
                        let mut pending = self
                            .inner
                            .pending_requests
                            .lock()
                            .map_err(|e| UpCoapError::Internal(e.to_string()))?;
                        let _ = pending.insert(token.clone(), tx);
                    }
                    let _guard = TokenGuard {
                        token: token.clone(),
                        pending_requests: Arc::downgrade(&self.inner),
                    };
                    let _ = self.inner.transport.send(&bytes).await?;
                    response_packet = match timeout(Duration::from_secs(60), rx).await {
                        Ok(res) => res.map_err(|_| {
                            UpCoapError::Internal("Response channel closed".to_string())
                        })?,
                        Err(_) => return Err(UpCoapError::Timeout),
                    };
                    full_payload.extend_from_slice(&response_packet.payload[..]);
                    continue;
                }
            }

            let mut final_response = Self::packet_to_response(&response_packet);
            final_response.payload =
                if full_payload.is_empty() { None } else { Some(full_payload) };
            return Ok(final_response);
        }
    }

    async fn send_control_message(&self, message: &[u8]) -> Result<(), UpCoapError> {
        let request =
            CoapRequest::new(CoapCode::Put, COAP_CONTROL_MESSAGE_PATH, Some(message.to_vec()));
        let _ = self.send_request(request).await?;
        Ok(())
    }

    async fn next_event(&self) -> Option<CoapClientEvent> {
        self.inner.event_receiver.lock().await.recv().await
    }

    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, UpCoapError> {
        self.inner.transport.export_tls_keying_material(out_len, label).await
    }

    async fn ping(&self) -> Result<(), UpCoapError> {
        self.ping().await
    }

    async fn abort(&self, reason: &str) -> Result<(), UpCoapError> {
        self.abort(reason).await
    }

    async fn release(&self) -> Result<(), UpCoapError> {
        self.release().await
    }
}

struct TokenGuard {
    token: Bytes,
    pending_requests: Weak<Rfc8323ClientInner>,
}

impl Drop for TokenGuard {
    fn drop(&mut self) {
        if let Some(inner) = self.pending_requests.upgrade() {
            if let Ok(mut pending) = inner.pending_requests.lock() {
                let _ = pending.remove(&self.token);
            }
        }
    }
}

enum PendingAction {
    Trigger(oneshot::Sender<Packet>),
    Notify,
}
