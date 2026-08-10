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

use super::header::*;
use super::option_value::*;
use super::packet::*;
use crate::api::{
    CoapCode, CoapRequest, CoapResponse, CoapResponseCode, PeerConnectionEvent, UpCoapError,
};
use crate::common::{COAP_CONTROL_MESSAGE_PATH, COAP_CONTROL_OBSERVE_PATH};
use crate::server::{UpCoapRequestHandler, RESPONSE_TIMEOUT_SEC};
use bytes::Bytes;
use coap::server::Responder;
use log::info;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};
use tokio::time::{timeout, Duration};

const MAX_MESSAGE_SIZE: u32 = 48 * 1024;

type Block2Cache = Arc<std::sync::Mutex<HashMap<Bytes, (std::time::Instant, Bytes)>>>;

/// Rfc8323 Server implementation for reliable transports.
pub struct Rfc8323Server {
    event_sender: tokio::sync::mpsc::Sender<PeerConnectionEvent>,
    observer_table: HashMap<String, Bytes>,
    pending_control_messages: Vec<Vec<u8>>,
    remote_max_message_size: AtomicU32,
    block1_reassembly: HashMap<Bytes, (std::time::Instant, Vec<u8>)>,
    block2_responses: Block2Cache,
}

impl Rfc8323Server {
    /// New an Rfc8323Server
    pub fn new(event_sender: tokio::sync::mpsc::Sender<PeerConnectionEvent>) -> Self {
        Self {
            event_sender,
            observer_table: HashMap::new(),
            pending_control_messages: Vec::new(),
            remote_max_message_size: AtomicU32::new(128 * 1024),
            block1_reassembly: HashMap::new(),
            block2_responses: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }

    /// Run the server loop for a reliable transport.
    pub async fn run(
        mut self,
        mut receiver: UnboundedReceiver<(Vec<u8>, Arc<dyn Responder>)>,
        mut control_rx: UnboundedReceiver<Vec<u8>>,
    ) -> std::io::Result<()> {
        let mut last_responder: Option<Arc<dyn Responder>> = None;
        let mut cleanup_interval = tokio::time::interval(Duration::from_secs(10));

        loop {
            tokio::select! {
                _ = cleanup_interval.tick() => {
                    let now = std::time::Instant::now();
                    let timeout = Duration::from_secs(60);

                    // Cleanup block1 reassembly
                    self.block1_reassembly.retain(|_, (last_update, _)| {
                        now.duration_since(*last_update) < timeout
                    });

                    // Cleanup block2 responses
                    if let Ok(mut cache) = self.block2_responses.lock() {
                        cache.retain(|_, (last_update, _)| {
                            now.duration_since(*last_update) < timeout
                        });
                    }
                }
                res = receiver.recv() => {
                    match res {
                        Some((packet_bytes, responder)) => {
                            last_responder = Some(responder.clone());
                            let packet = match Packet::from_bytes(Bytes::from(packet_bytes)) {
                                Ok(p) => p,
                                Err(e) => {
                                    info!("Failed to parse RFC8323 packet: {e:?}");
                                    continue;
                                }
                            };

                            match self.handle_incoming_packet(packet, responder).await {
                                Ok(true) => {}
                                Ok(false) => break,
                                Err(e) => {
                                    info!("Error processing packet: {e:?}");
                                    return Err(std::io::Error::other(e));
                                }
                            }
                        }
                        None => break,
                    }
                },
                message = control_rx.recv() => {
                    if let Some(msg) = message {
                        match (&last_responder, self.observer_table.get(COAP_CONTROL_OBSERVE_PATH)) {
                            (Some(responder), Some(token)) => {
                                let mut resp = Packet::new();
                                resp.header.code = MessageClass::Response(ResponseType::Content);
                                resp.set_token(token.clone());
                                resp.add_option(CoapOption::Observe, vec![]);
                                resp.payload = Bytes::from(msg);
                                if let Ok(bytes) = resp.to_bytes() {
                                    responder.respond(bytes.to_vec()).await;
                                }
                            }
                            _ => {
                                self.pending_control_messages.push(msg);
                            }
                        }
                    } else {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    async fn handle_block2(
        &self,
        packet: &Packet,
        responder: &Arc<dyn Responder>,
        block2: Block,
    ) -> Result<bool, UpCoapError> {
        let token = packet.token.clone();
        let payload_opt = {
            let mut cache =
                self.block2_responses.lock().map_err(|_| std::io::Error::other("lock poisoned"))?;
            if let Some((last_update, payload)) = cache.get_mut(&token) {
                *last_update = std::time::Instant::now();
                Some(payload.clone())
            } else {
                None
            }
        };
        if let Some(full_payload) = payload_opt {
            let offset = (block2.num as usize) * 1024;
            let remote_max = self.remote_max_message_size.load(Ordering::SeqCst) as usize;
            let chunk_size = std::cmp::min(remote_max, full_payload.len().saturating_sub(offset));
            let more = (offset + chunk_size) < full_payload.len();

            let mut resp = Packet::new();
            resp.header.code = MessageClass::Response(ResponseType::Content);
            resp.set_token(token.clone());
            resp.add_option_as(CoapOption::Block2, Block::new(block2.num, more, 7));
            resp.payload = full_payload.slice(offset..offset + chunk_size);

            if let Ok(bytes) = resp.to_bytes() {
                responder.respond(bytes.to_vec()).await;
            }

            if !more {
                let mut cache = self
                    .block2_responses
                    .lock()
                    .map_err(|_| std::io::Error::other("lock poisoned"))?;
                let _ = cache.remove(&token);
            }
            Ok(true)
        } else {
            Ok(false)
        }
    }

    async fn handle_block1(
        &mut self,
        packet: &Packet,
        responder: &Arc<dyn Responder>,
        block1: Block,
    ) -> Result<Option<Packet>, UpCoapError> {
        let token = packet.token.clone();
        let entry = self
            .block1_reassembly
            .entry(token.clone())
            .or_insert_with(|| (std::time::Instant::now(), Vec::new()));
        entry.0 = std::time::Instant::now();
        let buffer = &mut entry.1;

        // RFC 8323: NUM is the offset in 1024-byte units.
        let offset = (block1.num as usize) * 1024;
        let end = offset + packet.payload.len();

        if buffer.len() < end {
            buffer.resize(end, 0);
        }
        if let Some(s) = buffer.get_mut(offset..end) {
            s.copy_from_slice(&packet.payload);
        }

        if block1.m {
            let mut resp = Packet::new();
            resp.header.code = MessageClass::Response(ResponseType::Continue);
            resp.set_token(token);
            resp.add_option_as(CoapOption::Block1, block1);
            if let Ok(bytes) = resp.to_bytes() {
                responder.respond(bytes.to_vec()).await;
            }
            Ok(None)
        } else {
            let mut final_packet = packet.clone();
            let payload_vec =
                self.block1_reassembly.remove(&token).map(|(_, p)| p).unwrap_or_default();
            final_packet.payload = Bytes::from(payload_vec);
            Ok(Some(final_packet))
        }
    }

    async fn handle_incoming_packet(
        &mut self,
        packet: Packet,
        responder: Arc<dyn Responder>,
    ) -> Result<bool, UpCoapError> {
        match packet.header.code {
            MessageClass::Request(method) => {
                info!("[up_coap] received a request.");

                // 1. Handle internal registration (e.g. control_observer)
                if let Some(token) = self.handle_registration(&packet, &responder).await {
                    let path = Self::get_path(&packet);
                    let is_control_observer = path == COAP_CONTROL_OBSERVE_PATH;
                    let _ = self.observer_table.insert(path, token);

                    if is_control_observer {
                        let messages: Vec<Vec<u8>> =
                            self.pending_control_messages.drain(..).collect();
                        for msg in messages {
                            let _ = self.send_notification(&responder, msg).await;
                        }
                    }
                    return Ok(true);
                }

                // 2. Handle BERT Block retrieval (Block2)
                if let Some(Ok(block2)) = packet.get_first_option_as::<Block>(CoapOption::Block2) {
                    if block2.szx == 7 && self.handle_block2(&packet, &responder, block2).await? {
                        return Ok(true);
                    }
                }

                // 3. Handle BERT Block reassembly (Block1)
                let mut final_packet_to_handle = None;
                if let Some(Ok(block1)) = packet.get_first_option_as::<Block>(CoapOption::Block1) {
                    if block1.szx == 7 {
                        if let Some(final_packet) =
                            self.handle_block1(&packet, &responder, block1).await?
                        {
                            final_packet_to_handle = Some(final_packet);
                        } else {
                            return Ok(true); // Handled middle block, continue loop
                        }
                    }
                }

                let packet_to_process = final_packet_to_handle.unwrap_or(packet);
                let event_sender_clone = self.event_sender.clone();
                let responder_clone = responder.clone();
                let block2_cache = self.block2_responses.clone();
                let remote_max = self.remote_max_message_size.load(Ordering::SeqCst);
                std::mem::drop(tokio::spawn(async move {
                    if let Err(e) = Self::handle_request(
                        packet_to_process,
                        method,
                        event_sender_clone,
                        responder_clone,
                        block2_cache,
                        remote_max,
                    )
                    .await
                    {
                        info!("Error handling RFC8323 request: {e}");
                    }
                }));
            }
            MessageClass::Signal(SignalType::Csm) => {
                info!("[up_coap] received a CSM.");
                if let Some(Ok(size)) =
                    packet.get_first_option_as::<OptionValueU32>(CoapOption::MaxMessageSize)
                {
                    self.remote_max_message_size.store(size.0, Ordering::SeqCst);
                    info!("Remote CSM: MaxMessageSize = {}", size.0);
                }

                let mut csm_resp = Packet::new();
                csm_resp.header.code = MessageClass::Signal(SignalType::Csm);
                csm_resp
                    .add_option_as(CoapOption::MaxMessageSize, OptionValueU32(MAX_MESSAGE_SIZE));
                csm_resp.add_option(CoapOption::BlockWiseTransfer, vec![]);
                if let Ok(csm_bytes) = csm_resp.to_bytes() {
                    responder.respond(csm_bytes.to_vec()).await;
                }
            }
            MessageClass::Signal(SignalType::Ping) => {
                info!("[up_coap] received a Signal.");
                let mut pong = Packet::new();
                pong.header.code = MessageClass::Signal(SignalType::Pong);
                pong.set_token(packet.token.clone());
                if let Ok(bytes) = pong.to_bytes() {
                    responder.respond(bytes.to_vec()).await;
                }
            }
            MessageClass::Signal(SignalType::Abort) => {
                info!("[up_coap] received an abort.");
                return Ok(false); // Break loop
            }
            MessageClass::Signal(SignalType::Release) => {
                info!("[up_coap] received a Release.");
                return Ok(false); // Break loop
            }
            _ => {}
        }
        Ok(true) // Continue loop
    }

    async fn send_notification(
        &self,
        responder: &Arc<dyn Responder>,
        payload: Vec<u8>,
    ) -> Result<(), UpCoapError> {
        if let Some(token) = self.observer_table.get(COAP_CONTROL_OBSERVE_PATH) {
            let mut notification = Packet::new();
            notification.header.code = MessageClass::Response(ResponseType::Content);
            notification.set_token(token.clone());
            notification.payload = Bytes::from(payload);
            notification.add_option(CoapOption::Observe, vec![]);

            let bytes = notification.to_bytes()?;
            responder.respond(bytes.to_vec()).await;
            Ok(())
        } else {
            Err(UpCoapError::Internal("No observer registered".to_string()))
        }
    }

    fn get_path(packet: &Packet) -> String {
        packet
            .get_option(crate::rfc8323::CoapOption::UriPath)
            .map(|list| {
                list.iter()
                    .map(|v| String::from_utf8_lossy(v).into_owned())
                    .collect::<Vec<String>>()
                    .join("/")
            })
            .unwrap_or_default()
    }

    async fn handle_registration(
        &self,
        packet: &Packet,
        responder: &Arc<dyn Responder>,
    ) -> Option<Bytes> {
        let path = Self::get_path(packet);
        if path == COAP_CONTROL_OBSERVE_PATH {
            if let Some(obs_option) = packet.get_first_option(crate::rfc8323::CoapOption::Observe) {
                if obs_option == &[0] {
                    let token = packet.token.clone();
                    let mut resp_packet = Packet::new();
                    resp_packet.header.code =
                        MessageClass::Response(crate::rfc8323::ResponseType::Content);
                    resp_packet.set_token(token.clone());
                    resp_packet.add_option(crate::rfc8323::CoapOption::Observe, vec![]);
                    if let Ok(resp_bytes) = resp_packet.to_bytes() {
                        responder.respond(resp_bytes.to_vec()).await;
                    }
                    return Some(token);
                }
            }
        }
        None
    }

    async fn handle_request(
        packet: Packet,
        _method: crate::rfc8323::RequestType,
        event_sender: tokio::sync::mpsc::Sender<PeerConnectionEvent>,
        responder: Arc<dyn Responder>,
        block2_cache: Block2Cache,
        remote_max: u32,
    ) -> Result<(), UpCoapError> {
        let path = Self::get_path(&packet);
        let token = packet.token.clone();

        // Handle control message sent from client to server (PUT to "control")
        if path == COAP_CONTROL_MESSAGE_PATH
            && matches!(packet.header.code, MessageClass::Request(crate::rfc8323::RequestType::Put))
        {
            let event = PeerConnectionEvent::OnControlMessage(packet.payload.to_vec());
            let _ = event_sender.send(event).await;

            let mut resp_packet = Packet::new();
            resp_packet.header.code = MessageClass::Response(crate::rfc8323::ResponseType::Changed);
            resp_packet.set_token(token);
            let resp_bytes = resp_packet.to_bytes()?;
            responder.respond(resp_bytes.to_vec()).await;
            return Ok(());
        }

        let (tx, mut rx) = unbounded_channel::<CoapResponse>();

        let payload = if packet.payload.is_empty() { None } else { Some(packet.payload.to_vec()) };
        let code = match packet.header.code {
            MessageClass::Request(crate::rfc8323::RequestType::Get) => CoapCode::Get,
            MessageClass::Request(crate::rfc8323::RequestType::Post) => CoapCode::Post,
            MessageClass::Request(crate::rfc8323::RequestType::Put) => CoapCode::Put,
            MessageClass::Request(crate::rfc8323::RequestType::Delete) => CoapCode::Delete,
            MessageClass::Request(crate::rfc8323::RequestType::Fetch) => CoapCode::Fetch,
            MessageClass::Request(crate::rfc8323::RequestType::Patch) => CoapCode::Patch,
            MessageClass::Request(crate::rfc8323::RequestType::IPatch) => CoapCode::IPatch,
            _ => CoapCode::Get,
        };
        let coap_request = CoapRequest::new(code, path, payload);
        let request_handler = Box::new(UpCoapRequestHandler::new(coap_request, tx));

        let _ = event_sender.send(PeerConnectionEvent::OnCoapRequest(request_handler)).await;

        if let Ok(Some(coap_response)) =
            timeout(Duration::from_secs(RESPONSE_TIMEOUT_SEC), rx.recv()).await
        {
            let mut resp_packet = Packet::new();
            resp_packet.header.code = match coap_response.code {
                CoapResponseCode::Created => {
                    MessageClass::Response(crate::rfc8323::ResponseType::Created)
                }
                CoapResponseCode::Deleted => {
                    MessageClass::Response(crate::rfc8323::ResponseType::Deleted)
                }
                CoapResponseCode::Valid => {
                    MessageClass::Response(crate::rfc8323::ResponseType::Valid)
                }
                CoapResponseCode::Changed => {
                    MessageClass::Response(crate::rfc8323::ResponseType::Changed)
                }
                CoapResponseCode::Success => {
                    MessageClass::Response(crate::rfc8323::ResponseType::Content)
                }
                CoapResponseCode::Continue => {
                    MessageClass::Response(crate::rfc8323::ResponseType::Continue)
                }
                CoapResponseCode::BadRequest => {
                    MessageClass::Response(crate::rfc8323::ResponseType::BadRequest)
                }
                CoapResponseCode::Unauthorized => {
                    MessageClass::Response(crate::rfc8323::ResponseType::Unauthorized)
                }
                CoapResponseCode::Forbidden => {
                    MessageClass::Response(crate::rfc8323::ResponseType::Forbidden)
                }
                CoapResponseCode::NotFound => {
                    MessageClass::Response(crate::rfc8323::ResponseType::NotFound)
                }
                CoapResponseCode::MethodNotAllowed => {
                    MessageClass::Response(crate::rfc8323::ResponseType::MethodNotAllowed)
                }
                CoapResponseCode::InternalServerError => {
                    MessageClass::Response(crate::rfc8323::ResponseType::InternalServerError)
                }
                CoapResponseCode::NotImplemented => {
                    MessageClass::Response(crate::rfc8323::ResponseType::NotImplemented)
                }
                CoapResponseCode::ServiceUnavailable => {
                    MessageClass::Response(crate::rfc8323::ResponseType::ServiceUnavailable)
                }
            };
            resp_packet.set_token(token.clone());

            if let Some(payload) = coap_response.payload.map(Bytes::from) {
                let remote_max = remote_max as usize;
                if payload.len() > remote_max {
                    let chunk_size = std::cmp::min(remote_max, payload.len());
                    let more = payload.len() > chunk_size;
                    resp_packet.add_option_as(CoapOption::Block2, Block::new(0, more, 7));
                    resp_packet.payload = payload.slice(..chunk_size);
                    if more {
                        let mut cache = block2_cache
                            .lock()
                            .map_err(|e| UpCoapError::Internal(e.to_string()))?;
                        let _ = cache.insert(token, (std::time::Instant::now(), payload));
                    }
                } else {
                    resp_packet.payload = payload;
                }
            }

            let resp_bytes = resp_packet.to_bytes()?;
            responder.respond(resp_bytes.to_vec()).await;
        }
        Ok(())
    }
}
