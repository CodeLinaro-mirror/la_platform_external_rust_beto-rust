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
    AuthMode, CoapCode, CoapRequest, CoapRequestHandler, CoapResponse, CoapServer, CoapServerEvent,
    PeerConnection, PeerConnectionEvent, UpCoapError,
};
use crate::common::{Role, TransportType, COAP_CONTROL_MESSAGE_PATH, COAP_CONTROL_OBSERVE_PATH};
use crate::rfc8323::Rfc8323Server;
use crate::transport::Transport;
use crate::transport_adapter::CoapTransportAdapter;
use async_trait::async_trait;
use coap::request::RequestBuilder;
use coap::server::{Listener, RequestHandler, Responder, TransportRequestSender};
use coap::Server as Rfc7252Server;
use coap_lite::{CoapRequest as CoapLiteRequest, MessageClass, RequestType};

use log::*;
use std::net::SocketAddr;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use tokio::sync::mpsc::{self, unbounded_channel, Receiver, Sender, UnboundedSender};
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::{timeout, Duration};
use tokio_util::future::FutureExt;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

pub(crate) const RESPONSE_TIMEOUT_SEC: u64 = 30;
const MAX_PENDING_EVENT: usize = 100;

/// Creates an UpCoAP server supporting stream and datagram transports
pub async fn new_server(
    transport_rx: Receiver<Box<dyn Transport>>,
    auth_mode: AuthMode,
) -> Result<Box<dyn CoapServer>, UpCoapError> {
    Ok(Box::new(UpCoapServer::new(transport_rx, auth_mode).await?))
}

type Request = CoapLiteRequest<SocketAddr>;

type ResponseSender = UnboundedSender<(Vec<u8>, SocketAddr)>;

/// UpResponder
#[derive(Clone)]
pub(crate) struct UpResponder {
    addr: SocketAddr,
    tx: ResponseSender,
}

/// coap crate defines the Responder trait, SocketAddr is required in the responder.
/// For UDP it will be the peer_addr, but for L2CAP we will set a default SocketAddr
/// for the responder to work.
/// UpResponder implementation
impl UpResponder {
    /// Creates a new UpResponder
    pub(crate) fn new(tx: ResponseSender, in_addr: Option<SocketAddr>) -> Self {
        let addr = match in_addr {
            Some(a) => a,
            None => SocketAddr::new(IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)), 0),
        };
        Self { tx, addr }
    }
}

#[async_trait]
impl Responder for UpResponder {
    async fn respond(&self, response: Vec<u8>) {
        let _ = self.tx.send((response, self.addr));
    }
    fn address(&self) -> SocketAddr {
        self.addr
    }
}

#[async_trait]
impl Listener for CoapTransportAdapter {
    async fn listen(
        self: Box<Self>,
        request_sender: TransportRequestSender,
    ) -> std::io::Result<tokio::task::JoinHandle<std::io::Result<()>>> {
        Ok(tokio::spawn(self.receive_loop(request_sender)))
    }
}

