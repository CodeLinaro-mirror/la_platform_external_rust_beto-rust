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
use coap::request::RequestBuilder;
use coap::server::{Listener, RequestHandler, Responder, TransportRequestSender};
use coap::Server;
use coap_lite::{CoapRequest as CoapLiteRequest, MessageClass, RequestType};
use futures::future;
use log::*;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::select;
use tokio::sync::mpsc::{self, unbounded_channel, Receiver, Sender, UnboundedSender};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use tokio::time::{timeout, Duration};
use tokio_util::future::FutureExt;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;

const RESPONSE_TIMEOUT_SEC: u64 = 10;
const MAX_PENDING_EVENT: usize = 100;

type Request = CoapLiteRequest<SocketAddr>;

type ResponseSender = UnboundedSender<(Vec<u8>, SocketAddr)>;

/// UpResponder
#[derive(Clone)]
pub struct UpResponder {
    addr: SocketAddr,
    tx: ResponseSender,
}

/// coap crate defines the Responder trait, SocketAddr is required in the responder.
/// For UDP it will be the peer_addr, but for L2CAP we will set a default SocketAddr
/// for the responder to work.
/// UpResponder implementation
impl UpResponder {
    /// Creates a new UpResponder
    pub fn new(tx: ResponseSender, in_addr: Option<SocketAddr>) -> Self {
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
impl Listener for OscoreLayer {
    async fn listen(
        mut self: Box<Self>,
        request_sender: TransportRequestSender,
    ) -> std::io::Result<JoinHandle<std::io::Result<()>>> {
        // This inserts a (uuid, request_sender) entry into the id_req_sender_map used by resource observing
        let _ =
            self.update_req_sender(request_sender.clone()).await.map_err(std::io::Error::other)?;
        Ok(tokio::spawn(self.receive_loop(request_sender)))
    }
}

impl OscoreLayer {
    /// Server receive loop
    pub async fn receive_loop(mut self, sender: TransportRequestSender) -> std::io::Result<()> {
        // dtls authentication
        if !self.is_authenticated_or_not_required() {
            match self.do_auth().await {
                Ok(()) => {
                    debug!("transport authenticated");
                }
                Err(e) => {
                    return Err(std::io::Error::other(e.to_string()));
                }
            }
        }
        if let Some(tx) = self.on_connected.take() {
            let _ = tx.send(());
        }
        let security_context = self.get_security_context().await;
        let (response_sender, mut response_receiver) = unbounded_channel::<(Vec<u8>, SocketAddr)>();
        loop {
            select! {
                message = self.transport.recv() => {
                    match message {
                        Ok(packet) => {
                            let len = packet.len();
                            let from = self.transport.peer_addr();
                            match &security_context {
                                Some(sc) => {
                                    let mut buf = vec![0u8; len];
                                    let decrypted_len = self.unwrap_packet(sc, &packet, &mut buf).await.map_err(|e| std::io::Error::other(format!("OSCORE recv failed: {e:?}")))?;
                                    buf.truncate(decrypted_len);
                                    sender.send((buf, Arc::new(UpResponder::new(response_sender.clone(), from)))).map_err( |_| std::io::Error::other("server channel error"))?;
                                }
                                None => {
                                    sender.send((packet, Arc::new(UpResponder::new(response_sender.clone(), from)))).map_err( |_| std::io::Error::other("server channel error"))?;
                                }
                            }
                        }
                        Err(e) => {
                            return Err(e);
                        }
                    }
                },
                response = response_receiver.recv() => {
                    if let Some((packet, _to)) = response {
                        match &security_context {
                            Some(sc) => {
                                let encrypted = self.wrap_packet(sc, &packet).await.map_err(|e| std::io::Error::other(format!("OSCORE send failed: {e:?}")))?;
                                let _ = self.transport.send(&encrypted).await?;
                            }
                            None => {
                                let _ = self.transport.send(&packet).await?;
                            }
                        }
                    }
                    else {
                        //nobody is listening
                        return Ok(());
                    }
                },
            }
        }
    }
}

/// Coap server for Unified Protocol
pub struct UpCoapServer {
    task_tracker: TaskTracker,
    cancellation_token: CancellationToken,
    event_sender: Sender<CoapServerEvent>,
    event_receiver: Arc<AsyncMutex<Receiver<CoapServerEvent>>>,
    udp_transport_map: Option<Arc<AsyncMutex<HashMap<SocketAddr, UdpPacketSender>>>>,
    udp_socket: Option<Arc<UdpSocket>>,
    /// This is for resource observing.
    /// We need to send a CoAP PUT request to the coap server to update the resource.
    /// Uuid is the CoAP channel identifier.
    id_req_sender_map: Arc<AsyncMutex<HashMap<Uuid, TransportRequestSender>>>,
}

impl UpCoapServer {
    /// Creates a new UpCoapServer
    pub async fn new(
        addr: Option<SocketAddr>,
        l2cap_socket_receiver: Option<mpsc::Receiver<Box<dyn Transport>>>,
    ) -> Result<Self, String> {
        let udp_socket = match addr {
            Some(addr) => {
                info!("server: binding to {addr:?}");
                Some(Arc::new(UdpSocket::bind(addr).await.map_err(|e| e.to_string())?))
            }
            None => None,
        };

        let udp_transport_map = if udp_socket.is_some() {
            Some(Arc::new(AsyncMutex::new(HashMap::<SocketAddr, UdpPacketSender>::new())))
        } else {
            None
        };

        let task_tracker = TaskTracker::new();
        let cancellation_token = CancellationToken::new();
        let (event_sender, event_receiver) = mpsc::channel::<CoapServerEvent>(MAX_PENDING_EVENT);
        let mut server = Self {
            task_tracker,
            cancellation_token,
            event_sender,
            event_receiver: Arc::new(AsyncMutex::new(event_receiver)),
            udp_transport_map,
            udp_socket: udp_socket.clone(),
            id_req_sender_map: Arc::new(AsyncMutex::new(HashMap::new())),
        };

        let creator_sender = server
            .start_transport_creator(l2cap_socket_receiver)
            .await
            .map_err(|e| e.to_string())?;

        if let Some(udp_socket) = udp_socket {
            let _ = server.start_udp_packet_receiver(udp_socket, creator_sender).await;
        }

        Ok(server)
    }

    async fn start_a_transport(
        task_tracker: TaskTracker,
        cancellation_token: CancellationToken,
        transport: Box<dyn Transport>,
        server_event_sender: Sender<CoapServerEvent>,
        role: Role,
        id_req_sender_map: Arc<AsyncMutex<HashMap<Uuid, TransportRequestSender>>>,
    ) -> Result<(), String> {
        let (peer_event_sender, peer_event_receiver) =
            mpsc::channel::<PeerConnectionEvent>(MAX_PENDING_EVENT);
        let request_handler =
            CoapServerRequestHandler { event_sender: peer_event_sender, uuid: Uuid::new_v4() };
        let mut listeners: Vec<Box<dyn Listener>> = vec![];
        let uuid = request_handler.uuid;
        let (connected_tx, connected_rx) = tokio::sync::oneshot::channel();
        let mut oscore = OscoreLayer::new(transport, role, uuid, Some(id_req_sender_map.clone()));
        oscore.on_connected = Some(connected_tx);
        listeners.push(Box::new(oscore));

        let peer_connection = UpPeerConnection {
            uuid,
            event_receiver: Arc::new(AsyncMutex::new(peer_event_receiver)),
            id_req_sender_map,
        };

        let cancellation_token_clone = cancellation_token.clone();
        let _handle = task_tracker.spawn(async move {
            let server = Server::from_listeners(listeners);
            match server
                .run(request_handler)
                .with_cancellation_token_owned(cancellation_token)
                .await
            {
                Some(_) => {}
                None => info!("coap server task is canceled."),
            }
        });

        let _peer_handle =
            task_tracker.spawn(cancellation_token_clone.run_until_cancelled_owned(async move {
                if connected_rx.await.is_ok() {
                    let _ = server_event_sender
                        .send(CoapServerEvent::OnPeerConnected {
                            peer_connection: Box::new(peer_connection),
                        })
                        .await;
                }
            }));

        Ok(())
    }

    /// Start a transport creator task, return a UDP packet sender used by "UDP packet receiver" task to
    /// send packets that haven't been associated with a transport.
    async fn start_transport_creator(
        &self,
        mut l2cap_rx: Option<mpsc::Receiver<Box<dyn Transport>>>,
    ) -> std::io::Result<UdpPacketSender> {
        let (tx, mut rx) = unbounded_channel::<(Vec<u8>, SocketAddr)>();
        let udp_socket =
            self.udp_socket.clone().ok_or(std::io::Error::other("no UDP socket available."))?;
        let udp_transport_map = self
            .udp_transport_map
            .clone()
            .ok_or(std::io::Error::other("no udp_transport_map available"))?;
        let event_sender = self.event_sender.clone();
        let id_req_sender_map = self.id_req_sender_map.clone();
        let task_tracker_clone = self.task_tracker.clone();
        let token = self.cancellation_token.clone();
        let cancellation_token = self.cancellation_token.clone();
        let _handle = self.task_tracker.spawn(
            cancellation_token.run_until_cancelled_owned( async move {
                loop {
                    tokio::select! {
                        // Create UDP transports
                        message = rx.recv() => {
                            if let Some((mut packet, mut addr)) = message {
                                debug!("transport creator - packet received from {addr:?}");
                                let mut map = udp_transport_map.lock().await;

                                if let Some(existing_tx) = map.get(&addr).cloned() {
                                    debug!("forwarding packet to existing transport for {addr:?}");
                                    match existing_tx.send((packet, addr)) {
                                        Ok(()) => {
                                            drop(map);
                                            continue;
                                        }
                                        Err(e) => {
                                            let _ = map.remove(&addr);
                                            info!("Error sending packet to existing transport_tx {e:?}, re-creating transport");
                                            (packet, addr) = e.0;
                                        }
                                    }
                                }

                                let (transport_tx, transport_rx) = unbounded_channel::<(Vec<u8>, SocketAddr)>();
                                // TODO: this udp_transport_map entry will need to be removed from
                                // remove_transport(uuid) in the coming CLs.
                                let _ = map.insert(addr, transport_tx.clone());
                                drop(map); // Release map lock before awaits

                                let transport = UdpServerTransport::new(transport_rx, udp_socket.clone(), Some(addr)).await;
                                match UpCoapServer::start_a_transport(task_tracker_clone.clone(), token.clone(), Box::new(transport), event_sender.clone(), Role::UdpServer, id_req_sender_map.clone()).await {
                                    Ok(()) => {
                                        match transport_tx.send((packet, addr)) {
                                            Ok(()) => {debug!("packet sent to the created Transport.");}
                                            Err(e) => {
                                                let _ = udp_transport_map.lock().await.remove(&addr);
                                                info!("Error sending packet via transport_tx {e:?}");
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let _ = udp_transport_map.lock().await.remove(&addr);
                                        info!("error starting a transport {e:?}");
                                    }
                                }
                            }
                        },
                        // Create L2CAP transports
                        message = async {
                            match &mut l2cap_rx {
                                Some(rx) => {
                                    rx.recv().await
                                },
                                None => {
                                    // If l2cap_rx is None, await a future that never completes.
                                    // We must specify the exact output type of rx.recv() for type consistency.
                                    future::pending::<Option<Box<dyn Transport>>>().await
                                },
                            }
                        } => {
                            match message {
                                Some(transport) => {
                                    match UpCoapServer::start_a_transport(task_tracker_clone.clone(), token.clone(), transport, event_sender.clone(), Role::L2capServer, id_req_sender_map.clone()).await {
                                        Ok(()) => {}
                                        Err(e) => {info!("error starting a transport {e:?}");}
                                    }
                                }
                                None => {
                                    info!("L2cap channel closed");
                                    l2cap_rx = None;
                                }
                            }
                        },
                    }
                }
            })
        );
        Ok(tx)
    }

    async fn start_udp_packet_receiver(
        &mut self,
        udp_socket: Arc<UdpSocket>,
        creator_sender: UnboundedSender<(Vec<u8>, SocketAddr)>,
    ) -> std::io::Result<()> {
        let udp_transport_map = self
            .udp_transport_map
            .clone()
            .ok_or(std::io::Error::other("no udp_transport_map available"))?;
        let cancellation_token = self.cancellation_token.clone();
        let _handle =
            self.task_tracker.spawn(cancellation_token.run_until_cancelled_owned(async move {
                loop {
                    let mut buf = Vec::with_capacity(u16::MAX as usize);
                    match udp_socket.recv_buf_from(&mut buf).await {
                        Ok((len, addr)) => {
                            buf.truncate(len);
                            match udp_transport_map.lock().await.get(&addr) {
                                Some(tx) => {
                                    let tx_clone = tx.clone();
                                    match tx_clone.send((buf, addr)) {
                                        Ok(()) => {}
                                        Err(e) => {
                                            info!("Error sending packet to transport: {e:?}");
                                        }
                                    }
                                }
                                None => {
                                    // Send to transport creator
                                    match creator_sender.send((buf, addr)) {
                                        Ok(()) => {}
                                        Err(e) => {
                                            info!("Error sending packet to creator_sender: {e:?}");
                                        }
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            info!("error recv_buf_from(): {e:?}");
                        }
                    }
                }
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

pub struct UpPeerConnection {
    uuid: Uuid,
    event_receiver: Arc<AsyncMutex<Receiver<PeerConnectionEvent>>>,
    id_req_sender_map: Arc<AsyncMutex<HashMap<Uuid, TransportRequestSender>>>,
}

#[async_trait]
impl PeerConnection for UpPeerConnection {
    async fn next_event(&self) -> Option<PeerConnectionEvent> {
        self.event_receiver.lock().await.recv().await
    }

    async fn send_control_message(&self, message: &[u8]) -> Result<(), String> {
        let req_sender = self
            .id_req_sender_map
            .lock()
            .await
            .get(&self.uuid)
            .ok_or("no sender found".to_string())?
            .clone();
        let payload = Some(message.to_vec());
        let req = RequestBuilder::new(COAP_CONTROL_OBSERVE_PATH, RequestType::Put)
            .token(None)
            .data(payload)
            .build();
        let data = req.message.to_bytes().map_err(|e| e.to_string())?;
        let (response_sender, mut response_receiver) = unbounded_channel::<(Vec<u8>, SocketAddr)>();
        match req_sender.send((data, Arc::new(UpResponder::new(response_sender.clone(), None)))) {
            Ok(_) => {
                let _ = response_receiver.recv().await.ok_or("channel closed".to_string())?;
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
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

impl Drop for UpCoapServer {
    fn drop(&mut self) {
        let _ = self.task_tracker.close();
        self.cancellation_token.cancel();
    }
}

#[derive(Debug)]
pub struct UpCoapRequestHandler {
    request: CoapRequest,
    responder: UnboundedSender<CoapResponse>,
}

impl UpCoapRequestHandler {
    fn new(request: CoapRequest, responder: UnboundedSender<CoapResponse>) -> Self {
        Self { request, responder }
    }
}

#[async_trait]
impl CoapRequestHandler for UpCoapRequestHandler {
    fn request(&self) -> &CoapRequest {
        &self.request
    }

    async fn respond(&self, response: CoapResponse) -> Result<(), String> {
        debug!("responding with {response:?}");
        match self.responder.send(response) {
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

pub struct CoapServerRequestHandler {
    event_sender: Sender<PeerConnectionEvent>,
    uuid: Uuid,
}

#[async_trait]
/// The request handler for a single request running in a dedicated async task - tasks
/// are spawned for multiple requests.
impl RequestHandler for CoapServerRequestHandler {
    async fn handle_request(&self, mut request: Box<Request>) -> Box<Request> {
        let (tx, mut rx) = unbounded_channel::<CoapResponse>();
        let path = request.get_path();
        debug!("coap request = {request:?}");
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
                let payload = if request.message.payload.is_empty() {
                    None
                } else {
                    Some(request.message.payload.clone())
                };
                let coap_request =
                    CoapRequest::new(CoapCode::from(request.message.header.code), path, payload);
                let request_handler = Box::new(UpCoapRequestHandler::new(coap_request, tx));
                let event_sender = self.event_sender.clone();
                let _ =
                    event_sender.send(PeerConnectionEvent::OnCoapRequest(request_handler)).await;
                if let Some(response) = &mut request.response {
                    match timeout(Duration::from_secs(RESPONSE_TIMEOUT_SEC), rx.recv()).await {
                        Ok(Some(coap_response)) => {
                            if let Some(payload_bytes) = coap_response.payload {
                                response.message.payload = payload_bytes;
                            } else {
                                response.message.payload = vec![];
                            }
                            response.message.header.code = MessageClass::from(coap_response.code);
                        }
                        Ok(None) => {
                            debug!("No response");
                        }
                        Err(_) => {
                            debug!("Time out waiting for response");
                        }
                    }
                }
            }
        }
        request
    }
}
