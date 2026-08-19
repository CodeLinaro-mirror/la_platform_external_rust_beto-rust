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

use crate::api::{
    AuthMode, CoapClient, CoapClientEvent, CoapRequest, CoapResponse, CoapResponseCode, UpCoapError,
};
use crate::common::{Role, TransportType, COAP_CONTROL_MESSAGE_PATH, COAP_CONTROL_OBSERVE_PATH};
use crate::rfc8323::Rfc8323Client;
use crate::transport::Transport;
use crate::transport_adapter::CoapTransportAdapter;
use async_trait::async_trait;
use coap::client::{ClientTransport, CoAPClient, ObserveMessage};
use coap::request::RequestBuilder;
use coap_lite::{Packet, RequestType};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use tokio::sync::mpsc::{self, Receiver, Sender};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

const BLOCK1_SIZE: usize = 1024;
const MAX_PENDING_EVENT: usize = 100;

// TODO: The auth mode is not enough for UP authentication, will be changed to AuthConfig.
/// Creates a RFC7252 or RFC8323 CoAP client based on the transport type.
pub async fn new_client(
    mut transport: Box<dyn Transport>,
    auth_mode: AuthMode,
) -> Result<Box<dyn CoapClient>, UpCoapError> {
    // Perform authentication synchronously for client transports
    transport.set_role(Role::Client);
    transport.authenticate(auth_mode).await?;

    let transport: Arc<dyn Transport> = Arc::from(transport);
    if transport.get_type() == TransportType::Stream {
        let client = Rfc8323Client::new(transport);
        // Signaling messages (CSM) should be sent immediately
        client.send_csm().await?;
        // Register the control message observer
        client.register_control_message_observer().await?;
        Ok(Box::new(client))
    } else {
        Ok(Box::new(Rfc7252Client::new(transport).await?))
    }
}

/// The RFC7252 Client
/// The implementation is based on the coap crate.
pub(crate) struct Rfc7252Client {
    next_token_id: AtomicU32,
    inner: AsyncMutex<CoAPClient<CoapTransportAdapter>>,
    event_receiver: Arc<AsyncMutex<Receiver<CoapClientEvent>>>,
    transport: Arc<dyn Transport>,
}

impl Rfc7252Client {
    /// Creates a CoapClient
    pub async fn new(transport: Arc<dyn Transport>) -> Result<Rfc7252Client, UpCoapError> {
        let (event_sender, event_receiver) = mpsc::channel::<CoapClientEvent>(MAX_PENDING_EVENT);

        // Construct CoapTransportAdapter cleanly delegating to underlying transport
        let adapter = CoapTransportAdapter::new(transport.clone(), CancellationToken::new());

        let mut inner_client = CoAPClient::from_transport(adapter);
        // Sets the blockwise block1 size
        inner_client.set_block1_size(BLOCK1_SIZE);

        let client = Self {
            next_token_id: AtomicU32::new(rand::random::<u32>()),
            inner: AsyncMutex::new(inner_client),
            event_receiver: Arc::new(AsyncMutex::new(event_receiver)),
            transport,
        };
        let _ = client.register_control_message_observer(event_sender).await?;
        Ok(client)
    }

    /// Gets a unique token id
    async fn get_token(&self) -> (u32, Vec<u8>) {
        let token = self.next_token_id.fetch_add(1, Ordering::Relaxed);
        (token, token.to_be_bytes().to_vec())
    }

    async fn register_control_message_observer(
        &self,
        event_sender: Sender<CoapClientEvent>,
    ) -> Result<tokio::sync::oneshot::Sender<ObserveMessage>, UpCoapError> {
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
        let _resp = self.inner.lock().await.send(req).await?;
        // Registers the observer
        let observer = self.inner.lock().await.observe(COAP_CONTROL_OBSERVE_PATH, handler).await?;
        Ok(observer)
    }
}

#[async_trait]
impl CoapClient for Rfc7252Client {
    async fn send_request(&self, request: CoapRequest) -> Result<CoapResponse, UpCoapError> {
        let payload = request.payload;
        let (_, token) = self.get_token().await;
        let req = RequestBuilder::new(&request.path, RequestType::from(request.code))
            .token(Some(token))
            .data(payload)
            .build();
        let resp = self.inner.lock().await.send(req).await?;
        let data = (!resp.message.payload.is_empty()).then_some(resp.message.payload);
        Ok(CoapResponse::new(CoapResponseCode::from(resp.message.header.code), data))
    }

    async fn send_control_message(&self, message: &[u8]) -> Result<(), UpCoapError> {
        let (_, token) = self.get_token().await;
        let payload = Some(message.to_vec());
        let req = RequestBuilder::new(COAP_CONTROL_MESSAGE_PATH, RequestType::Put)
            .token(Some(token))
            .data(payload)
            .build();
        let _ = self.inner.lock().await.send(req).await?;
        Ok(())
    }

    async fn next_event(&self) -> Option<CoapClientEvent> {
        self.event_receiver.lock().await.recv().await
    }

    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, UpCoapError> {
        self.transport.export_tls_keying_material(out_len, label).await
    }
}

#[async_trait]
impl ClientTransport for CoapTransportAdapter {
    async fn recv(&self, buf: &mut [u8]) -> std::io::Result<(usize, Option<SocketAddr>)> {
        let security_context = self.get_security_context().await;
        // Receives the raw encrypted bytes from the underlying Transport.
        let packet = self.transport.recv().await?;
        match &security_context {
            Some(sc) => {
                let decrypted_len = self.unwrap_packet(sc, &packet, buf).await.map_err(|e| {
                    std::io::Error::other(format!("CoapTransportAdapter recv failed: {e:?}"))
                })?;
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
        let security_context = self.get_security_context().await;
        match &security_context {
            Some(sc) => {
                let bytes = self.wrap_packet(sc, buf).await.map_err(|e| {
                    std::io::Error::other(format!("CoapTransportAdapter send failed: {e:?}"))
                })?;
                // Sends the encrypted bytes via the underlying Transport.
                self.transport.send(&bytes).await
            }
            None => self.transport.send(buf).await,
        }
    }
}
