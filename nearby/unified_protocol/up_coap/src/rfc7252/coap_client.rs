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

use crate::*;
use async_trait::async_trait;
use coap::client::{ClientTransport, CoAPClient, ObserveMessage};
use coap::request::RequestBuilder;
use coap_lite::{Packet, RequestType};
use log::*;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc::{self, Receiver, Sender};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

const BLOCK1_FOR_UDP: usize = 1024;
const BLOCK1_FOR_L2CAP: usize = 1024;
const MAX_PENDING_EVENT: usize = 100;

/// UpCoapClient
pub struct UpCoapClient {
    next_token_id: AtomicU32,
    inner: AsyncMutex<CoAPClient<OscoreLayer>>,
    event_receiver: Arc<AsyncMutex<Receiver<CoapClientEvent>>>,
    uuid: Uuid,
}

impl UpCoapClient {
    /// To create a CoapClient
    pub async fn new(transport: Box<dyn Transport>, role: Role) -> Result<UpCoapClient, String> {
        let (event_sender, event_receiver) = mpsc::channel::<CoapClientEvent>(MAX_PENDING_EVENT);
        let uuid = Uuid::new_v4();
        let oscore = OscoreLayer::new(transport, role, uuid, None);
        let mut inner_client = CoAPClient::from_transport(oscore);
        // Set block-wise
        match role {
            Role::UdpClient => {
                inner_client.set_block1_size(BLOCK1_FOR_UDP);
            }
            Role::L2capClient => {
                inner_client.set_block1_size(BLOCK1_FOR_L2CAP);
            }
            _ => {}
        }
        let client = Self {
            next_token_id: AtomicU32::new(rand::random::<u32>()),
            inner: AsyncMutex::new(inner_client),
            event_receiver: Arc::new(AsyncMutex::new(event_receiver)),
            uuid,
        };
        let _ = client.register_control_message_observer(event_sender).await;
        Ok(client)
    }

    /// Get a unique token id
    async fn get_token(&self) -> (u32, Vec<u8>) {
        let token = self.next_token_id.fetch_add(1, Ordering::Relaxed);
        (token, token.to_be_bytes().to_vec())
    }

    async fn register_control_message_observer(
        &self,
        event_sender: Sender<CoapClientEvent>,
    ) -> Result<tokio::sync::oneshot::Sender<ObserveMessage>, String> {
        let _uuid = self.uuid;
        let handler = move |m: Packet| {
            if !m.payload.is_empty() {
                let event = CoapClientEvent::OnControlMessage(m.payload);
                let es = event_sender.clone();
                let _handle = tokio::spawn(async move {
                    let _ = es.send(event).await;
                });
            }
        };
        // To register an observer we have to send an empty PUT to
        // COAP_CONTROL_OBSERVE_PATH to update the resource first.
        let (_, token) = self.get_token().await;
        let req = RequestBuilder::new(COAP_CONTROL_OBSERVE_PATH, RequestType::Put)
            .token(Some(token))
            .data(None)
            .build();
        match self.inner.lock().await.send(req).await {
            Ok(resp) => {
                debug!("response for observe resource update - {resp:?}");
            }
            Err(e) => {
                return Err(e.to_string());
            }
        }
        // register the observer
        let observer = self
            .inner
            .lock()
            .await
            .observe(COAP_CONTROL_OBSERVE_PATH, handler)
            .await
            .map_err(|e| e.to_string())?;
        Ok(observer)
    }
}

#[async_trait]
impl CoapClient for UpCoapClient {
    async fn send_request(&self, request: CoapRequest) -> Result<CoapResponse, String> {
        let payload = request.payload;
        let data: Option<Vec<u8>>;
        let (_, token) = self.get_token().await;
        let req = RequestBuilder::new(&request.path, RequestType::from(request.code))
            .token(Some(token))
            .data(payload)
            .build();
        match self.inner.lock().await.send(req).await {
            Ok(resp) => {
                if !resp.message.payload.is_empty() {
                    data = Some(resp.message.payload);
                } else {
                    data = None;
                }
                Ok(CoapResponse::new(CoapResponseCode::from(resp.message.header.code), data))
            }
            Err(e) => Err(e.to_string()),
        }
    }

    async fn send_control_message(&self, message: &[u8]) -> Result<(), String> {
        let (_, token) = self.get_token().await;
        let payload = Some(message.to_vec());
        let req = RequestBuilder::new(COAP_CONTROL_MESSAGE_PATH, RequestType::Put)
            .token(Some(token))
            .data(payload)
            .build();
        match self.inner.lock().await.send(req).await {
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    async fn next_event(&self) -> Option<CoapClientEvent> {
        self.event_receiver.lock().await.recv().await
    }

    async fn export_tls_keying_material(
        &self,
        _out_len: usize,
        _label: &str,
    ) -> Result<Vec<u8>, String> {
        // TODO: implement export_tls_keying_material
        Ok(vec![])
    }
}

#[async_trait]
impl ClientTransport for OscoreLayer {
    async fn recv(&self, buf: &mut [u8]) -> std::io::Result<(usize, Option<SocketAddr>)> {
        if !self.is_authenticated_or_not_required() {
            match self.do_auth().await {
                Ok(_) => {
                    debug!("transport authenticated");
                }
                Err(e) => {
                    return Err(std::io::Error::other(e.to_string()));
                }
            }
        }
        let security_context = self.get_security_context().await;
        // Receive raw encrypted bytes from the underlying Transport.
        let packet = self.transport.recv().await?;
        match &security_context {
            Some(sc) => {
                let decrypted_len = self
                    .unwrap_packet(sc, &packet, buf)
                    .await
                    .map_err(|e| std::io::Error::other(format!("OSCORE recv failed: {e:?}")))?;
                Ok((decrypted_len, self.transport.peer_addr()))
            }
            None => {
                let len = packet.len();
                let received = buf
                    .get_mut(..len)
                    .ok_or(std::io::Error::other("not enough buffer".to_string()))?;
                received.copy_from_slice(&packet);
                Ok((len, self.transport.peer_addr()))
            }
        }
    }

    async fn send(&self, buf: &[u8]) -> std::io::Result<usize> {
        if !self.is_authenticated_or_not_required() {
            return Err(std::io::Error::other("transport is not authenticated".to_string()));
        }
        //TODO: save the security_context to somewhere else
        let security_context = self.get_security_context().await;
        match &security_context {
            Some(sc) => {
                let bytes = self
                    .wrap_packet(sc, buf)
                    .await
                    .map_err(|e| std::io::Error::other(format!("OSCORE send failed: {e:?}")))?;
                // Send the encrypted bytes via the underlying Transport.
                self.transport.send(&bytes).await
            }
            None => self.transport.send(buf).await,
        }
    }
}