impl CoapTransportAdapter {
    /// Server receive loop
    pub async fn receive_loop(mut self, sender: TransportRequestSender) -> std::io::Result<()> {
        if let Some(tx) = self.on_connected.take() {
            let _ = tx.send(sender.clone());
        }
        let security_context = self.get_security_context().await;
        let (response_sender, mut response_receiver) = unbounded_channel::<(Vec<u8>, SocketAddr)>();

        let transport_writer = self.transport.clone();
        let sc_writer = security_context.clone();
        let cancellation_token_writer = self.cancellation_token.clone();

        // Spawn writer task
        let writer_handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = cancellation_token_writer.cancelled() => {
                        debug!("writer task cancelled");
                        break;
                    }
                    response = response_receiver.recv() => {
                        if let Some((packet, _to)) = response {
                            match &sc_writer {
                                Some(sc) => {
                                    match sc.encrypt(&packet) {
                                        Ok(encrypted) => {
                                            if let Err(e) = transport_writer.send(&encrypted).await {
                                                error!("writer task send error: {e:?}");
                                                break;
                                            }
                                        }
                                        Err(e) => {
                                            error!("writer task encrypt error: {e:?}");
                                            break;
                                        }
                                    }
                                }
                                None => {
                                    if let Err(e) = transport_writer.send(&packet).await {
                                        error!("writer task send error: {e:?}");
                                        break;
                                    }
                                }
                            }
                        } else {
                            debug!("writer task response channel closed");
                            break;
                        }
                    }
                }
            }
            debug!("writer task exiting");
        });

        // Reader loop (runs in current task)
        let transport_reader = self.transport;
        let sc_reader = security_context;
        let cancellation_token_reader = self.cancellation_token;

        let result = async {
            loop {
                tokio::select! {
                    _ = cancellation_token_reader.cancelled() => {
                        debug!("reader loop cancelled");
                        break;
                    }
                    message = transport_reader.recv() => {
                        match message {
                            Ok(packet) => {
                                let len = packet.len();
                                let from = transport_reader.peer_addr();
                                match &sc_reader {
                                    Some(sc) => {
                                        let mut buf = vec![0u8; len];
                                        match sc.decrypt(&packet, &mut buf) {
                                            Ok(decrypted_len) => {
                                                buf.truncate(decrypted_len);
                                                if sender.send((buf, Arc::new(UpResponder::new(response_sender.clone(), from)))).is_err() {
                                                    return Err(std::io::Error::other("server channel error"));
                                                }
                                            }
                                            Err(e) => {
                                                return Err(std::io::Error::other(format!("OSCORE decrypt failed: {e:?}")));
                                            }
                                        }
                                    }
                                    None => {
                                        if sender.send((packet, Arc::new(UpResponder::new(response_sender.clone(), from)))).is_err() {
                                            return Err(std::io::Error::other("server channel error"));
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                return Err(e);
                            }
                        }
                    }
                }
            }
            Ok(())
        }.await;

        // Ensure writer task is stopped
        cancellation_token_reader.cancel();
        let _ = writer_handle.await;

        result
    }
}

/// Coap server for Unified Protocol
pub(crate) struct UpCoapServer {
    task_tracker: TaskTracker,
    cancellation_token: CancellationToken,
    event_sender: Sender<CoapServerEvent>,
    event_receiver: Arc<AsyncMutex<Receiver<CoapServerEvent>>>,
}

impl UpCoapServer {
    /// Creates a new UpCoapServer
    pub async fn new(
        transport_rx: mpsc::Receiver<Box<dyn Transport>>,
        auth_mode: AuthMode,
    ) -> Result<Self, UpCoapError> {
        let task_tracker = TaskTracker::new();
        let cancellation_token = CancellationToken::new();
        let (event_sender, event_receiver) = mpsc::channel::<CoapServerEvent>(MAX_PENDING_EVENT);
        let server = Self {
            task_tracker,
            cancellation_token,
            event_sender,
            event_receiver: Arc::new(AsyncMutex::new(event_receiver)),
        };

        server.start_transport_receiver(transport_rx, auth_mode).await?;

        Ok(server)
    }

    async fn start_a_server_task(
        task_tracker: TaskTracker,
        cancellation_token: CancellationToken,
        transport: Arc<dyn Transport>,
        auth_mode: AuthMode,
        server_event_sender: Sender<CoapServerEvent>,
    ) -> Result<(), UpCoapError> {
        let transport_type = transport.get_type();
        let (peer_event_sender, peer_event_receiver) =
            mpsc::channel::<PeerConnectionEvent>(MAX_PENDING_EVENT);
        let request_handler = CoapServerRequestHandler { event_sender: peer_event_sender.clone() };
        let (connected_tx, connected_rx) = tokio::sync::oneshot::channel();
        transport.authenticate(auth_mode.clone()).await?;
        let mut adapter = CoapTransportAdapter::new(transport.clone(), cancellation_token.clone());
        // Delegate authentication entirely to the underlying transport
        adapter.on_connected = Some(connected_tx);

        let cancellation_token_clone = cancellation_token.clone();
        let task_tracker_clone = task_tracker.clone();
        let transport_clone = transport.clone();
        let _handle = task_tracker.spawn(async move {
            let _peer_handle = task_tracker_clone.spawn(
                cancellation_token_clone.run_until_cancelled_owned(async move {
                    if let Ok(req_sender) = connected_rx.await {
                        let peer_connection = UpPeerConnection {
                            event_receiver: Arc::new(AsyncMutex::new(peer_event_receiver)),
                            req_sender,
                            transport: transport_clone,
                        };
                        let _ = server_event_sender
                            .send(CoapServerEvent::OnPeerConnected {
                                peer_connection: Box::new(peer_connection),
                            })
                            .await;
                    }
                }),
            );

            match transport_type {
                TransportType::Datagram => {
                    let listeners: Vec<Box<dyn Listener>> = vec![Box::new(adapter)];
                    let server = Rfc7252Server::from_listeners(listeners);
                    match server
                        .run(request_handler)
                        .with_cancellation_token_owned(cancellation_token)
                        .await
                    {
                        Some(_) => {}
                        None => info!("coap server task is canceled."),
                    }
                }
                TransportType::Stream => {
                    let rfc8323_server = Rfc8323Server::new(peer_event_sender);
                    let (request_tx, request_rx) =
                        unbounded_channel::<(Vec<u8>, Arc<dyn Responder>)>();
                    let cancellation_token_clone2 = cancellation_token.clone();
                    let _server_handle = task_tracker_clone.spawn(async move {
                        match rfc8323_server
                            .run(request_rx, mpsc::unbounded_channel().1)
                            .with_cancellation_token_owned(cancellation_token_clone2)
                            .await
                        {
                            Some(_) => {}
                            None => info!("rfc8323 server task is canceled."),
                        }
                    });
                    // Run IO loop manually for reliable transports using OscoreLayer receive_loop
                    match adapter
                        .receive_loop(request_tx)
                        .with_cancellation_token_owned(cancellation_token)
                        .await
                    {
                        Some(_) => {}
                        None => info!("rfc8323 io task is canceled."),
                    }
                }
            }
        });

        Ok(())
    }

    /// Starts a transport receiver task to receive transports from UP.
    async fn start_transport_receiver(
        &self,
        mut transport_rx: mpsc::Receiver<Box<dyn Transport>>,
        auth_mode: AuthMode,
    ) -> std::io::Result<()> {
        let event_sender = self.event_sender.clone();
        let task_tracker_clone = self.task_tracker.clone();
        let token = self.cancellation_token.clone();
        let cancellation_token = self.cancellation_token.clone();
        let _handle =
            self.task_tracker.spawn(cancellation_token.run_until_cancelled_owned(async move {
                while let Some(mut transport) = transport_rx.recv().await {
                    transport.as_mut().set_role(Role::Server);
                    match UpCoapServer::start_a_server_task(
                        task_tracker_clone.clone(),
                        token.clone(),
                        Arc::from(transport),
                        auth_mode.clone(),
                        event_sender.clone(),
                    )
                    .await
                    {
                        Ok(()) => {}
                        Err(e) => {
                            info!("error starting a packet-io transport {e:?}");
                        }
                    }
                }
                info!("Transport channel closed");
            }));
        Ok(())
    }
}

#[async_trait]
impl CoapServer for UpCoapServer {
    async fn next_event(&self) -> Option<CoapServerEvent> {
        self.event_receiver.lock().await.recv().await
    }
}

/// Represents an established CoAP peer connection.
pub struct UpPeerConnection {
    event_receiver: Arc<AsyncMutex<Receiver<PeerConnectionEvent>>>,
    req_sender: TransportRequestSender,
    transport: Arc<dyn Transport>,
}

#[async_trait]
impl PeerConnection for UpPeerConnection {
    async fn next_event(&self) -> Option<PeerConnectionEvent> {
        self.event_receiver.lock().await.recv().await
    }

    async fn send_control_message(&self, message: &[u8]) -> Result<(), UpCoapError> {
        let payload = Some(message.to_vec());
        let req = RequestBuilder::new(COAP_CONTROL_OBSERVE_PATH, RequestType::Put)
            .token(None)
            .data(payload)
            .build();
        let data = req.message.to_bytes().map_err(|e| UpCoapError::MessageError(e.to_string()))?;
        let (response_sender, mut response_receiver) = unbounded_channel::<(Vec<u8>, SocketAddr)>();
        self.req_sender
            .send((data, Arc::new(UpResponder::new(response_sender.clone(), None))))
            .map_err(|e| UpCoapError::Internal(e.to_string()))?;
        let _ = response_receiver
            .recv()
            .await
            .ok_or_else(|| UpCoapError::Internal("channel closed".to_string()))?;
        Ok(())
    }

    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, UpCoapError> {
        self.transport.export_tls_keying_material(out_len, label).await
    }
}

impl Drop for UpCoapServer {
    fn drop(&mut self) {
        let _ = self.task_tracker.close();
        self.cancellation_token.cancel();
    }
}

#[derive(Debug)]
pub(crate) struct UpCoapRequestHandler {
    request: CoapRequest,
    responder: UnboundedSender<CoapResponse>,
}

impl UpCoapRequestHandler {
    pub(crate) fn new(request: CoapRequest, responder: UnboundedSender<CoapResponse>) -> Self {
        Self { request, responder }
    }
}

#[async_trait]
impl CoapRequestHandler for UpCoapRequestHandler {
    fn request(&self) -> &CoapRequest {
        &self.request
    }

    async fn respond(&self, response: CoapResponse) -> Result<(), UpCoapError> {
        self.responder.send(response).map_err(|e| UpCoapError::Internal(e.to_string()))
    }
}

/// Internal request handler processing incoming packets for an individual connection entity.
pub struct CoapServerRequestHandler {
    event_sender: Sender<PeerConnectionEvent>,
}

#[async_trait]
/// The request handler for a single request running in a dedicated async task - tasks
/// are spawned for multiple requests.
impl RequestHandler for CoapServerRequestHandler {
    async fn handle_request(&self, mut request: Box<Request>) -> Box<Request> {
        let (tx, mut rx) = unbounded_channel::<CoapResponse>();
        let path = request.get_path();
        match path.get(..) {
            Some(COAP_CONTROL_MESSAGE_PATH) => {
                debug!("control message received {request:?}");
                let event_sender = self.event_sender.clone();
                let _ = event_sender
                    .send(PeerConnectionEvent::OnControlMessage(request.message.payload.clone()))
                    .await;
            }
            Some(COAP_CONTROL_OBSERVE_PATH) => {}
            _ => {
                let payload = (!request.message.payload.is_empty())
                    .then_some(request.message.payload.clone());
                let coap_request =
                    CoapRequest::new(CoapCode::from(request.message.header.code), path, payload);
                let request_handler = Box::new(UpCoapRequestHandler::new(coap_request, tx));
                let event_sender = self.event_sender.clone();
                let _ =
                    event_sender.send(PeerConnectionEvent::OnCoapRequest(request_handler)).await;
                if let Some(response) = &mut request.response {
                    match timeout(Duration::from_secs(RESPONSE_TIMEOUT_SEC), rx.recv()).await {
                        Ok(Some(coap_response)) => {
                            response.message.payload = coap_response.payload.unwrap_or_default();
                            response.message.header.code = MessageClass::from(coap_response.code);
                        }
                        Ok(None) => {
                            debug!("No response");
                        }
                        Err(_) => {
                            debug!("Timed out waiting for response");
                        }
                    }
                }
            }
        }
        request
    }
}
